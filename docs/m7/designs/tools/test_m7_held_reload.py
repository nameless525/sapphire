"""D4 and ED3 zero-crossing controls. Translation-only skinning in millimetres."""
from fractions import Fraction
from pathlib import Path
from random import Random
import sys
from typing import NamedTuple
import unittest

if __package__:
    from .experiments import pose
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import pose


class Sample(NamedTuple):
    # Source data frozen before adoption, independent of the new driver's output.
    tick: int
    joints: tuple  # final model translations, ordered head then hand
    weights: tuple  # smile, blink, rest


class Draw(NamedTuple):
    epoch: int
    sample: Sample
    packet: tuple  # palette and morph spans
    figure_head: int
    light_head: int
    lock: int


HELD = Sample(12, (108, 235), (0, .75, 0))
OLD = Draw(7, HELD, ((8, 35), HELD.weights), 108, 108, 111)
# New mesh orders hand first, moves its bind by 10 mm and puts blink last.
# A head-bound lock point at 100 mm gains 8 mm of pose and .75 * 4 mm of blink.
EXPECTED = Draw(8, HELD, ((25, 8), (0, 0, .75)), 108, 108, 111)


def rebind(live, staged, binds=((1, -210), (0, -100)), morphs=(2, 0, 1), point=100):
    # Stage against a pinned draw, not just its visible values. A restored
    # predecessor can have equal bytes after an intervening replacement.
    if (staged is not live or type(live) is not Draw or type(live.epoch) is not int
            or not 0 <= live.epoch < 2**64 - 1 or type(point) is not int):
        return live
    try:
        binds = tuple((i, inverse) for i, inverse in binds)
        morphs = tuple(morphs)
    except (TypeError, ValueError):
        return live
    if (any(type(i) is not int or type(inverse) is not int for i, inverse in binds)
            or any(type(i) is not int for i in morphs)
            or sorted(i for i, _ in binds) != [0, 1] or sorted(morphs) != [0, 1, 2]):
        return live
    sample = live.sample
    palette = tuple(sample.joints[i] + inverse for i, inverse in binds)
    weights = tuple(sample.weights[i] for i in morphs)
    head = sample.joints[0]
    lock = point + palette[[i for i, _ in binds].index(0)] + 4 * weights[morphs.index(1)]
    if lock != live.lock:
        return live
    return Draw(live.epoch + 1, sample, (palette, weights), head, head, lock)


def resend(packet):
    rig = pose._Proxy(1, (14, 6), packet)
    other = pose._Proxy(2, (20, 1), OLD.packet)
    changes = pose._Changes()
    changes.commit([(rig.mesh, None)], {})
    batch = changes.begin()
    rows = pose._packet([rig, other], changes)
    changes.acknowledge(batch)
    batch = changes.begin()
    repeated = pose._packet([rig, other], changes)
    changes.acknowledge(batch)
    changes.begin(reset=True)
    dense = pose._packet([rig, other], changes)
    return rows, repeated, dense


