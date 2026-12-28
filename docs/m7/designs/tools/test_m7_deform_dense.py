"""New D4/D6 dense controls. The historical 83 comparisons remain fixed."""
from pathlib import Path
import math
import random
import struct
import sys
import unittest

if __package__:
    from .experiments import deformation as d
    from .test_m7_skinning import pack_velocity
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import deformation as d
    from test_m7_skinning import pack_velocity


def roster(tick, groups):
    return tuple(d.LocalSample(17, tick+i%groups, tick+i%groups-2) for i in range(51))


def distinct_history():
    return tuple(s._replace(held_y=200+i) for i, s in enumerate(roster(220, 1)))


class DenseCut(unittest.TestCase):
    def check_c_draws(self, pool, samples):
        """Independent draw reader. Decode every logical C corner from its redirected planes."""
        self.assertEqual(len(pool.descriptors), 128)
        for i, (actor, part) in enumerate(d.C_BLOCKS, d.C_FIRST):
            sample = samples[actor-9]
            desc = pool.descriptors[i]
            self.assertTrue(desc.velocity_valid)
            pos, shade, _, velocity = (v*4 for v in desc.plane_words)
            self.assertEqual(pool.data[shade:shade+2688], bytes(2688))
            expected = pack_velocity((0, (sample.current_y-sample.held_y)/4096, 0),
                                     1/16, (4,5,4), 3)
            self.assertEqual(pool.data[velocity:velocity+2688], struct.pack("<H", expected)*1344)
            codes = struct.unpack_from("<1344I", pool.data, pos)
            self.assertTrue(all((v & 1023, (v >> 10) & 2047, v >> 21) ==
                                (j % 42, sample.current_y+j//42, part+1)
                                for j, v in enumerate(codes)))

    def test_cold_and_changing_four_pose_sets(self):
        pool = d.DenseCut(limit=3388088)
        self.assertEqual(len(pool.data), 3390040 - 122*16)
        self.assertEqual(d.LIMIT-len(pool.data), 19784)
        with self.assertRaises(BufferError):
            d.DenseCut(limit=len(pool.data)-1)
        self.assertEqual(len(d.C_BLOCKS), 88)
        for tick in (92, 93, 94):
            samples = roster(tick, 4)
            before, after, aliases, comparisons = pool.submit(samples, tick, birth=tick==92)
            self.assertEqual((before, after), (3059840, 2199680) if tick==92 else (3251840, 2391680))
            self.assertEqual((aliases, comparisons), (80, 80))
            self.assertEqual(88 * 1344 * 8 - (before-after), 86016)
            self.check_c_draws(pool, samples)
            if tick == 92:
                for i in (9, 10):
                    r, desc = pool.ranges[i], pool.descriptors[i]
                    self.assertFalse(desc.velocity_valid)
                    self.assertEqual(pool.data[4*desc.plane_words[3]:r.end], d.POISON*96000)
            pool.retire(pool.reader)

    def test_unique_held_churn_misses_and_scratch_dropback(self):
        pool = d.DenseCut()
        common = roster(220, 1)
        revisions = tuple(s._replace(revision=i+1) for i, s in enumerate(common))
        for samples, args, expected in (
                (common, {}, (2327168, 86, 86)),
                (roster(220, 51), {}, (3251840, 0, 0)),
                (distinct_history(), {}, (3251840, 0, 86)),
                (revisions, {}, (3251840, 0, 86)),
                (roster(220, 4), dict(collide=True), (3122816, 12, 87)),
                (common, dict(scratch=255), (3251840, 0, 0))):
            self.assertEqual(pool.submit(samples, 40, **args), (3251840, *expected))
            self.check_c_draws(pool, samples)
            pool.retire(pool.reader)

    def test_unpresented_writer_pins_recovery_and_atomic_refusal(self):
        pool = d.DenseCut()
        accepted = roster(210, 4)
        pool.submit(accepted, 1)
        old = pool.reader
        pool.retire(old)
        attempted = roster(220, 4)
        pool.submit(attempted, 2)
        lost = pool.reader
        # Rebuild using each accepted predecessor, including all aliases that now split.
        retry = tuple(d.LocalSample(17, 230, sample.current_y) for sample in accepted)
        before = bytes(pool.data)
        with self.assertRaises(BufferError):
            pool.retire(old)
        with self.assertRaises(BufferError):
            pool.submit(retry, 3)
        self.assertEqual(pool.data, before)
        pool.retire(lost)
        for bad in (False, 2017, -1, 600):
            with self.assertRaises(ValueError):
                pool.submit(retry[:-1] + (retry[-1]._replace(current_y=bad),), 3)
            self.assertEqual(pool.data, before)
        pool.submit(retry, 3)
        self.check_c_draws(pool, retry)
        rebuilt = d.DenseCut()
        with self.assertRaises(BufferError):
            rebuilt.retire(pool.reader)
        rebuilt.submit(retry, 3)
        self.check_c_draws(rebuilt, retry)
        self.assertEqual(rebuilt.owners, pool.owners)
        # A stale header at the last split rejects before any plane changes.
        rebuilt.retire(rebuilt.reader)
        rebuilt.data[rebuilt.ranges[5].start] ^= 1
        before = bytes(rebuilt.data)
        with self.assertRaisesRegex(AssertionError, "stale"):
            rebuilt.submit(accepted, 4)
        self.assertEqual(rebuilt.data, before)


POINTS = tuple((i % 16, i//16, 0) for i in range(256))
BOUNDS = (0, 0, 0), (15, 15, 0)
PRIOR = tuple((i*31) & 255 for i in range(256))


def flat_marks():
    return [d.LocalMark((8,8,0), 24+i, (17*i+11)&255) for i in range(16)]


def tied_marks(z, radius):
    return [d.LocalMark((2+4*(i%4), 2+4*(i//4), z), radius, 220) for i in range(16)]


def dense_marks(marks, points, prior):
    out = []
    for point, initial in zip(points, prior):
        value = initial
        for m in marks:
            distance = math.sqrt(sum((x-y)**2 for x, y in zip(m.centre, point)))
            if distance >= m.radius:
                continue
            if distance <= m.radius/2:
                value = max(value, m.level)
            else:
                u = (distance-m.radius/2)/(m.radius/2)
                value = max(value, m.level * (1 - (u*u)*(3 - 2*u)))
        out.append(value)
    return tuple(out)


class OneProxy(unittest.TestCase):
    def check(self, marks, prior=PRIOR, bounds=BOUNDS, scratch=224, points=POINTS):
        out, visits = d.one_proxy(marks, points, prior, bounds, block_scratch=scratch)
        self.assertEqual(out, dense_marks(marks, points, prior))
        return visits

    def test_original_control_and_nonconstant_falloff(self):
        self.assertEqual(d._marks(True)["optimized"], 272)
        marks = [d.LocalMark((2+4*(i%4), 2+4*(i//4), 0), 3, (17*i+11)&255)
                 for i in range(16)]
        for r, cap in ((24, 17), (16, 512)):
            marks[14] = d.LocalMark((8,8,0), r, 249)
            self.assertLessEqual(self.check(marks), cap)
        # The plateau route also reproduces the fixed stand-in tile byte-for-byte.
        flat = flat_marks()
        self.assertEqual(self.check(flat), 17)
        self.assertLessEqual(self.check(flat, bounds=None), 272)
        self.assertEqual(dense_marks(flat, POINTS, PRIOR), tuple(max(v, 249) for v in PRIOR))

    def test_tied_peaks_scattered_and_adverse_solid_overlap(self):
        marks = tied_marks(2, 3)
        self.assertLessEqual(self.check(marks, bytes(256)), 600)
        self.assertLessEqual(self.check(marks, bytes(256), scratch=223), 4113)
        # Every AABB intersects every sphere, but sub-quadrant ub/lb dominance prunes 15/16.
        broad = tied_marks(20, 32)
        self.assertLessEqual(self.check(broad, bytes(256)), 1024)
        self.assertLessEqual(self.check(broad, bytes(256), scratch=0), 4113)

    def test_deletion_refit_boundary_and_full_churn(self):
        marks = [d.LocalMark((0, 0, 0), 10, 227), d.LocalMark((5, 0, 0), 1, 226)]
        self.assertEqual(self.check(marks, points=[(5,0,0)]*256,
                                    bounds=((0,0,0),(5,0,0))), 3)
        self.check(marks[1:])
        with self.assertRaises(ValueError):
            self.check(marks, bounds=((0,0,0),(14,15,0)))
        for bad in (0, 1.0, -1, True, 65536):
            with self.assertRaises(ValueError):
                self.check([marks[0]._replace(radius=bad)])
        rng = random.Random(713)
        for n in range(1, 17):
            for ties in (True, False):
                rows = [d.LocalMark((rng.randrange(16), rng.randrange(16), rng.randrange(6)),
                                    rng.randrange(1, 27), 230 if ties else rng.randrange(256))
                        for _ in range(n)]
                self.check(rows, rng.randbytes(256))
                self.check(rows[::-1], bytes(256))


def comparison_rows():
    pool = d.DenseCut()
    gpu_pool = d.GpuPullPlacement(True)
    yield ("D4 L22 continuous placement", "reserved bytes",
           d._Placement(True, limit=0).reserved, gpu_pool.reserved,
           "All materialized deformed planes vs unadopted GPU-pull experiment (welded cloth planes + SkinWord4V2 TRS bone palettes for 122 non-cloth spans, alignment and pressure).")
    for name, samples in (("four pose pairs", roster(93, 4)), ("distinct histories", distinct_history())):
        before, after_dense, _, checks = pool.submit(samples, 93)
        pool.retire(pool.reader)
        if name == "four pose pairs":
            _, after_gpu = gpu_pool.submit(random.Random(93), False)
            yield ("D4 L22 " + name, "plane bytes written", before, after_gpu,
                   f"Materialized deformed planes vs unadopted GPU-pull experiment (welded cloth planes + TRS bone palettes across all 128 spans; dense cut verified at {after_dense:,} B with {checks} key checks).")
        else:
            yield ("D4 L22 " + name, "plane bytes written", before, after_dense,
                   f"Adverse distinct-history CPU-fallback control (all 128 actors unique, 0 cross-actor plane aliases; {checks} key checks).")
    for name, marks, prior in (("full plateau", flat_marks(), PRIOR),
                               ("localized ties", tied_marks(2, 3), bytes(256)),
                               ("broad ties", tied_marks(20, 32), bytes(256))):
        out, visits = d.one_proxy(marks, POINTS, prior, BOUNDS, block_scratch=224)
        if out != dense_marks(marks, POINTS, prior):
            raise AssertionError("single-proxy replay mismatch")
        yield ("D6 O7 " + name, "mark visits", len(marks)*len(POINTS), visits,
               "Dense scan vs hierarchical 4×(8×8)→4×(4×4) sub-quadrant ub/lb dominance pruning on a 16×16 single-proxy tile. Includes rank and sub-block bound probes.")


if __name__ == "__main__":
    unittest.main()
