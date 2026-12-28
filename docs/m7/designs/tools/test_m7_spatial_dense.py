"""Dense M6 spacing, frustum support and nearest-outline controls."""
from itertools import product
from math import sqrt
from pathlib import Path
from random import Random
from struct import pack, unpack
import sys
import unittest
from unittest.mock import patch

if __package__:
    from .experiments import spatial as s
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import spatial as s


def f(x):
    return unpack('<f', pack('<f', x))[0]


def dot(a, b, c, d):
    return f(f(a*b) + f(c*d))


def scalar_lean(actor, want, actors):
    """Direct f32 transcription of crowd.rs::lean_on for decoded rows."""
    me, x, y, z, spacing, foe = actor
    if spacing <= 0:
        return 0., 0.
    wx, wz = want
    wanted = f(sqrt(dot(wx, wx, wz, wz)))
    hx, hz = (f(wx/wanted), f(wz/wanted)) if wanted else (0., 0.)
    rx, rz = -hz, hx
    lx = lz = held = 0.
    for other, ox, oy, oz, _, _ in actors:
        dx = f(x-ox)
        if dx >= spacing or dx <= -spacing or other in (me, foe):
            continue
        dz, dy = f(z-oz), f(y-oy)
        squared = dot(dx, dx, dz, dz)
        if squared >= f(spacing*spacing) or abs(dy) > 1.5:
            continue
        distance = f(sqrt(squared))
        if distance < f(.001):
            ax, az = (1. if me < other else -1.), 0.
        else:
            ax, az = f(dx/distance), f(dz/distance)
        closeness = f(1 - f(distance/spacing))
        lx = f(lx + f(f(ax*closeness)*3))
        lz = f(lz + f(f(az*closeness)*3))
        ahead = -dot(ax, hx, az, hz)
        if ahead > 0:
            beside = dot(ax, rx, az, rz)
            side = 1 if beside > 0 or (beside == 0 and me < other) else -1
            step = f(f(f(side*f(1-abs(beside))*ahead)*closeness)*3)
            lx, lz = f(lx + f(rx*step)), f(lz + f(rz*step))
            held = f(held + f(ahead*closeness))
    held = min(1., f(4*held))
    return f(lx-f(wx*held)), f(lz-f(wz*held))


def _full_stack():
    rows = [(i, 0, 0, 0, f(1.2), None) for i in range(1, 257)]
    return rows, [(0., 1.)]*len(rows)


