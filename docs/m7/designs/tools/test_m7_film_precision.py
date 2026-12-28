"""FM4 shutter and AN6/BI5 haze controls. Rust standard library, no GPU required."""
from fractions import Fraction as F
from hashlib import sha256
from math import exp, hypot, nextafter, sqrt
from pathlib import Path
from random import Random
import shutil
from struct import Struct
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from .film_precision import haze as h
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from film_precision import haze as h

SRC = Path(__file__).resolve().parent / "film_precision"
HALF, SINGLE = Struct("<e"), Struct("<f")
GATE = h.Gate((0,)*3, (1,)*3, (1, .25, .5), 1, 2**-16, F(1, 255))
PROFILES = [(h.Layer(.02),), (h.Layer(.25),), (h.Layer(.02, .35, -.5),)]


def rounded(fmt, value):
    return fmt.unpack(fmt.pack(value))[0]


def triangle(d, z):
    return ((-d/2, 0, z), (d/2, 0, z), (0, d/4, z))


def at(values, weights):
    return sum(x*w for x, w in zip(values, weights))


def choose(draw, layers, gate=GATE, **options):
    return h.choose(draw, layers, gate, enabled=True, hazards=(), **options)


class Shutter(unittest.TestCase):
    def test_archived_metal_probe_sources_and_readback(self):
        # Historical regression guard only. Rerun probe.rs to test a device.
        header, a, b = (SRC / "apple_m5.txt").read_text().split("\nprobe --timing\n")
        for path in [*SRC.glob("*.rs"), *SRC.glob("*.wgsl")]:
            self.assertIn(sha256(path.read_bytes()).hexdigest()+"  "+path.name, header.splitlines())
        def checks(body):
            return [s for s in body.splitlines() if s and not s.startswith("timing ")]
        lines = checks(a)
        self.assertEqual(lines, checks(b))
        self.assertIn("transport 0/66040 mismatches, RGBA loads at 16 taps 264160 -> 222304", lines)
        for mode in ("Native", "Divide", "Product", "Pair", "PairProduct"):
            for plan in ("dense", "runs", "split"):
                row, = (s for s in lines if s.startswith(f"{mode} {plan}: "))
                counts = [int(x) for x in row.split("mean [")[1].split("]")[0].split(", ")]
                self.assertEqual(len(counts), 16)
                wrong = 248643 if mode == "Native" else 0
                self.assertEqual(sum(counts), wrong)
                self.assertIn(f"sum 0 divide {wrong} ", row)
                bits = "3fd55556" if wrong else "3fd55555"
                self.assertTrue(row.endswith(f"canary [{bits}, 45800000]"))
        self.assertIn("stale mask dense=false: 56998/66040 channels differ", lines)
        self.assertIn("stale mask dense=true: 0/66040 channels differ", lines)
        self.assertEqual([int(s.split()[3]) for s in lines if s.startswith("haze ")],
                         [1152, 1152, 18, 288])

    def test_integer_fallback_and_division(self):
        rustc = shutil.which("rustc") or str(Path.home() / ".cargo/bin/rustc")
        with TemporaryDirectory() as folder:
            exe = Path(folder) / "shutter"
            subprocess.run([rustc, "--edition=2024", "-D", "warnings", "-O",
                            "-C", "overflow-checks=yes", "--test", "shutter.rs", "-o", exe],
                           cwd=SRC, check=True, timeout=90)
            subprocess.run([exe, "--quiet"], check=True, timeout=60)

    def test_adverse_controls_and_center_repeat(self):
        def serial(row, fmt):
            a = 0.
            for x in row:
                a = rounded(fmt, a + rounded(HALF, x))
            return a, rounded(SINGLE, a / len(row))

        large = [4096.] + [2**-12]*15
        small = [1.] + [2**-12]*15
        self.assertEqual(serial(large, SINGLE), serial(large, HALF))
        self.assertEqual(serial(small, HALF), (1., .0625))
        self.assertEqual(serial(small, SINGLE), (1.003662109375, .0627288818359375))
        self.assertEqual(rounded(SINGLE, sum(large)), 4096.00390625)
        # A separate unjittered center must not influence the 3-tap beauty.
        row = [2., 2., 1.]
        self.assertNotEqual(serial(row, SINGLE), serial(row+[2.], SINGLE))
        self.assertEqual(SINGLE.pack(serial(row, SINGLE)[1]).hex(), "5555d53f")
        self.assertEqual(SINGLE.pack(5*rounded(SINGLE, 1/3)).hex(), "5655d53f")

    def test_four_extents_and_separate_bindings(self):
        # Useful payload, excluding pitch, readback, masks and command buffers.
        for w, height, plane, masks in [(1920, 1080, 33177600, 32640),
                                        (2560, 1440, 58982400, 57600),
                                        (3840, 2160, 132710400, 129600),
                                        (4096, 1716, 112459776, 110592)]:
            self.assertEqual(16*w*height, plane)
            self.assertLessEqual(plane, 128 << 20)
            self.assertEqual(((w+15)//16)*((height+15)//16)*4, masks)
        self.assertGreater(32*3840*2160, 128 << 20)
        # 4K split traffic adds one f32 RGBA write and read per boundary.
        for n, added in [(1, 0), (3, 530841600), (8, 1857945600),
                         (15, 3715891200), (16, 3981312000)]:
            self.assertEqual(32*3840*2160*(n-1), added)


class Haze(unittest.TestCase):
    def test_eight_metres_is_not_a_contrast_bound(self):
        p = triangle(8, 4)
        self.assertEqual(h.envelope([p]), h.Envelope(64, 16, 4, 0, 2))
        for profile, midpoint, centroid in [(PROFILES[0], .030088115428, .021932547123),
                                            (PROFILES[1], .124762706737, .091788051619)]:
            values = [h.transmittance(point, profile) for point in p]
            self.assertEqual(values[0], values[1])
            self.assertAlmostEqual(h.transmittance((0, 0, 4), profile) - values[0], midpoint)
            self.assertAlmostEqual(h.transmittance((0, 2/3, 4), profile) - sum(values)/3, centroid)
            for draw in ([p], h.envelope([p])):
                answer = choose(draw, profile)
                self.assertEqual(answer.reason, "contrast")
                self.assertGreater(answer.transmittance, midpoint)
        # The same 8 m geometry at a different distance needs a fresh choice.
        for z, expected in ((128, "vertex"), (4, "fragment"), (128, "vertex")):
            self.assertEqual(choose(h.envelope([triangle(8, z)]), PROFILES[1]).path, expected)
        # Near-radial chord around tau=2 approaches the homogeneous envelope's
        # constant. A 1% reduction would make the claimed bound unsafe here.
        delta = 1/512
        chord = ((.001, 0, 8-delta), (.001, 0, 8+delta), (.001, .1*delta, 8))
        proof = choose(h.envelope([chord]), PROFILES[1])
        midpoint = h.transmittance((.001, 0, 8), PROFILES[1])
        gap = sum(h.transmittance(v, PROFILES[1]) for v in chord[:2])/2-midpoint
        self.assertLessEqual(gap, proof.transmittance)
        self.assertGreater(gap, .998*proof.transmittance)

    def test_clamped_height_oracle_above_below_and_crossing(self):
        for base in (-2., 0., 2.):
            profile = [h.Layer(.13, .45, base), h.Layer(.027)]
            for y in (-6., -2., -1e-12, 0., 1e-12, 2., 6.):
                n = 8192
                # Midpoint integration in world height, independent of the
                # analytic split or series used to prove eligibility.
                mean = sum(exp(-.45*max(0, y*(i+.5)/n-base)) for i in range(n))/n
                expected = exp(-hypot(1, y, 4) * (.13*mean + .027))
                self.assertAlmostEqual(h.transmittance((1, y, 4), profile), expected, delta=1e-8)
        for p, base in [(triangle(1, 8), .125), (((0, -2, 8), (1, 0, 8), (0, 1, 8)), -1)]:
            for draw in ([p], h.envelope([p])):
                self.assertEqual(choose(draw, [h.Layer(.02, .3, base)]).reason, "layer boundary")

    def test_perspective_correct_dense_samples_against_all_bounds(self):
        rng = Random(621)
        for _ in range(128):
            z = rng.uniform(1, 80)
            p = tuple((rng.uniform(-2, 2), rng.uniform(-1, 1), z+rng.uniform(0, 3))
                      for _ in range(3))
            profile = [h.Layer(rng.uniform(0, .06), rng.uniform(0, .6), -1),
                       h.Layer(rng.uniform(0, .1), rng.uniform(0, .5), 2)]
            simple = choose([p], profile, tighter=False)
            tight = choose([p], profile)
            coarse = choose(h.envelope([p]), profile)
            self.assertLessEqual(tight.transmittance, simple.transmittance)
            bound = float(min(tight.transmittance, coarse.transmittance))
            values = [h.transmittance(point, profile) for point in p]
            for i in range(13):
                for j in range(13-i):
                    weights = [k/point[2] for k, point in zip((i, j, 12-i-j), p)]
                    weights = [x/sum(weights) for x in weights]
                    hit = tuple(at(axis, weights) for axis in zip(*p))
                    actual = h.transmittance(hit, profile)
                    self.assertLessEqual(abs(at(values, weights)-actual), bound+1e-14)
                    # Quantized vertex values and a rounded varying. A measured
                    # implementation must supply its own complete error budget.
                    approx = rounded(SINGLE, at([rounded(SINGLE, x) for x in values], weights))
                    self.assertLessEqual(abs(approx-actual), bound+GATE.numeric_error)

    def test_shared_scatter_receiver_range_and_display_error(self):
        draw = [triangle(1, 4)]
        profile = PROFILES[1]
        answer = choose(draw, profile)
        self.assertEqual(answer.path, "vertex")
        self.assertEqual(choose(draw, profile, GATE._replace(limit=answer.display)).path, "vertex")
        for changes in [dict(high=(4, 1, 1)), dict(display_gain=2), dict(numeric_error=.002),
                        dict(source=(1, 1, 8)), dict(low=(-1, 0, 0))]:
            self.assertEqual(choose(draw, profile, GATE._replace(**changes)).reason, "contrast")
        t = h.transmittance((0, 0, 4), profile)
        rgba = (.2, .4, .8, .625)
        once = h.composite(rgba, GATE.source, t)
        twice = h.composite(once, GATE.source, t)
        self.assertEqual(once[-1], rgba[-1])
        self.assertGreater(abs(once[0]-twice[0]), GATE.limit)
        for x, y in zip(twice, h.composite(rgba, GATE.source, t*t)):
            self.assertAlmostEqual(x, y)

    def test_one_veto_keeps_the_entire_draw_inline(self):
        safe, near = triangle(.5, 32), triangle(8, 4)
        profile = PROFILES[0]
        for draw in ([safe], h.envelope([safe])):
            self.assertEqual(choose(draw, profile).path, "vertex")
            self.assertEqual(h.choose(draw, profile, GATE).reason, "disabled")
            self.assertEqual(h.choose(draw, profile, GATE, enabled=True).reason, "unproved")
            self.assertEqual(choose(draw, profile, None).reason, "unproved")
            for hazard in ["local light", "unbounded wind", "skin pose", "water", "volume",
                           "clipped coverage", "unknown scatter", "stale eyes"]:
                result = h.choose(draw, profile, GATE, enabled=True, hazards=[hazard])
                self.assertEqual(result.reason, "unsupported")
        for draw in ([safe, near], h.envelope([safe, near])):
            self.assertEqual(choose(draw, profile).path, "fragment")
        # The safe pose and another view cannot authorize the deformed edges.
        for p in (triangle(nextafter(8, 9), 32), triangle(1, 0), (safe[0],)*3):
            self.assertIsNone(h.envelope([p]))
            self.assertEqual(choose([p], profile).path, "fragment")
        self.assertEqual(choose(None, profile).path, "fragment")
        self.assertEqual(choose([], profile).path, "fragment")
        self.assertEqual(choose([safe], profile*3).path, "fragment")
        self.assertEqual(choose(h.envelope([safe])._replace(radius2=0), profile).path, "fragment")
        for bad in [float("nan"), float("inf"), -1., True]:
            with self.assertRaises(ValueError):
                choose([safe], [h.Layer(bad)])
            with self.assertRaises(ValueError):
                choose([safe], profile, GATE._replace(display_gain=bad))

    def test_subpixel_cost_and_no_blanket_saving(self):
        # Synthetic ML 1280x590, 60 degrees vertical, one center sample.
        # Horizontal scan width falls by four pixels per row from the base.
        counts = [[0]*3 for _ in range(3)]
        full = 0
        for profile in PROFILES:
            for z in (4, 8, 16, 32, 64, 128):
                for d in (.25, .5, 1, 2, 4, 8):
                    draw = [triangle(d, z)]
                    height = d*295*sqrt(3)/(4*z)
                    samples = sum(2*int(2*(height-y-.5)+.5) for y in range(int(height+.5)))
                    full += samples
                    for tally, decision in zip(counts, (choose(h.envelope(draw), profile),
                                                        choose(draw, profile, tighter=False),
                                                        choose(draw, profile))):
                        if decision.path == "vertex":
                            tally[0] += 1
                            tally[1] += samples
                            tally[2] += int(samples <= 3)
        self.assertEqual(full, 695634)
        self.assertEqual(counts, [[62, 7264, 17], [72, 26976, 17], [80, 43402, 18]])
        self.assertEqual([full-samples+3*draws for draws, samples, _ in counts],
                         [688556, 668874, 652472])


if __name__ == "__main__":
    unittest.main()