class HeldReload(unittest.TestCase):
    def test_upload_run_cost_with_dense_and_fragmented_controls(self):
        size = 5000
        for dirty, segments, uploads in ((range(size), 79, 1),
                                         (range(0, size, 2), 2500, 2500),
                                         (range(0, size, 625), 8, 8)):
            words = pose._DirtyWords(size)
            for i in dirty:
                words.mark(i)
            self.assertEqual(list(words.indices()), list(dirty))
            self.assertEqual(len(list(words._segments(size))), segments)
            data = [(i, i, i) for i in range(size)]
            runs = words.flush(data, size)
            self.assertEqual(len(runs), uploads)
            self.assertEqual([i for _, rows in runs for i, _, _ in rows], list(dirty))
            self.assertFalse(any(words.words))

    def test_dirty_word_boundaries_preserve_upload_and_settlement(self):
        rng = Random(0xD4)
        size = 4103
        words = pose._DirtyWords(size)
        data = [(0, 0, 0)] * size
        reference = data.copy()
        dirty = []
        for limit in (0, 1, 63, 64, 65, 4095, 4096, 4097, size, 2**32 - 1):
            marked = set(dirty)
            # Consecutive runs may have length 64 or span summary boundaries.
            for start in (0, 63, 4032, 4095, *[rng.randrange(size) for _ in range(64)]):
                for i in range(start, min(start + rng.randrange(1, 129), size)):
                    words.mark(i)
                    marked.add(i)
                    data[i] = reference[i] = (data[i][0], rng.randrange(3), limit)
            dirty = sorted(marked)
            self.assertEqual(words.flush(data, limit),
                             pose._reference_flush(dirty, reference, limit))
            self.assertEqual(data, reference)
            self.assertEqual(list(words.indices()), dirty)

    def test_instance_extent_rejected_before_touching_summary_or_motion(self):
        for size in (0, 1, 63, 64, 65, 4096, 4097):
            words = pose._DirtyWords(size)
            if size:
                words.mark(size - 1)
            before = words.words[:]
            for slot in (-1, size, size + 64, 0.0, True):
                with self.assertRaises(ValueError):
                    words.mark(slot)
            data = [(1, 2, 3)] * size
            for limit in (-1, 2**32, False, 0.0):
                with self.assertRaises(ValueError):
                    words.flush(data, limit)
            with self.assertRaises(ValueError):
                words.flush(data + [(1, 2, 3)], size)
            self.assertEqual(words.words, before)
            self.assertEqual(data, [(1, 2, 3)] * size)

    def test_paused_rebind_preserves_post_ik_and_clears_zero_weight(self):
        rebound = rebind(OLD, OLD)
        self.assertEqual(rebound, EXPECTED)
        sparse, repeated, dense = resend(rebound.packet)
        self.assertEqual(sparse, [(1, EXPECTED.packet)])
        self.assertEqual(repeated, [])
        self.assertEqual(dense, [(1, EXPECTED.packet), (2, OLD.packet)])

    def test_failed_submit_with_intervening_adoption_preserves_held_sample(self):
        changed = pose._Changes()
        rig = pose._Proxy(1, (14, 6), rebind(OLD, OLD).packet)
        other = pose._Proxy(2, (20, 1), OLD.packet)
        changed.commit([(rig.mesh, None)], {})
        changed.begin()
        self.assertEqual(pose._packet([rig, other], changed), [(1, EXPECTED.packet)])
        # No recoverable renderer copy on failed submit, so no acknowledgement.
        # A different rig gets adopted before retry. Its sparse set alone misses 1.
        changed.commit([(other.mesh, None)], {})
        other = other._replace(pose=rebind(OLD, OLD).packet)
        batch = changed.begin()
        self.assertEqual(pose._packet([rig, other], changed),
                         [(1, EXPECTED.packet), (2, EXPECTED.packet)])
        self.assertTrue(changed.acknowledge(batch))
        changed.begin()
        self.assertEqual(pose._packet([rig, other], changed), [])

    def test_late_ack_cannot_clear_failed_full_resend(self):
        changed = pose._Changes()
        a = pose._Proxy(1, (14, 6), EXPECTED.packet)
        b = pose._Proxy(2, (20, 1), OLD.packet)
        held = pose._Proxy(3, (21, 1), OLD.packet)
        changed.commit([(a.mesh, None)], {})
        first = changed.begin()
        self.assertEqual(pose._packet([a, b, held], changed), [(1, EXPECTED.packet)])

        changed.commit([(b.mesh, None)], {})
        b = b._replace(pose=EXPECTED.packet)
        fallback = changed.begin()
        full = [(1, EXPECTED.packet), (2, EXPECTED.packet), (3, OLD.packet)]
        self.assertEqual(pose._packet([a, b, held], changed), full)
        self.assertFalse(changed.acknowledge(first))
        # The fallback failed to transfer. Retry even after reusing the first buffer.
        retry = changed.begin()
        self.assertFalse(changed.acknowledge(first))
        self.assertFalse(changed.acknowledge(fallback))
        self.assertFalse(changed.acknowledge((retry[0] + 1, retry[1])))
        self.assertEqual(pose._packet([a, b, held], changed), full)
        self.assertTrue(changed.acknowledge(retry))
        self.assertFalse(changed.acknowledge(retry))
        changed.begin()
        self.assertEqual(pose._packet([a, b, held], changed), [])

    def test_exact_extraction_identity(self):
        changed = pose._Changes()
        for invalid in (True, -1, 2**64, 1.0):
            with self.assertRaises(ValueError):
                changed.begin(invalid)
        batch = changed.begin()
        self.assertEqual(batch, (0, 1))
        for other in ((False, True), (0., 1), (0, 1.), [0, 1]):
            self.assertFalse(changed.acknowledge(other))
        self.assertTrue(changed.acknowledge(batch))

    def test_serial_exhaustion_preserves_both_buffers(self):
        changed = pose._Changes()
        pose._META.pack_into(changed.write, 0, 0, 0xfffffffe, 0, 0)
        batch = changed.begin()
        changed.commit([((20, 1), None)], {})
        before = bytes(changed.read), bytes(changed.write)
        with self.assertRaises(OverflowError):
            changed.begin(reset=True)
        self.assertEqual((changed.read, changed.write), before)
        self.assertTrue(changed.acknowledge(batch))

    def test_two_resends_can_agree_on_the_wrong_pose(self):
        for wrong in (((0, 0), (.25, 0, 0)),  # rest
                      ((12, 5), (.5, 0, 0)),  # graph output before IK and face
                      ((25, 8), (.25, 0, .75)),  # stale nonzero morph
                      OLD.packet):  # stale bind and target order
            sparse, _, dense = resend(wrong)
            self.assertEqual(dict(sparse)[1], dict(dense)[1])
            self.assertNotEqual(dict(sparse)[1], EXPECTED.packet)

    def test_refuse_whole_cut_on_incompatible_or_obsolete_input(self):
        self.assertEqual(rebind(OLD, OLD, iter(((1, -210), (0, -100))), iter((2, 0, 1))), EXPECTED)
        for invalid in (dict(binds=((0, -100), (0, -210))), dict(morphs=(0, 0, 1)), dict(point=110),
                        dict(binds=((True, -210), (0, -100))), dict(binds=((1, float("nan")), (0, -100))),
                        dict(morphs=(2, 0, True)), dict(morphs=(2, 0.0, 1)), dict(binds=(None,))):
            self.assertIs(rebind(OLD, OLD, **invalid), OLD)
        for current in (Draw(*OLD), OLD._replace(epoch=9), OLD._replace(sample=HELD._replace(tick=13))):
            self.assertIs(rebind(current, OLD), current)
        exhausted = OLD._replace(epoch=2**64-1)
        self.assertIs(rebind(exhausted, exhausted), exhausted)


