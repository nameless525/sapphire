"""Differential and work-count checks for FD2 packets and BS2 edge reuse."""
from collections import Counter
from itertools import product
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from .experiments import fields
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import fields


class FieldPackets(unittest.TestCase):
    def test_preflight_before_first_packet_or_identity(self):
        for mask, alpha in product((-1, fields.FULL + 1, 0.0, False), (10, 11)):
            with self.assertRaisesRegex(ValueError, "mask"):
                next(fields._slot_packets([fields.FULL, 0, 0, mask], 0, alpha))
        for start, alpha, options in ((False, 11, {}), (0, 11.0, {}), (0, 11, {"count": True}),
                                      (0, 11, {"halo_ready": 1})):
            with self.assertRaises(ValueError):
                list(fields._slot_packets([1] * 4, start, alpha, **options))
        due = [fields.FULL, 1, 0, 0]
        stream = fields._slot_packets(due, 0, 11)
        next(stream)
        due[1] = 2
        self.assertEqual(list(stream)[-1], [64])

    def test_packet_controls_and_gather_costs(self):
        neighbors = fields._neighbors()
        # Canonical symmetric K14 executes bit-identically through _diffuse and _diffuse_fused.
        for mode in ("local", "mixed", "dense"):
            sym_audit = Counter()
            sym_base, sym_after = fields._diffuse(neighbors, mode, sym_audit, symmetric=True)
            self.assertLessEqual(sym_after, sym_audit["prior"])
            self.assertLessEqual(sym_after, sym_base)
            fused_base, fused_after = fields._diffuse_fused(neighbors, mode, symmetric=True)
            self.assertEqual(fused_base, sym_base)
            self.assertLessEqual(fused_after, sym_after)
        # Frozen Round-6 legacy round-half-up ledger comparator.
        for mode, expected in (
            ("local", (746, 278, 225, 984, 984, 58, 0, 53)),
            ("mixed", (2282, 1708, 1287, 1110, 289, 9, 413, 8)),
            ("dense", (3072, 3072, 3072, 0, 0, 0, 0, 0)),
        ):
            audit = Counter()
            base, after = fields._diffuse(neighbors, mode, audit, symmetric=False)
            self.assertEqual(
                (base, audit["prior"], after, audit["gathered_before"], audit["gathered_after"],
                 audit["mixed"], audit["identity"], audit["packed"]),
                expected, mode,
            )

    def test_symmetric_k14_header_active_lanes_and_low_alpha_evap(self):
        neighbors = fields._neighbors()
        # Regression: alpha=4096, c=1, s=2 -> delta=-4 -> alpha*delta == -16384.
        # Legacy round-half-up skipped this cell (0); canonical symmetric K14 decays c=1 -> 0.
        state = [0] * 512
        idx = fields._index(1, 1, 1)
        state[idx] = 1
        state[neighbors[idx][0]] = 1
        state[neighbors[idx][1]] = 1
        due = [0] * 8
        due[idx // 64] = 1 << (idx % 64)
        self.assertEqual(fields.sym_k14(1, 2, 4096), 0)
        self.assertIn(idx, fields._header_active_lanes(state, due, 0, 4096, neighbors, symmetric=True))
        self.assertNotIn(idx, fields._header_active_lanes(state, due, 0, 4096, neighbors, symmetric=False))
        # Regression: alpha <= 10 must NEVER skip evap_step > 0 on occupied cells.
        for alpha in (0, 1, 10):
            self.assertEqual(fields.sym_k14(5, 30, alpha, evap_step=1), 4)
            self.assertIn(idx, fields._header_active_lanes(state, due, 0, alpha, neighbors, evap_step=1))
            self.assertTrue(list(fields._slot_packets(due, 0, alpha, evap_step=1)))
        # Dead banned-floor functions are retired.
        self.assertFalse(hasattr(fields, "dissipative_k14"))
        self.assertFalse(hasattr(fields, "k14_eighth_floor"))

    def test_frozen_slot_boundaries(self):
        # A dense brick separates runs even with identical coefficients and halo.
        due = [1, fields.FULL, 2, 4, 8, 16, 32, 64]
        dense = [list(range(i, i + 8)) for i in range(64, 128, 8)]
        self.assertEqual(list(fields._slot_packets(due, 0, 11)), [[0]] + dense + [[129, 194]])
        self.assertEqual(list(fields._slot_packets(due, 4, 11)), [[259, 324, 389, 454]])
        # Split the second slot at a worker, owner, channel or coefficient change.
        self.assertEqual(list(fields._slot_packets(due, 4, 11, count=2)), [[259, 324]])
        self.assertEqual(list(fields._slot_packets(due, 6, 12, count=2)), [[389, 454]])
        for start, alpha, options in (
            (3, 11, {"count": 2}), (0, 10, {"halo_ready": False}), (0, -1, {}), (0, 5462, {}),
        ):
            with self.assertRaises(ValueError):
                list(fields._slot_packets(due, start, alpha, **options))
        for alpha in range(11):
            self.assertEqual(list(fields._slot_packets(due, 0, alpha)), [])
        # Side effects are driven by the original mask, including on identity steps.
        self.assertEqual(due, [1, fields.FULL, 2, 4, 8, 16, 32, 64])

    def test_all_sparse_tails_and_ties(self):
        for sizes in product(range(9), repeat=4):
            masks = [(1 << n) - 1 for n in sizes] + [fields.FULL] * 4
            packets = list(fields._slot_packets(masks, 0, 4096))
            self.assertEqual(len(packets), (sum(sizes) + 7) // 8)
            self.assertEqual(
                [i for packet in packets for i in packet],
                [64 * brick + j for brick, n in enumerate(sizes) for j in range(n)],
            )
            if len(packets) == sum(n > 0 for n in sizes):
                self.assertTrue(all(p[0] // 64 == p[-1] // 64 for p in packets))
        # Three dirty layers, more than one packet per brick, last relative ID 255.
        masks = [0] * 4 + [0x1000100FF, 0, 1, 1 << 63]
        packets = list(fields._slot_packets(masks, 4, 4096))
        self.assertEqual(packets, [list(range(256, 264)), [272, 288, 384, 511]])


class EdgeReuse(unittest.TestCase):
    def test_octant_controls_and_scratch_costs(self):
        fields._check_bounds()
        for mode, expected in (
            ("brush", (1296, 1020, 852, 10800, 3456, 1248, 876, 708)),
            ("mixed", (5172, 3208, 2942, 17700, 3180, 5066, 3160, 2894)),
            ("dense", (9216, 9216, 9216, 0, 0, 0, 0, 0)),
        ):
            audit = Counter()
            base, after = fields._carve(mode, audit)
            self.assertEqual(
                (base, audit["prior"], after, audit["init_before"], audit["init_after"],
                 audit["reads"], audit["writes_before"], audit["writes_after"]),
                expected, mode,
            )

    def test_gapped_traversal(self):
        rng = Random(1291)
        field = {p: rng.choice((0, -25, 575)) for p in product(range(9), repeat=3)}
        for count in (2, 17, 81, 146, 350):
            cells = rng.sample(fields.CELLS, count)
            ring = fields._EdgeRing()
            unique = set()
            for cell in sorted(cells, key=fields._sample_id):
                points = fields._corners(cell)
                unique.update((points[a], points[b]) for a, b in fields.EDGES)
                expected = fields._reference_vertex(field, cell)
                self.assertEqual(fields._vertex(field, cell, ring), expected)
            self.assertEqual(ring.misses, len(unique))

    def test_hidden_edits_threshold_and_seam(self):
        field = {p: 25 for p in product(range(9), repeat=3)}
        cached = {c: None for c in fields.CELLS}
        rng = Random(1049)

        def apply(edits):
            updated = field.copy()
            updated.update(edits)
            changed = {p for p in edits if field[p] != updated[p]}
            before, after = Counter(), Counter()
            control = cached.copy()
            base, prior = fields._rebuild(
                field, updated, changed, control, share=False, audit=before
            )
            reference, improved = fields._rebuild(field, updated, changed, cached, audit=after)
            self.assertEqual((base, control), (reference, cached))
            oracle = {c: fields._reference_vertex(updated, c) for c in fields.CELLS}
            self.assertEqual(cached, oracle)
            self.assertLessEqual(improved, prior)
            self.assertEqual(before["reads"], after["reads"])
            self.assertLessEqual(after["initialized"], before["initialized"])
            self.assertLessEqual(after["writes"], before["writes"])
            field.update(edits)
            return base, prior, improved, after["initialized"]

        self.assertEqual(apply({(4, 4, 4): 1050}), (0, 0, 0, 0))
        apply({(4, 4, 5): -25})
        self.assertEqual(cached[4, 4, 4][2], (4096 * 1050 // 1075 + 8192) // 3)
        apply({(4, 4, 5): 25})
        self.assertTrue(all(v is None for v in cached.values()))
        checker = {p: (-1 if sum(p) % 2 else 1) * 50 for p in field}
        self.assertEqual(apply(checker), (6144, 6144, 6144, 0))
        self.assertEqual(apply({(4, 4, 4): 1050}), (96, 96, 96, 0))
        self.assertEqual(apply({(1, 1, 1): -575}), (96, 54, 54, 300))
        # Two disjoint octants share the ring but save no edge evaluations.
        self.assertEqual(apply({(1, 1, 1): -25, (7, 7, 7): -25}), (192, 108, 108, 288))
        edits = {p: -field[p] for p in rng.sample(list(field), 32)}
        self.assertEqual(apply(edits)[3], 288)
        edits = {p: -field[p] for p in rng.sample(list(field), 33)}
        baseline, prior, improved, initialized = apply(edits)
        self.assertEqual((prior, improved, initialized), (baseline, baseline, 0))
        for tick in range(18):
            points = rng.sample(list(field), 2 * tick)
            edits = {p: rng.choice((-1050, -25, 0, 25, 1050)) for p in points}
            apply(edits)


if __name__ == "__main__":
    unittest.main()