class DenseSpacing(unittest.TestCase):
    def compare(self, rows, wants, *, reuse=False):
        out, reads, adds = s.stacked_lean(rows, wants, reuse=reuse)
        self.assertIsNotNone(out)
        self.assertEqual(len(out), len(rows))
        for row, want, lean in zip(rows, wants, out):
            expected = scalar_lean(row, want, rows)
            self.assertEqual(pack('<2f', *lean), pack('<2f', *expected), (row, want))
        return reads, adds

    def test_full_straight_and_turning(self):
        rows, wants = _full_stack()
        self.assertEqual(s._check_crowd(rows, 256), 65792)
        self.assertEqual(self.compare(rows, wants), (512, 0))
        self.assertEqual(self.compare(rows, [(f(.7), 0.), (-1., -0.)]*128), (512, 0))
        self.assertEqual(self.compare(rows, [(f(.7), f(-.13))]*256), (512, 228480))

    def test_diagonal_prefix_is_ordered_and_reusable_only_between_observers(self):
        rows, _ = _full_stack()
        self.assertEqual(self.compare(rows[:2], [(1., -1.)]*2, reuse=True), (4, 7))
        for n in (16, 64, 256):
            wants = [(f(.7), f(-.13))] * n
            expected = 5 * (n - 1) + n * (n - 1) // 2
            self.assertEqual(self.compare(rows[:n], wants, reuse=True), (2*n, expected))
        # Negative X steps sideways on higher IDs; lower IDs sum exact -3*below
        # in f32 without changing higher-ID rounding.
        self.assertEqual(self.compare(rows[:16], [(f(-.7), f(.13))]*16, reuse=True),
                         (32, 600))
        # Operation counts of this Python replay. The native kernel has its own count.
        self.assertEqual(self.compare(rows, [(f(-.7), f(.13))]*256, reuse=True), (512, 163200))
        rng = Random(201)
        headings = [(2**-60, 1.), (1., -2**-60), (1., 0.), (-1., -0.), (0., 0.),
                    (f(.7), f(.13)), (f(.7), f(-.13)), (f(-.7), f(.13))]
        for _ in range(64):
            wants = [rng.choice(headings) for _ in range(6) for _ in range(3)]
            mixed = [(i, -2., rng.choice((0., 1.5)), 1., rng.choice((0., 1., 2**-60)),
                      rng.choice((None, None, None, 2, 8))) for i in range(1, 19)]
            self.compare(mixed, wants, reuse=True)
        for axis in (float("nan"), float("inf"), 2**-80, .7, True):
            self.assertEqual(s.stacked_lean(rows, [(1., 1.)]*255 + [(axis, 1.)], reuse=True),
                             (None, 256, 0))

    def test_eligible_churn_and_foe_rank(self):
        rng = Random(613)
        for count in (1, 2, 31, 32, 64, 65, 128, 255):
            keys = sorted(rng.sample(range(1, 5000), count))
            rows = [(key, -8, rng.choice((0., 1.5)), -2, rng.choice((0., 2**-60, 2.)),
                     rng.choice((None, key, 2**32-1, 1, rng.choice(keys)))) for key in keys]
            wants = [rng.choice(((0., -0.), (1., 0.), (-1., 0.), (0., -1.), (2**-60, 1.),
                                 (f(rng.uniform(-1, 1)), f(rng.uniform(-1, 1))))) for _ in keys]
            reads, _ = self.compare(rows, wants)
            self.assertLessEqual(reads, count*(2+count.bit_length()))
        # The lowest ID may itself be the excluded foe. A binary search
        # on a full snapshot then needs all nine probes.
        rows = [(key, 0, 0, 0, 1., 1) for key in range(1, 257)]
        self.assertEqual(s.stacked_lean(rows, [(0., 0.)]*256)[1], 512 + 9*255)

    def test_late_failure_pays_proof_then_original_work(self):
        rows = [(i, 0, 0, 0, 1, None) for i in range(1, 257)]
        wants = [(0., 1.)]*256
        for index, value in ((0, 1), (0, True), (0, 2**32), (1, 2**-30), (2, f(1.50001)),
                             (3, float('nan')), (4, 2**-100), (4, 3.), (5, False)):
            row = list(rows[-1])
            row[index] = value
            self.assertEqual(s.stacked_lean(rows[:-1]+[tuple(row)], wants), (None, 256, 0))
        self.assertEqual(s.stacked_lean(rows[::-1], wants), (None, 2, 0))
        self.assertEqual(s.stacked_lean(rows+rows[:1], wants+wants[:1]), (None, 0, 0))
        self.assertEqual(s.stacked_lean(rows, wants[:-1]+[(0., 2**-80)]), (None, 256, 0))
        with self.assertRaises(ValueError):
            list(s._ranks(-1))

    def test_scrambled_clusters_retain_source_order_on_fallback(self):
        rng = Random(524)
        rows = [(k, 8*(k%4), 0, 3, 1, None) for k in range(1, 257)]
        for _ in range(4):
            rng.shuffle(rows)
            self.assertIsNone(s.stacked_lean(rows, [(1., 0.)]*256)[0])
            masks, reads = s._crowd(rows, 256)
            self.assertEqual(reads, 256)
            for actor, mask in zip(rows, masks):
                self.assertEqual(s._neighbors(actor, rows, s._ranks(mask)),
                                 s._neighbors(actor, rows, range(256)))


def _interleaved_field():
    # Alternating near and far keeps the plane live on every block.
    boxes = [((-100, 0, 0), (1, 1, 1)), ((100, 0, 0), (1, 1, 1))]*3125
    return boxes, s._planes([((1, 0, 0), 0)])


