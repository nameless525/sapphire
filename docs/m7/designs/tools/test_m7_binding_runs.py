"""Check AN4 ownership against a queue of outstanding submissions."""
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from .experiments import bind_groups as groups
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import bind_groups as groups


class BindingRuns(unittest.TestCase):
    def test_fence_boundary_and_additional_work(self):
        rows = {(row["sets"], row["prior"]): row for row in groups.lifetime_study()}
        for key in ((2, 0), (5, 5)):
            row = rows[key]
            self.assertEqual(row["lru2"], row["flight"])
            self.assertEqual(row["ring"], row["flight"])
        for count in (3, 4):
            for prior in (count - 1, count):
                row = rows[count, prior]
                old, full, flight = (row[k] for k in ("lru2", "ring", "flight"))
                self.assertEqual(row["producer_bindings"], 8 * count)
                self.assertEqual(old["creations"], 16 * count)
                self.assertEqual(full["creations"], count)
                self.assertEqual(flight["creations"], count if prior == count else count * 16)
                self.assertEqual(old["peak_live_refs"], 8 * (prior + 1))
                self.assertEqual(flight["peak_live_refs"], 8 * count)
                self.assertEqual(full["drained_refs"], 8 * count)
                self.assertEqual(flight["peak_owned_refs"], 16)
                self.assertEqual(flight["drained_refs"], 16)
                self.assertEqual(flight["peak_distinct_views"], count + 7)
                self.assertEqual(flight["validated_bindings"], 8 * count)
                self.assertEqual(flight["stamps"], 16 * count)
                self.assertEqual(flight["fence_checks"], 15 * count)
                self.assertEqual(flight["borrows"], 15 * count if prior == count else 0)
        self.assertEqual(rows[4, 0]["flight"]["peak_live_refs"], 16)
        self.assertEqual(rows[4, 0]["flight"]["creations"], 64)

    def test_irregular_queue_against_independent_submission_history(self):
        rng = Random(0xA74F)
        for count in (3, 4):
            for width in (1, 8, 16):
                requests = [groups._request(i, width) for i in range(count)]
                flight = groups.FlightRing(count, funded=True)
                history, recent = [], []
                through = 0
                for _ in range(1024):
                    through = rng.randint(through, len(history))
                    flight.complete(through)
                    slot = rng.randrange(count)
                    request = requests[slot]
                    miss = request not in recent and request not in history[through:]
                    before = flight.creations
                    self.assertIs(flight.get(request, slot), request)
                    self.assertEqual(flight.creations - before, int(miss))
                    recent = [request]
                    for previous in reversed(history):
                        if previous != request:
                            recent.append(previous)
                            break
                    history.append(request)
                    self.assertEqual([flight.keys[i] for i in flight.recent], recent)
                self.assertEqual(flight.peak_refs, width * 2)

    def test_demote_while_submission_still_holds_a_matching_group(self):
        requests = [groups._request(i, 1) for i in range(4)]
        for selector, request in ((3, requests[0]), (0, groups._request(0, 1)),
                                  (None, requests[0]), (False, requests[0])):
            flight = groups.FlightRing(4, funded=True)
            for i, key in enumerate(requests[:3]):
                flight.get(key, i)
            self.assertIs(flight.get(request, selector), request)
            self.assertFalse(flight.keys)
            self.assertEqual(flight.entries, [request, requests[2]])
            self.assertEqual((flight.creations, flight.borrows), (4, 0))

    def test_retire_and_clear_before_completion(self):
        flight = groups.FlightRing(4, funded=True)
        submitted = [flight.get(groups._request(i), i) for i in range(4)]
        flight.retire(submitted[0].views[0])
        self.assertFalse(flight.keys)
        self.assertEqual(flight.entries, submitted[3:1:-1])
        flight.clear()
        self.assertFalse(flight.entries)
        flight.get(submitted[3], 3)
        self.assertEqual(flight.creations, 5)
        flight.complete(5)
        self.assertEqual(flight.entries, [submitted[3]])

    def test_retirement_preserves_pending_groups_but_cancels_promotion(self):
        keys = [groups._request(i, 1) for i in range(4)]
        old = keys[0].views[0]
        replacement = keys[0]._replace(views=(old._replace(generation=2),))
        trace = list(enumerate(keys)) + [(0, keys[0]), (0, replacement), (1, keys[1])]
        flight = groups.FlightRing(4, funded=True)
        costs = groups._lifetime_cost(
            flight, trace, prior=6,
            retirements={4: [(2, old), (1, old._replace(generation=2))],
                         5: [(1, old._replace(extent=(960, 540, 1)))]})
        # Only the first return to A can borrow. B needs a new group even
        # though its original submission is still outstanding after demotion.
        self.assertEqual((costs["borrows"], costs["creations"]), (1, 6))
        self.assertEqual((costs["peak_live_refs"], costs["peak_distinct_views"]), (6, 5))
        self.assertEqual(costs["drained_refs"], 2)
        self.assertEqual(flight.entries, [keys[1], replacement])
        self.assertFalse(flight.keys or flight.last_use)

    def test_equal_handles_in_different_device_epochs_count_separately(self):
        key = groups._request(0, 1)
        new = key._replace(device_epoch=2)
        for cache in (groups.PostCache(16, 2), groups.ProducerRing(3, funded=True),
                      groups.FlightRing(3, funded=True)):
            costs = groups._lifetime_cost(cache, [(0, key), (0, new)], prior=1)
            self.assertEqual((costs["peak_live_refs"], costs["peak_distinct_views"]), (2, 2))
            view = groups.View(*key.views[0])
            cache.retire(view, device_epoch=1)
            self.assertEqual(cache.entries, [new])
            cache.retire(view, device_epoch=2)
            self.assertFalse(cache.entries)

    def test_equal_descriptor_is_insufficient_for_a_queue_hit(self):
        trace = list(enumerate(groups._request(i, 1) for i in range(3)))
        equivalent = groups._request(0, 1)
        costs = groups._lifetime_cost(groups.FlightRing(3, funded=True),
                                      trace + [(0, equivalent)], prior=3)
        self.assertEqual((costs["creations"], costs["borrows"]), (4, 0))
        self.assertEqual((costs["peak_live_refs"], costs["peak_distinct_views"]), (4, 3))

        # A stale stamp points at B even though A is elsewhere in the queue.
        flight = groups.FlightRing(3, funded=True)

        def corrupt_stamp():
            yield from trace
            flight.last_use[0] = 2
            yield trace[0]

        with self.assertRaisesRegex(AssertionError, "incorrect submission lease"):
            groups._lifetime_cost(flight, corrupt_stamp(), prior=3)

    def test_malformed_notices_cannot_withdraw_a_shared_view(self):
        flight = groups.FlightRing(3, funded=True)
        keys = [groups._request(i) for i in range(3)]
        for i, key in enumerate(keys):
            flight.get(key, i)
        mask = keys[0].views[5]
        for view, epoch in ((mask, True), (mask, -1), (mask._replace(generation=True), 1),
                            (tuple(mask), 1)):
            with self.assertRaises(ValueError):
                flight.retire(view, device_epoch=epoch)
            self.assertEqual(flight.keys, keys)
        flight.retire(groups.View(*mask), device_epoch=1)
        self.assertFalse(flight.keys or flight.entries or flight.last_use)
        self.assertEqual((flight.submitted, flight.completed), (3, 0))
        flight.complete(3)

    def test_invalid_receipts_and_malformed_keys_never_advance_queue(self):
        key = groups._request(0, 1)
        view, = key.views
        flight = groups.FlightRing(3, funded=True)
        flight.get(key, 0)
        flight.complete(1)
        for through in (-1, 0, True, 1.0, 2):
            with self.assertRaises(ValueError):
                flight.complete(through)
        for bad in (key._replace(bindings=(-1,)), key._replace(bindings=(2**32,)),
                    key._replace(device_epoch=-1), key._replace(layout_epoch=-1),
                    key._replace(views=(view._replace(generation=-1),)),
                    key._replace(views=(view._replace(extent=(1, 0, 1)),)),
                    key._replace(views=(view._replace(extent=(1, 1, 2**32)),))):
            for slot in (0, 1, None):
                with self.assertRaises(ValueError):
                    flight.get(bad, slot)
        self.assertEqual((flight.submitted, flight.completed, flight.creations), (1, 1, 1))
        self.assertEqual(flight.last_use, [1, 0, 0])
        self.assertEqual(flight.keys, [key, None, None])
        for funded in (1, "yes", [], None):
            self.assertFalse(groups.FlightRing(4, funded=funded).keys)
        for bad in (0, -1, True, 1.5):
            with self.assertRaises(ValueError):
                groups.PostCache(16, bad)
            with self.assertRaises(ValueError):
                groups.PostCache(bad, 2)


if __name__ == "__main__":
    unittest.main()