class Ticket(NamedTuple):
    """One fixed asset. Each request identifies a single immutable target root."""
    session: int
    source: int
    target: int
    request: int
    device: int

    def valid(self):
        return all(type(n) is int and 0 <= n < 2**64 for n in self)


TARGET = Ticket(1, OLD.epoch, EXPECTED.epoch, 1, 1)


def elapsed(t):
    return type(t) in (int, Fraction, float) and 0 <= t < float("inf")


def s38(now, required, receipts, eligible, *, target=TARGET):
    """All times are ms since the gesture. Ignore evidence from other requests."""
    if (not elapsed(now) or type(eligible) is not bool or type(target) is not Ticket or not target.valid()
            or type(required) not in (set, frozenset) or not required <= {"tick", "audible"}):
        raise ValueError("invalid reload request")
    needed = {"present", "persisted"} | required
    times = {}
    for kind, ticket, t in receipts:
        if (type(ticket) is Ticket and ticket.valid() and ticket == target
                and type(kind) is str and kind in needed and elapsed(t) and t <= now):
            # Delivery order is authoritative. A later duplicate cannot
            # retroactively improve or spoil the first matching receipt.
            times.setdefault(kind, t)
    if not eligible:
        return "deferred" if needed <= times.keys() else "blocked"
    if needed <= times.keys():
        return "pass" if max(times[k] for k in needed) < 200 else "miss"
    return "pending" if now < 200 else "miss"