def paired_blocks(boxes, planes):
    """D15. Keep the source order. Refit a pair as contiguous or even/odd."""
    result = [None] * len(boxes)
    blocks = splits = work = 0
    for start in range(0, len(boxes), 64):
        part = boxes[start:start+64]
        split = len(part) > 32 and any(
            abs(a-b) > 8*max(1, abs(a-c), abs(b-d))
            for a, b, c, d in zip(*(p for p, _ in part[:4])))
        splits += split
        for sub in range((len(part)+31)//32):
            blocks += 1
            ranks = range(sub, len(part), 2) if split else range(32*sub, min(32*sub+32, len(part)))
            visible, cost = s._blocked([part[i] for i in ranks], planes, tight=True)
            work += cost
            for i, verdict in zip(ranks, visible):
                result[start+i] = verdict
    return result, work, blocks, splits


class DenseField(unittest.TestCase):
    def test_pair_selection_and_partial_masks(self):
        planes, forest, boundary = s._field_fixture(Random(93))
        woven = [box for pair in zip(forest[:3125], forest[3125:]) for box in pair]
        alternating, one = _interleaved_field()
        for boxes, view, expected in (
                (forest, planes, (3418, 196, 0)), (boundary, planes, (1960, 196, 0)),
                (woven, planes, (3785, 196, 98)), (alternating, one, (392, 196, 98))):
            visible, *work = paired_blocks(boxes, view)
            self.assertEqual(visible, s._flat(boxes, view)[0])
            self.assertEqual(tuple(work), expected)
        # Misleading anchors must only change work, including a late stale bound.
        for n in range(1, 131):
            boxes = alternating[:4] + forest[:max(0, n-4)]
            boxes = boxes[:n]
            boxes[-1] = ((0, 0, -20), (1, 1, 1))
            visible, _, count, _ = paired_blocks(boxes, planes)
            self.assertEqual((visible, count), (s._flat(boxes, planes)[0], (n+31)//32))
        # 196 packed descriptors, pair flags, validity bits and a rank mask.
        self.assertEqual(196*48 + 2*8 + 4*8 + 98*8, 10240)

    def compare(self, boxes, planes):
        ref, flat = s._flat(boxes, planes)
        old, coarse = s._blocked(boxes, planes)
        new, tight = s._blocked(boxes, planes, tight=True)
        self.assertEqual(old, ref)
        self.assertEqual(new, ref)
        rounded = [(tuple(map(f, p)), tuple(map(f, half))) for p, half in boxes]
        view = s._planes([(tuple(map(f, n)), f(w)) for n, _, w in planes])
        self.assertEqual(s._flat(rounded, view, single=True)[0],
                         s._blocked(rounded, view, single=True, tight=True)[0])
        return flat, coarse, tight

    def test_boundary_and_scrambled_whole_field(self):
        planes, forest, boundary = s._field_fixture(Random(93))
        self.assertEqual(self.compare(boundary, planes), (31250, 33210, 1960))
        self.assertEqual(self.compare(forest, planes), (21451, 3556, 3418))
        Random(93).shuffle(forest)
        self.assertEqual(self.compare(forest, planes), (21451, 13034, 13034))
        self.assertEqual(self.compare(*_interleaved_field()), (6250, 6642, 6642))

    def test_boundary_cost_including_added_radius_and_refit(self):
        planes, _, boxes = s._field_fixture(Random(93))
        with patch.object(s, '_dot', wraps=s._dot) as dot_product:
            s._blocked(boxes, planes, tight=True)
            self.assertEqual(dot_product.call_count, 196*5*4)
        blocks = [boxes[i:i+32] for i in range(0, len(boxes), 32)]
        components = [sum(map(len, s._bounds(block, True))) for block in blocks]
        self.assertEqual(4*sum(components), 9408)
        self.assertEqual(sum(k*(len(b)-1) for k, b in zip(components, blocks)), 72648)

    def test_invalid_support_stays_scalar(self):
        boxes = [((1, 1, 1), (1, 1, 1))]*32
        for planes in ([((1, 0, 0), (-1, 0, 0), -1)], s._planes([((float('nan'), 0, 0), 0)])):
            self.assertEqual(s._blocked(boxes, planes, tight=True), s._flat(boxes, planes))
        for bad in (-1, float('nan'), float('inf')):
            boxes[-1] = ((1, 1, 1), (bad, 0, 0))
            self.compare(boxes, s._planes([((-1, 0, 0), 0)]))

    def test_uneven_tail_straddles_and_one_row_refits(self):
        rng = Random(237)
        for n in (1, 31, 32, 33, 255):
            for _ in range(5):
                planes = s._planes([(tuple(rng.uniform(-1, 1) for _ in range(3)),
                                      rng.uniform(-2, 2)) for _ in range(5)])
                boxes = [(tuple(rng.uniform(-3, 3) for _ in range(3)),
                          tuple(rng.uniform(1, 4) for _ in range(3))) for _ in range(n)]
                self.compare(boxes, planes)
                boxes[-1] = ((0, 0, -10), (0, 0, 0))
                self.compare(boxes, planes)
        planes = s._planes([((1, 0, 0), 0)])
        boxes = [((-1, 0, 0), (1, 0, 0))]*32
        self.assertEqual(self.compare(boxes, planes), (32, 34, 2))
        boxes[-1] = ((-1, 0, 0), (.99997, 0, 0))
        self.assertEqual(self.compare(boxes, planes), (32, 34, 34))
        self.assertFalse(s._blocked(boxes, planes, tight=True)[0][-1])

    def test_bvh_in_mask_culling_parity_and_reductions(self):
        planes, forest, boundary = s._field_fixture(Random(93))
        inter, inter_planes = _interleaved_field()
        for boxes, view, ceiling in (
            (boundary, planes, 20),
            (forest, planes, 1000),
            (inter, inter_planes, 20),
        ):
            ref, _ = s._flat(boxes, view)
            actual, cost = s._bvh_cull(boxes, view)
            self.assertEqual(actual, ref)
            self.assertLessEqual(cost, ceiling)
            # Check f32 single-precision exact parity.
            rounded = [(tuple(map(f, p)), tuple(map(f, half))) for p, half in boxes]
            view32 = s._planes([(tuple(map(f, n)), f(w)) for n, _, w in view])
            self.assertEqual(s._bvh_cull(rounded, view32, single=True)[0],
                             s._flat(rounded, view32, single=True)[0])
        # Shuffled forest & NaN fallback stay bit-exact.
        shuffled = list(forest)
        Random(93).shuffle(shuffled)
        self.assertEqual(s._bvh_cull(shuffled, planes)[0], s._flat(shuffled, planes)[0])
        shuffled[0] = ((float("nan"), 0, 0), (1, 1, 1))
        self.assertEqual(s._bvh_cull(shuffled, planes)[0], s._flat(shuffled, planes)[0])


def scalar_outline(vertices, point):
    """graph.rs::closest_on_outline on finite local inputs."""
    x, z = point
    best = None, float('inf')
    a = vertices[-1]
    for b in vertices:
        dx, dz = f(b[0]-a[0]), f(b[2]-a[2])
        length = dot(dx, dx, dz, dz)
        numerator = dot(f(x-a[0]), dx, f(z-a[2]), dz)
        t = max(0., min(1., f(numerator/length)))
        on = tuple(f(p + f(f(q-p)*t)) for p, q in zip(a, b))
        ox, oz = f(x-on[0]), f(z-on[2])
        distance = dot(ox, ox, oz, oz)
        if distance < best[1]:
            best = on, distance
        a = b
    return best


_PATIO_CASES = ((12, 7), (2, 2))


class DensePatio(unittest.TestCase):
    def test_finite_reach_must_square_in_binary32_before_widening(self):
        corners = ((0, 0, 0), (2, 0, 0), (2, 0, 2), (0, 0, 2))
        point = (2 + 1/16, 2 + 4/16)
        hit = s.patio_hit(corners, s.certify_patio(corners), point)
        self.assertEqual(hit, scalar_outline(corners, point))
        distance = hit[1]
        reach = f(sqrt(distance))
        previous = unpack("<f", pack("<I", unpack("<I", pack("<f", reach))[0]-1))[0]
        self.assertLess(reach*reach, distance)
        self.assertEqual(f(reach*reach), distance)
        self.assertLess(f(previous*previous), distance)

    def test_original_work_and_after_ownership(self):
        for (size, reach), (before, after) in zip(_PATIO_CASES, ((1444, 225), (64, 64))):
            self.assertEqual(s._check_outlines(size, reach, detail=True),
                             dict(calls=[before, after], certified=after, old_edges=after*4,
                                  new_edges=0, point_tests=after, corner_checks=256,
                                  eligibility_bytes=8, projection_checks=after))

    def test_binary32_winding_corners_edges_and_stacked_heights(self):
        points = (-128, -64, -1, -1/16, 0, 1/16, 1, 2, 3, 12, 64, 128)
        for y, size in product((-3, 0, 1/16), (1/16, 2, 12, 64, 128)):
            corners = ((0, y, 0), (size, y, 0), (size, y, 2), (0, y, 2))
            for i, reverse in product(range(4), (0, 1)):
                rows = corners[i:] + corners[:i]
                if reverse:
                    rows = rows[::-1]
                proof = s.certify_patio(rows)
                self.assertIsNotNone(proof)
                for p in product(points, repeat=2):
                    actual = s.patio_hit(rows, proof, p)
                    if actual is None:
                        continue
                    expected = scalar_outline(rows, p)
                    self.assertEqual(pack('<3fd', *actual[0], actual[1]),
                                     pack('<3fd', *expected[0], expected[1]), (rows, p))

    def test_decline_uncertain_and_stale_generation(self):
        rows = ((0, 0, 0), (12, 0, 0), (12, 0, 2), (0, 0, 2))
        proof = s.certify_patio(rows)
        for point in ((1, 1), (1, 3), (.1, 0), (-0., 0.), (float('inf'), 1), (-128, 1), (1,)):
            self.assertIsNone(s.patio_hit(rows, proof, point))
        self.assertEqual(s.patio_hit(rows, proof, (13, 1)), ((12, 0, 1), 1))
        self.assertEqual(s.patio_hit(rows, proof, (13, 3)), ((12, 0, 2), 2))
        replacement = tuple(list(rows))
        self.assertIsNone(s.patio_hit(replacement, proof, (13, 3)))
        self.assertIsNone(s.patio_hit(rows, (rows, (0, 0, 0, 0)), (13, 3)))
        for bad in (list(rows), rows[:3], (rows[0], rows[2], rows[1], rows[3]),
                    rows[:3]+(rows[0],), rows[:3]+((0, 1, 2),), rows[:3]+((1, 0, 2),)):
            self.assertIsNone(s.certify_patio(bad))


def comparison_rows():
    rows, wants = _full_stack()
    output, reads, _ = s.stacked_lean(rows, wants)
    assert output is not None and len(output) == len(rows)
    visits = 0

    def ranks():
        nonlocal visits
        for rank in range(len(rows)):
            visits += 1
            yield rank

    for actor in rows:
        neighbors = s._neighbors(actor, rows, ranks())
        assert len(neighbors) == len(rows)-1
    for i in (0, len(rows)//2, len(rows)-1):
        assert output[i] == scalar_lean(rows[i], wants[i], rows)
    yield ("D14 coincident actors", "actor record visits", visits, reads,
           "Flat neighbor scan vs rank sums for 256 axial observers without foes. Includes stack validation and observer reads. Diagonal turns retain ordered additions.")

    planes, forest, boundary = s._field_fixture(Random(93))
    for label, boxes, view, prior in (("boundary", boundary, planes, s._flat),
                                      ("ordered forest", forest, planes, s._blocked),
                                      ("interleaved", *_interleaved_field(), s._flat)):
        expected, before = prior(boxes, view)
        actual, after = s._bvh_cull(boxes, view)
        assert actual == expected
        method = "Flat scan" if prior is s._flat else "Three-vector blocks"
        yield ("D15 " + label, "plane support tests", before, after,
               method + " vs 4-way spatial BVH with 6-bit plane in_mask for 6,250 chunks. Two tests per node plane. Cook-time BVH build outside metric.")

    for size, reach in _PATIO_CASES:
        work = s._check_outlines(size, reach, detail=True)
        yield (f"D18 {size} m patios", "squared distance evaluations", work["old_edges"],
               work["new_edges"] + work["point_tests"],
               f"Edge walk vs certified clamp after ownership at {reach} m reach. "
               f"Both keep {work['calls'][1]} outline queries. Add {work['corner_checks']} "
               f"vertex checks, {work['eligibility_bytes']} B flags and a guard per query.")


if __name__ == "__main__":
    unittest.main()
