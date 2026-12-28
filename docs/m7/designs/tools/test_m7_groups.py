"""Exercise the AN4 producer contract independently of the reported cycle."""
from itertools import permutations
import unittest

if __package__:
    from .experiments.bind_groups import ProducerRing, _check_ring, _request
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments.bind_groups import ProducerRing, _check_ring, _request


class ProducerRingTests(unittest.TestCase):
    def test_explicit_admission_and_lazy_population(self):
        cycle = list(enumerate(_request(i) for i in range(4))) * 16
        for count, funded in ((0, True), (2, True), (5, True), (4, False)):
            old, ring = _check_ring(cycle, count, funded=funded)
            self.assertFalse(ring.keys)
            self.assertEqual((ring.creations, ring.comparisons, ring.peak_refs),
                             (old.creations, old.comparisons, old.peak_refs))
        _, ring = _check_ring([cycle[3]] * 64, 4)
        self.assertEqual((ring.creations, ring.selects, ring.peak_refs), (1, 63, 8))
        self.assertEqual(ring.keys[:3], [None] * 3)
        _, ring = _check_ring([(i, _request(i)) for i, _ in cycle], 4)
        self.assertFalse(ring.keys)  # Equal copies are not producer borrows.
        self.assertEqual((ring.creations, ring.comparisons), (64, 127))

    def test_transition_from_every_cold_fill_order(self):
        # Each occupied slot initially has its own distinct key. Try every
        # next selector, including aliases and copies, at every fill depth.
        keys = [_request(i, 1) for i in range(5)]
        for count in (3, 4):
            worst = 0
            for depth in range(count + 1):
                for order in permutations(range(count), depth):
                    prefix = [(i, keys[i]) for i in order]
                    for slot in range(-1, count + 1):
                        for i, key in enumerate(keys):
                            for current in (key, _request(i, 1)):
                                old, ring = _check_ring(prefix + [(slot, current)], count)
                                worst = max(worst, ring.comparisons - old.comparisons)
            self.assertEqual(worst, count - 1)

    def test_bad_selector_moves_exact_groups_in_recency_order(self):
        keys = [_request(i, 16) for i in range(4)]
        trace = [(i, keys[i]) for i in (0, 1, 2, 3, 1, 1, 0)]
        for bad in (True, None, -1, 4, 1.0):
            _, ring = _check_ring(trace + [(bad, keys[1])], 4)
            self.assertFalse(ring.keys)
            self.assertEqual((ring.creations, ring.peak_refs), (4, 64))
            self.assertIs(ring.entries[0], keys[1])
            self.assertIs(ring.entries[1], keys[0])

    def test_reject_mutable_and_malformed_records_without_eviction(self):
        ring = ProducerRing(4, funded=True)
        key = _request(0, 1)
        ring.get(key, 0)
        view, = key.views
        for bad in (key._replace(views=list(key.views)), key._replace(bindings=[0]),
                    key._replace(views=(view._replace(extent=list(view.extent)),)),
                    key._replace(bindings=(False,)), _request(1, 17), _request(0, 0)):
            for slot in (0, 1, None):
                with self.assertRaises(ValueError):
                    ring.get(bad, slot)
                self.assertEqual(ring.keys, [key, None, None, None])
                self.assertEqual(ring.recent, (0,))

    def test_retire_shared_view_before_another_lookup(self):
        trace = list(enumerate(_request(i) for i in range(4)))
        _, ring = _check_ring(trace, 4)
        _, other = _check_ring(trace, 4)
        pending = tuple(ring.keys)  # Submission owns its references until completion.
        mask = pending[0].views[5]
        ring.retire(mask._replace(generation=2))
        self.assertEqual(tuple(ring.keys), pending)
        ring.retire(mask)
        self.assertFalse(ring.keys or ring.entries or ring.recent)
        self.assertEqual(tuple(other.keys), pending)
        other.clear()
        self.assertFalse(other.keys or other.entries or other.recent)
        self.assertEqual(len(pending), 4)
        self.assertTrue(all(mask in entry.views for entry in pending))

    def test_non_leading_mask_replacement_and_resize(self):
        trace = list(enumerate(_request(i) for i in range(4)))
        _, previous = trace[-1]
        mask = previous.views[5]
        for changed in (mask._replace(generation=2), mask._replace(extent=(960, 540, 1))):
            current = previous._replace(views=previous.views[:5] + (changed,) + previous.views[6:])
            _, ring = _check_ring(trace + [(3, current)], 4)
            self.assertFalse(ring.keys)
            if changed.extent == mask.extent:
                self.assertEqual(ring.entries, [current, previous])
                ring.retire(mask)
            self.assertEqual(ring.entries, [current])


if __name__ == "__main__":
    unittest.main()