class ReloadGate(unittest.TestCase):
    def test_duplicate_with_an_earlier_stamp_cannot_reopen_the_cutoff(self):
        kinds = ("present", "persisted", "tick", "audible")
        for kind in kinds:
            others = [(k, TARGET, 10) for k in kinds if k != kind]
            for first, duplicate, verdict in ((220, 50, "miss"), (200, 199, "miss"),
                                               (199, 200, "pass")):
                first_set = others + [(kind, TARGET, first)]
                for batch in (first_set, first_set + [(kind, TARGET, duplicate)]):
                    self.assertEqual(s38(250, {"tick", "audible"}, batch, True), verdict)

    def test_stale_and_malformed_receipts_cannot_close_a_fresh_request(self):
        first = [("present", TARGET, 30)]
        for stale in (TARGET._replace(session=2), TARGET._replace(request=2), TARGET._replace(device=2),
                      TARGET._replace(source=6), TARGET._replace(target=8.0), TARGET._replace(session=True),
                      tuple(TARGET), 8, 8.0):
            rows = first + [("persisted", stale, 40)]
            self.assertEqual(s38(200, set(), rows, True), "miss")
            self.assertEqual(s38(90, set(), rows + [("persisted", Ticket(*TARGET), 80)], True), "pass")
        for bad in (True, -1, float("nan"), float("inf"), None):
            self.assertEqual(s38(200, set(), first + [("persisted", TARGET, bad)], True), "miss")
            with self.assertRaises(ValueError):
                s38(bad, set(), first, True)
        with self.assertRaises(ValueError):
            s38(30, set(), first, "False")
        with self.assertRaises(ValueError):
            s38(30, {"preview"}, first, True)

    def test_no_carry_is_not_the_affected_tick(self):
        ready = [("present", TARGET, 45), ("persisted", TARGET, 55), ("control", TARGET, 60), ("tick", TARGET._replace(target=7), 61)]
        self.assertEqual(s38(65, set(), ready, True), "pass")  # presentation only
        self.assertEqual(s38(225, set(), ready + [("present", TARGET, 225)], True), "pass")
        self.assertEqual(s38(65, {"tick"}, ready, True), "pending")
        self.assertEqual(s38(200, {"tick"}, ready, True), "miss")  # later pause
        blocked = [("present", TARGET._replace(target=7), 45), ("control", TARGET, 60), ("preview", TARGET, 61)]
        self.assertEqual(s38(500, {"tick"}, blocked, False), "blocked")
        carry = Fraction(20 * 1000, 60)
        self.assertGreater(carry, 200)
        resumed = blocked + [("tick", TARGET, carry), ("present", TARGET, 355), ("persisted", TARGET, 360)]
        self.assertEqual(s38(360, {"tick"}, resumed, False), "deferred")

    def test_last_matching_receipt_controls_the_strict_cutoff(self):
        kinds = ("present", "persisted", "tick", "audible")
        for last in kinds:
            for delay, verdict in ((199, "pass"), (200, "miss")):
                receipts = [(k, TARGET, delay if k == last else 20) for k in kinds]
                self.assertEqual(s38(210, {"tick", "audible"}, receipts, True), verdict)


if __name__ == "__main__":
    unittest.main()
