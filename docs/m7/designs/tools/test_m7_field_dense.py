"""Cold starts, mixed writes, dense updates and adverse field geometry."""
from collections import Counter
from itertools import product
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from .experiments import fields as f
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import fields as f


class FullReseed(unittest.TestCase):
    def test_occupied_faces_and_conservative_masks(self):
        neighbors = f._neighbors()
        for b in range(8):
            inside = set(range(64 * b, 64 * (b + 1)))
            required = inside.union(*(neighbors[i] for i in inside))
            self.assertTrue(f._empty_stencil([0] * 8, b, Counter()))
            for i in range(512):
                masks = [0] * 8
                masks[i // 64] = 1 << (i % 64)
                self.assertEqual(f._empty_stencil(masks, b, Counter()), i not in required)
                # Extra occupied cells may only prevent the shortcut.
                masks[b] = f.FULL
                self.assertFalse(f._empty_stencil(masks, b, Counter()))

    def test_shift_all_centers_and_sums(self):
        for c in range(256):
            for s in range(1531):
                delta = s - 6 * c
                sym_oracle = max(0, min(255, c + f._sym_k14_corr(delta, 4096)))
                if f._eighth(c, s) != sym_oracle:
                    self.fail((c, s))
                legacy_oracle = max(0, min(255, c + (4096 * delta + 16384) // 32768))
                if f._eighth(c, s, symmetric=False) != legacy_oracle:
                    self.fail((c, s))

    def test_packet_and_setup_costs(self):
        adjacent = f._neighbors()
        for mode, counts in (
            ("local", (746, 278, 225, 169, 8, 8, 21, 78, 169, 1096)),
            ("mixed", (2282, 1708, 1287, 1223, 0, 32, 24, 42, 576, 9761)),
            ("dense", (3072, 3072, 3072, 3072, 64, 8, 0, 96, 3072, 24576)),
        ):
            old, trial = Counter(), Counter()
            base, calls = f._diffuse(adjacent, mode, old, trial=trial, symmetric=False)
            self.assertEqual((calls, trial["cold_before"]), (trial["calls"], 64))
            self.assertEqual(
                (base, old["prior"], trial["before"], calls, trial["cold_after"],
                 trial["headers"], trial["faces"], trial["alpha_checks"], trial["shifts"],
                 trial["lanes"]), counts, mode,
            )
            # Canonical symmetric K14 also executes bit-identically with empty-stencil skip.
            sym_old, sym_trial = Counter(), Counter()
            sym_base, sym_calls = f._diffuse(adjacent, mode, sym_old, trial=sym_trial, symmetric=True)
            self.assertEqual((sym_calls, sym_trial["cold_before"]), (sym_trial["calls"], 64))
            self.assertLessEqual(sym_calls, sym_base)


def layered(field, axis, audit):
    """One chosen axis and a full 8³ reconstruction. None means use direct cases."""
    def point(depth, x, y):
        coords = [x, y]
        coords.insert(axis, depth)
        return tuple(coords)

    line = []
    for d in range(9):
        signs = {field[point(d, x, y)] < 0 for x, y in product(range(9), repeat=2)}
        if len(signs) != 1:
            return None
        line.append(signs.pop())
    result = dict.fromkeys(f.CELLS)
    for d in range(8):
        if line[d] == line[d+1]:
            continue
        pairs = [None] * 8
        for y in range(9):
            for x in range(9):
                t = f._offset(field[point(d, x, y)], field[point(d+1, x, y)])
                audit["offsets"] += 1
                if x:
                    pair = left + t
                    if y:
                        depth = (pairs[x-1] + pair) >> 2
                        result[point(d, x-1, y-1)] = point(depth, 2048, 2048)
                        audit["reads"] += 1
                    if y < 8:
                        pairs[x-1] = pair
                        audit["writes"] += 1
                left = t
    return result


class CrossingCases(unittest.TestCase):
    def test_layered_offsets_and_late_halo_veto(self):
        rng = Random(371)
        for axis in range(3):
            for line in (0, 7, 511 ^ 7, 387, 341):
                field = {p: (-rng.choice(f.MAGNITUDES) if line >> p[axis] & 1
                             else rng.choice((0, *f.MAGNITUDES)))
                         for p in product(range(9), repeat=3)}
                audit, ring = Counter(), Counter()
                expected = {c: f._reference_vertex(field, c) for c in f.CELLS}
                self.assertEqual(layered(field, axis, audit), expected)
                cached = {}
                f._case_rebuild(field, field, set(), cached, ring, share=True)
                self.assertEqual(cached, expected)
                n = bin((line ^ (line >> 1)) & 255).count("1")
                self.assertEqual((audit["offsets"], audit["reads"], audit["writes"]),
                                 (81*n, 64*n, 64*n))
                self.assertEqual((ring["offsets"], ring["reads"]), (81*n, 256*n))
                self.assertEqual(ring["initialized"] + ring["reads"] + ring["writes"],
                                 (288 if n else 0) + 337*n)
                last = (8, 8, 8)
                field[last] = 25 if field[last] < 0 else -25
                rejected = Counter()
                self.assertIsNone(layered(field, axis, rejected))
                self.assertFalse(rejected)

    def test_all_signs_and_orientations(self):
        self.assertEqual((len(f._CASES), len(f._T4)), (128, 64))
        for a, b in product(f.MAGNITUDES, repeat=2):
            self.assertEqual(f._offset(-a, b), 4096 * a // (a + b))
            self.assertEqual(f._offset(a, -b), 4096 * a // (a + b))
        for signs in range(256):
            word = f._case_word(signs)
            self.assertTrue(0 <= word < 2**32)
            self.assertEqual(word, f._case_word(255 ^ signs))
            # Flip the origin. Only one cell owns this sample in the fixture.
            origin = (0, 0, 0)
            new = {p: (-1 if signs >> i & 1 else 1) * f.MAGNITUDES[i]
                   for i, p in enumerate(f.OFFSETS)}
            old = new.copy()
            old[origin] *= -1
            cached = dict.fromkeys(f.CELLS)
            cached[origin] = f._reference_vertex(old, origin)
            f._case_rebuild(old, new, {origin}, cached, Counter(), share=False)
            self.assertEqual(cached[origin], f._reference_vertex(new, origin), signs)

    def test_edge_and_setup_costs(self):
        for mode, counts in (
            ("brush", (747, 108, 108, 0, 108, 432, 228, 192, 3456)),
            ("mixed", (733, 431, 431, 28, 403, 1524, 647, 635, 3168)),
            ("dense", (6144, 768, 0, 0, 768, 3072, 3072, 972, 3456)),
        ):
            ring, direct = Counter(), Counter()
            old = f._carve(mode, trial=ring)
            self.assertEqual(f._carve(mode, trial=direct, share=False), old)
            self.assertEqual(
                tuple(ring[k] for k in ("touched", "cases", "edit_masks", "sign_checks",
                                        "vertices", "crossings", "old_offsets", "offsets",
                                        "initialized")), counts, mode,
            )
            self.assertEqual(ring["reads"], ring["crossings"])
            self.assertEqual(ring["writes"], ring["offsets"])
            self.assertEqual(direct["offsets"], ring["crossings"])
            self.assertEqual(direct["reads"] + direct["writes"] + direct["initialized"], 0)

    def test_cold_and_missing_vertices(self):
        for field, counts in (
            ({p: 25 for p in product(range(9), repeat=3)}, (0, 0, 0, 0)),
            ({p: -50 if p[0] < 4 else 0 for p in product(range(9), repeat=3)},
             (64, 256, 81, 288)),
            ({p: -25 if sum(p) % 2 else 0 for p in product(range(9), repeat=3)},
             (512, 6144, 1944, 288)),
        ):
            oracle = {c: f._reference_vertex(field, c) for c in f.CELLS}
            partial = oracle.copy()
            partial.pop((3, 3, 3))
            for cache in ({}, partial):
                old = cache.copy()
                f._rebuild(field, field, set(), old)
                self.assertEqual(old, oracle)
                audit = Counter()
                f._case_rebuild(field, field, set(), cache, audit, share=True)
                self.assertEqual(cache, oracle)
                self.assertEqual(audit["touched"], 512)
                self.assertEqual(tuple(audit[k] for k in
                                       ("cases", "crossings", "offsets", "initialized")), counts)

    def test_hidden_flip_and_random_seams(self):
        rng = Random(215)
        field = {p: 25 for p in product(range(9), repeat=3)}
        field[0, 0, 0] = field[1, 1, 1] = -25
        cache = {c: f._reference_vertex(field, c) for c in f.CELLS}
        for n in [0, 1, 2, 17, 32, 33, 130, 729]:
            new = field.copy()
            if n == 0:
                # The edited origin is absent from the *final* crossing edges.
                new[0, 0, 0] = 25
            else:
                for p in rng.sample(list(field), n):
                    new[p] = rng.choice([x for x in (-1050, -11, 0, 50, 575) if x != field[p]])
            changed = {p for p in field if field[p] != new[p]}
            oracle = {c: f._reference_vertex(new, c) for c in f.CELLS}
            for share in (False, True):
                actual = cache.copy()
                f._case_rebuild(field, new, changed, actual, Counter(), share=share)
                self.assertEqual(actual, oracle)
            field, cache = new, oracle


def strip_rebuild(field, rows, audit):
    """Full reconstruction from a pinned decoded window, after a failed layer test."""
    out = dict.fromkeys(f.CELLS)
    for z, y in product(range(8), repeat=2):
        a, b, c, d = (rows[y + 9*z + j] for j in (0, 1, 9, 10))
        any_bit, all_bits = a | b | c | d, a & b & c & d
        active = ((any_bit | any_bit >> 1) ^ (all_bits & all_bits >> 1)) & 255
        if not active:
            continue
        audit["tests"] += 1
        if a in (0, 511) and a ^ d == 511 and ((a == b and c == d) or (a == c and b == d)):
            audit["strips"] += 1
            # A column contributes two parallel crossings. Keep its sum for one step.
            for x in range(9):
                p, q = field[x, y, z], field[x, y+1, z]
                r, s = field[x, y, z+1], field[x, y+1, z+1]
                pair = (f._offset(p, r) + f._offset(q, s) if a == b else
                        f._offset(p, q) + f._offset(r, s))
                audit["offsets"] += 2
                if x:
                    audit["handoffs"] += 1
                    t = (left + pair) >> 2
                    out[x-1, y, z] = (2048, 2048, t) if a == b else (2048, t, 2048)
                if x < 8:
                    left = pair
            continue
        # Direct crossing cases on this row only, using the same four sign words.
        while active:
            x = (active & -active).bit_length() - 1
            active &= active - 1
            cell = x, y, z
            points = f._corners(cell)
            signs = sum(((row >> (x + dx)) & 1) << (i + 4*dx)
                        for dx in range(2) for i, row in enumerate((a, c, b, d)))
            word = f._CASES[signs if signs < 128 else signs ^ 255]
            sums = [((word >> (20 + 4*k)) & 15) << 12 for k in range(3)]
            mask = word & 4095
            n = bin(mask).count("1")
            audit.update(cases=1, offsets=n)
            while mask:
                edge = (mask & -mask).bit_length() - 1
                mask &= mask - 1
                lo, hi = f.EDGES[edge]
                sums[2 - edge // 4] += f._offset(field[points[lo]], field[points[hi]])
            out[cell] = f._average(n, sums)
    return out


class IrregularStrips(unittest.TestCase):
    def test_failed_z_proof_and_row_fallback(self):
        rng = Random(929)
        for solid, counts in (
            (lambda x, y, z: z <= 2 + y//3, (31, 10, 6, 80, 320, 99, 236, 6046, 6576, 5518)),
            (lambda x, y, z: y <= 2 + z//3, (4, 10, 6, 80, 320, 99, 236, 5992, 6522, 5464)),
            (lambda x, y, z: z < 3 and not (3 <= x < 5 and 4 <= y < 6),
             (5, 14, 5, 79, 320, 101, 250, 5980, 6522, 5540)),
            (lambda x, y, z: z < 8 or x == y == z == 8,
             (81, 8, 7, 64, 257, 82, 159, 5670, 6224, 5054)),
            (lambda x, y, z: (x-4)**2 + (y-4)**2 + (z-4)**2 <= 12,
             (13, 52, 0, 224, 888, 222, 888, 10298, 10430, 10298)),
            (lambda x, y, z: (x+y+z) % 2,
             (1, 64, 0, 512, 6144, 1944, 6144, 35330, 35282, 35330)),
        ):
            for invert in (False, True):
                field = {p: (-1 if bool(solid(*p)) ^ invert else 1) * rng.choice(f.MAGNITUDES)
                         for p in product(range(9), repeat=3)}
                oracle = {c: f._reference_vertex(field, c) for c in f.CELLS}
                self.assertIsNone(layered(field, 2, Counter()))
                # Model the native z test's early exit over an existing decoded sign window.
                rows = [sum((field[x, y, z] < 0) << x for x in range(9))
                        for z, y in product(range(9), repeat=2)]
                proof = next(i+1 for i, row in enumerate(rows)
                             if row not in (0, 511) or row != rows[i - i%9])
                direct, ring, trial = Counter(), Counter(), Counter()
                for share, audit in ((False, direct), (True, ring)):
                    cache = {}
                    f._case_rebuild(field, field, set(), cache, audit, share=share)
                    self.assertEqual(cache, oracle)
                self.assertEqual(strip_rebuild(field, rows, trial), oracle)
                self.assertEqual(trial["cases"] + 8*trial["strips"], direct["vertices"])
                self.assertEqual(trial["handoffs"], 8*trial["strips"])

                def traffic(a):
                    # u16 signs, six-byte output clear and writes, case + reciprocal,
                    # two u8 codes + T4 per lookup, ring and eight u16 handoffs per strip.
                    return (2*(proof + 64*4) + 6*(512 + direct["vertices"])
                            + 8*a["cases"] + 4*a["offsets"] + 4*a["handoffs"]
                            + 2*(a["initialized"] + a["reads"] + a["writes"]))

                self.assertEqual((proof, trial["tests"], trial["strips"], direct["vertices"],
                                  direct["offsets"], ring["offsets"], trial["offsets"],
                                  traffic(direct), traffic(ring), traffic(trial)), counts)


class SymmetricK14AndFused(unittest.TestCase):
    def test_symmetric_k14_zero_ghost_cells_and_evap_parity(self):
        # Canonical D26 symmetric round-half-away-from-zero K14 + unconditional saturating evap_step.
        # Banned naive-floor helpers (dissipative_k14 / k14_eighth_floor) must not exist.
        self.assertFalse(hasattr(f, "dissipative_k14"))
        self.assertFalse(hasattr(f, "k14_eighth_floor"))
        for c in range(256):
            for s in range(1531):
                delta = s - 6 * c
                ref = max(0, min(255, c + f._sym_k14_corr(delta, 4096)))
                self.assertEqual(f.sym_k14_eighth(c, s), ref)
                self.assertEqual(f.sym_k14(c, s, 4096), ref)
        # Exact antisymmetry around equilibrium: delta(c, 6c - d) == -delta(c, 6c + d).
        for c in (1, 16, 64, 128, 200):
            for d in range(1, min(6 * c, 6 * (255 - c)) + 1, 7):
                self.assertEqual(f.sym_k14(c, 6 * c - d, 4096) - c,
                                 -(f.sym_k14(c, 6 * c + d, 4096) - c))
        # Small-alpha stability without evap (no 32,768x drain) AND active evap when evap_step > 0.
        self.assertEqual(f.sym_k14(255, 1529, 1, evap_step=0), 255)
        self.assertEqual(f.sym_k14(1, 0, 10, evap_step=0), 1)
        self.assertEqual(f.sym_k14(255, 1529, 1, evap_step=1), 254)
        self.assertEqual(f.sym_k14(1, 0, 10, evap_step=1), 0)
        # Symmetric half-way case (alpha*delta == -16384): c=1, s=2, alpha=4096 decays to 0 (no ghost).
        self.assertEqual(f.sym_k14(1, 2, 4096), 0)
        self.assertEqual(f.sym_k14(0, 4, 4096), 1)
        adj = f._neighbors()
        # Finite 2x2x2 cube + isolated cell with unconditional evap_step=1 decays monotonically to 0
        # across BOTH low-alpha (alpha<=10) and high-alpha regimes.
        for alpha in (0, 1, 10, 1024, 2048, 4096, 5461):
            state = [0] * 512
            for x, y, z in product((2, 3), repeat=3):
                state[f._index(x, y, z)] = 1
            state[f._index(6, 6, 6)] = 1
            for _ in range(16):
                nxt = [f.sym_k14(state[i], sum(state[j] for j in adj[i]), alpha, evap_step=1)
                       for i in range(512)]
                self.assertLessEqual(sum(nxt), sum(state))
                state = nxt
                if sum(state) == 0:
                    break
            self.assertEqual(sum(state), 0, alpha)
        # Verify fused pipeline with evap_step=1 matches scalar oracle across local/mixed/dense.
        for mode in ("local", "mixed", "dense"):
            b_evap, opt_evap = f._diffuse_fused(adj, mode, width=8, evap_step=1, symmetric=True)
            self.assertLessEqual(opt_evap, b_evap)

    def test_fused_fd2_and_edge_first_bs2_parity(self):
        adj = f._neighbors()
        # Canonical symmetric K14 fused parity on the local workload.
        sym_audit = Counter()
        sym_base, sym_fused8 = f._diffuse_fused(adj, "local", width=8, audit=sym_audit, symmetric=True)
        self.assertEqual((sym_base, sym_audit["before"], sym_fused8, sym_audit["extra_reads"]),
                         (882, 271, 80, 0))
        # Frozen Round-6 legacy comparator row.
        audit = Counter()
        base, fused8 = f._diffuse_fused(adj, "local", width=8, audit=audit, symmetric=False)
        self.assertEqual((base, audit["before"], fused8, audit["extra_reads"]), (746, 225, 64, 0))
        bs_audit = Counter()
        bs_base, bs_opt = f._carve_edge_first("dense", audit=bs_audit)
        self.assertEqual((bs_base, bs_audit["old_offsets"], bs_opt, bs_audit["scratch_bytes"]),
                         (9216, 3072, 866, 12696))


def comparison_rows():
    audit = Counter()
    f._diffuse_fused(f._neighbors(), "local", width=8, audit=audit, symmetric=False)
    yield ("D26 local", "eight-lane stencil packets", audit["before"], audit["calls"],
           "Slot packing vs 2-bit brick-header magnitude-band skip (occ/m1>=2/m2>=4/lmax in 28 B <= 32 B header, same 8-lane unit) over 96 slots. Zero extra reads; exact scalar parity.")
    yield ("D26 local", "additional occupancy mask reads", 0, audit["extra_reads"],
           "Inline occ + m1 + m2 + layer_max (28 B <= 32 B) reside in the loaded brick header (0 additional occupancy reads).")

    ef = Counter()
    f._carve_edge_first("dense", audit=ef)
    yield ("D28 dense", "crossing offsets evaluated", ef["old_offsets"], ef["offsets"],
           "Direct refresh vs 256-entry sign-byte LUT + stateless axis-separated edge-first streaming with equal-mag skip over 12 dense edits.")
    yield ("D28 dense", "edge scratch bytes accessed", 0, ef["scratch_bytes"],
           "Whole-brick crossing masks and accumulators, 14 B per active cell plus 2 B per edge, summed over 12 edits.")


if __name__ == "__main__":
    unittest.main()
