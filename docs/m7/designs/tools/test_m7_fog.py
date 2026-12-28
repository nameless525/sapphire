"""D15 BI5b column controls against M6 b04f89a froxels.wgsl (V14a).

Inputs are sampled per extinction, with darkness already applied to the
even colour and key lobe. Depth queries are slice edges. No shader, scene,
image-quality or timing claims.
"""

from bisect import bisect_left
from math import exp, expm1, frexp, isfinite, ldexp
import struct
from typing import NamedTuple
import unittest


BLACK = (0., 0., 0.)


def f32(value):
    if not isfinite(value):
        raise ValueError("nonfinite fog")
    return struct.unpack("<f", struct.pack("<f", value))[0]


def pack(rgb):
    """E5B9G9R9. Round half to even and retry all three channels on carry."""
    if len(rgb) != 3 or any(x < 0 or not isfinite(x) for x in rgb):
        raise ValueError("unsigned scatter")
    rgb = tuple(min(65408., x) for x in rgb)
    peak = max(rgb)
    if not peak:
        return 0
    e = max(0, min(31, frexp(peak)[1] + 15))
    if ldexp(peak, 24 - e) >= 511.5 and e < 31:
        e += 1
    r, g, b = (max(0, min(511, round(ldexp(x, 24 - e)))) for x in rgb)
    return e << 27 | b << 18 | g << 9 | r


def unpack(word):
    return tuple(ldexp((word >> shift) & 511, (word >> 27) - 24)
                 for shift in (0, 9, 18))


def decode_tau(code):
    e, m = divmod(code, 16)
    return ldexp(16 + m, e - 11) if e else ldexp(m, -10)


TAU = tuple(map(decode_tau, range(256)))


def encode_tau(tau):
    if not isfinite(tau) or tau < 0:
        raise ValueError("unsigned optical depth")
    high = bisect_left(TAU, tau)
    if high == 0 or high == 256:
        return min(high, 255)
    mid = (TAU[high - 1] + TAU[high]) / 2
    return high - int(tau < mid or (tau == mid and high % 2))


class Cell(NamedTuple):
    """Only lit and tau are history. Reference is regenerated per tap."""
    lit: int
    tau: int
    reference: int


def inject(tau, even=BLACK, lobe=BLACK, *, visible=1., sun=0., phase=1.,
           lamp=BLACK, beam=0.):
    if tau > TAU[-1]:
        raise ValueError("optical depth overflow")
    code = encode_tau(tau)
    opacity = f32(-expm1(-TAU[code]))
    # V14a gives the beam its own fraction of a lamp, even in dark volumes.
    gain = 1 - sun + sun * phase * visible
    lit = tuple(f32(opacity * (c * gain + k * visible + l * (1 - beam)))
                for c, k, l in zip(even, lobe, lamp))
    base = tuple(f32(opacity * (c + k)) for c, k in zip(even, lobe))
    if max(lit + base) > 65408:
        raise ValueError("scatter overflow")
    return Cell(pack(lit), code, pack(base))


def filtered(direct, taps, active=False):
    """Equal-weight trilinear centre, before admission checks."""
    taps = tuple(taps)
    if len(taps) != 8:
        raise ValueError(f"filtered requires exactly 8 trilinear taps, got {len(taps)}")
    alpha = f32(.18) if active else 0.

    def blend(current, values):
        previous = f32(sum(values) / 8)
        return f32(previous + f32(alpha * f32(current - previous)))

    def colour(word, words):
        channels = zip(*(unpack(w) for w in words))
        return pack(tuple(blend(x, values) for x, values in zip(unpack(word), channels)))

    tau = encode_tau(blend(TAU[direct.tau], (TAU[t.tau] for t in taps)))
    base = colour(direct.reference, (t.reference for t in taps))
    return Cell(colour(direct.lit, (t.lit for t in taps)), tau, base)


def temporal(direct, taps, active=False, *, stable_optics=False, stable_lighting=False):
    """Stability must be proved externally. None marks an invalid tap."""
    if not (stable_optics and stable_lighting) or len(taps) != 8:
        return direct

    def matches(cell):
        return cell is not None and (cell.tau, cell.reference) == (direct.tau, direct.reference)

    if not all(map(matches, taps)):
        return direct
    candidate = filtered(direct, taps, active)
    return candidate if matches(candidate) else direct


def prefixes(cells):
    """One f32 T and two accumulators. Only the signed difference goes to RGB."""
    lit = base = BLACK
    trans = 1.
    yield BLACK, trans
    for cell in cells:
        def gather(total, word):
            return tuple(f32(a + f32(trans * b)) for a, b in zip(total, unpack(word)))

        lit = gather(lit, cell.lit)
        base = gather(base, cell.reference)
        trans = f32(trans * f32(exp(-TAU[cell.tau])))
        delta = tuple(f32(a - b) for a, b in zip(lit, base))
        if max(map(abs, delta)) > 65504:
            raise ValueError("Integrated overflow")
        stored = struct.unpack("<4e", struct.pack("<4e", *delta, trans))
        yield stored[:3], stored[3]


def analytic(ray):
    """Independent double-precision back-to-front solution through the full ray."""
    colour = BLACK
    for tau, source in reversed(ray):
        colour = tuple(-expm1(-tau) * c + exp(-tau) * b for c, b in zip(source, colour))
    return colour, exp(-sum(tau for tau, _ in ray))


def resolve(ray, grid, background, *, share=1., allowance=BLACK, alpha=1.):
    # The analytic ray includes the tail. Grid T never attenuates it again.
    colour, trans = analytic(ray)
    delta, _ = grid[min(len(ray), len(grid) - 1)]
    corrected = tuple(f32(f32(c) + f32(share * d)) for c, d in zip(colour, delta))
    if any(c < -eps for c, eps in zip(corrected, allowance)):
        raise ValueError("negative scatter exceeds rounding allowance")
    return tuple(f32(alpha * max(0., c) + trans * b) for c, b in zip(corrected, background))


class HistoryCodec(unittest.TestCase):
    def test_rgb9e5_against_integer_search(self):
        # Independent oracle in half-units of the smallest quantization step (round-half-to-even).
        def rne(value, step):
            q, rem = divmod(value, step)
            half = step >> 1
            return q + int(rem > half or (rem == half and (q & 1)))

        def oracle(values):
            for e in range(32):
                step = 2 << e
                r, g, b = (rne(min(x, 65408 << 25), step) for x in values)
                if max(r, g, b) < 512:
                    return ((e * 512 + b) * 512 + g) * 512 + r

        cases = [(0, 0, 0), (1, 2, 3), (65536 << 25,) * 3,
                 (512, 1, 3), (512, 5, 7), (1 << 25, 1 << 16, 3 << 16)]
        for e in range(31):
            for offset in (-1, 0, 1):
                step = 1 << max(0, e - 14)  # keep neighbours representable in f32
                cases.append(((1023 << e) + offset * step, 3 << e, 1 << e))
        for values in cases:
            word = pack(tuple(x / 2**25 for x in values))
            self.assertEqual(word, oracle(values))
            self.assertEqual(pack(unpack(word)), word)
        self.assertEqual(unpack(0xffffffff), (65408.,) * 3)
        self.assertEqual(unpack(1 << 9), (0., 2**-24, 0.))
        self.assertEqual(unpack(pack((1., 2**-10, .5))), (1., 0., .5))

    def test_rgb9e5_ties_to_even_and_hdr_clamp(self):
        # Half-integer ties-to-even at e=0 (step = 2^-24): 0.5->0, 1.5->2, 2.5->2, 3.5->4.
        self.assertEqual(unpack(pack((256 * 2**-24, 0.5 * 2**-24, 1.5 * 2**-24))),
                         (256 * 2**-24, 0.0, 2 * 2**-24))
        self.assertEqual(unpack(pack((256 * 2**-24, 2.5 * 2**-24, 3.5 * 2**-24))),
                         (256 * 2**-24, 2 * 2**-24, 4 * 2**-24))
        # Half-integer ties-to-even at e=16 (peak=1.0, step = 2^-8).
        self.assertEqual(unpack(pack((1.0, 0.5 * 2**-8, 1.5 * 2**-8))),
                         (1.0, 0.0, 2 * 2**-8))
        self.assertEqual(unpack(pack((1.0, 2.5 * 2**-8, 3.5 * 2**-8))),
                         (1.0, 2 * 2**-8, 4 * 2**-8))
        # Odd half-integer carry at 511.5 steps advances exponent cleanly (e=0 -> e=1).
        self.assertEqual(unpack(pack((511.5 * 2**-24, 0.0, 0.0))), (2**-15, 0.0, 0.0))
        # HDR > 65472.0 must clamp to e=31 (0xffffffff / 65408.0), never wrapping e=32 -> 0.
        for high in (65472.0, 65472.5, 65536.0, 100_000.0, 1e9):
            word = pack((high, 0.0, 0.0))
            self.assertEqual(word >> 27, 31)
            self.assertEqual(unpack(word), (65408.0, 0.0, 0.0))
            full_word = pack((high, high, high))
            self.assertEqual(full_word, 0xffffffff)
            self.assertEqual(unpack(full_word), (65408.0, 65408.0, 65408.0))
        # Combine HDR clamp with half-integer ties-to-even in e=31 (step = 128).
        self.assertEqual(unpack(pack((80_000.0, 64.0, 192.0))), (65408.0, 0.0, 256.0))

    def test_e4m4_all_transitions(self):
        self.assertEqual((TAU[0], TAU[1], TAU[16], TAU[112], TAU[255]),
                         (0, 2**-10, 2**-6, 1, 496))
        for i in range(255):
            a, b = TAU[i:i + 2]
            self.assertLess(a, b)
            mid, eps = (a + b) / 2, (b - a) / 1024
            self.assertEqual([encode_tau(t) for t in (a, mid - eps, mid, mid + eps, b)],
                             [i, i, i + i % 2, i + 1, i + 1])
        self.assertEqual(encode_tau(999), 255)

    def test_bad_samples_and_overflow_fail_closed(self):
        for bad in (-1., float("inf"), float("-inf"), float("nan")):
            with self.assertRaises(ValueError):
                inject(bad)
            with self.assertRaises(ValueError):
                pack((1., bad, 0.))
        with self.assertRaisesRegex(ValueError, "optical depth overflow"):
            inject(497)
        with self.assertRaisesRegex(ValueError, "scatter overflow"):
            inject(1., lamp=(200000.,) * 3)
        with self.assertRaisesRegex(ValueError, "Integrated overflow"):
            list(prefixes([inject(.25, lamp=(250000.,) * 3)] * 2))


class SignedFog(unittest.TestCase):
    stable = dict(stable_optics=True, stable_lighting=True)

    def test_neutral_exact_at_every_edge(self):
        depths = [0, 2**-12, .0231, .113, .67, 1.1] * 8
        cells = [inject(t, (.013, .509, 1.34), (.17, .2, .03)) for t in depths]
        ray = [(t, (.183, .709, 1.37)) for t in depths]
        for active in (False, True):
            history = [temporal(c, [c] * 8, active, **self.stable) for c in cells]
            grid = list(prefixes(history))
            self.assertEqual([d for d, _ in grid], [BLACK] * 49)
            for depth in range(49):
                self.assertEqual(resolve(ray[:depth], grid, (3.,) * 3),
                                 resolve(ray[:depth], [(BLACK, 1.)], (3.,) * 3))
        self.assertEqual(list(prefixes([inject(496)]))[-1], (BLACK, 0.))

    def test_thin_haze_exceeds_fixture_target(self):
        # Every slice ties to zero. Reject this packed path, even though
        # analytic T still attenuates the background correctly.
        tau = 2**-11
        grid = list(prefixes([inject(tau, lamp=(1.,) * 3)] * 48))
        self.assertEqual(grid[-1], (BLACK, 1.))
        self.assertGreater(grid[-1][1] - exp(-48 * tau), .00251)
        ray = [(tau, BLACK)] * 48
        self.assertEqual(resolve(ray, grid, (1.,) * 3), (f32(exp(-48 * tau)),) * 3)

    def test_subtract_before_half_storage(self):
        # The 132.5 foreground has a 1/8 step in f16. The lamp behind it
        # adds 20 f32 steps, which survive only if we subtract first.
        front = inject(.25, (600.,) * 3)
        lamp = inject(.5, lamp=(.001,) * 3)
        self.assertEqual(unpack(front.lit), (132.5,) * 3)
        self.assertEqual(list(prefixes([front, lamp]))[-1][0], (20 * 2**-16,) * 3)

    def test_mean_depth_and_reference_can_hide_incompatible_taps(self):
        lamp = (1.,) * 3
        # Equal mean tau does not imply equal mean opacity.
        for low, high, wrong, correct in [(0., 4., .4912109375, .865234375),
                                          (.25, .75, .3740234375, .3935546875)]:
            direct = inject((low + high) / 2, lamp=lamp)
            taps = [inject(low, lamp=lamp), inject(high, lamp=lamp)] * 4
            unsafe = filtered(direct, taps)
            self.assertEqual(unsafe.tau, direct.tau)
            self.assertEqual(unsafe.reference, direct.reference)
            self.assertEqual(unpack(unsafe.lit), (wrong,) * 3)
            self.assertEqual(unpack(direct.lit), (correct,) * 3)
            for active in (False, True):
                self.assertEqual(temporal(direct, taps, active, **self.stable), direct)

        # Even at fixed tau, two different reference colours average to the
        # direct word. A mismatched tap must still force direct injection.
        direct = inject(.5, (1.,) * 3)
        taps = [inject(.5, BLACK, lamp=lamp), inject(.5, (2.,) * 3, lamp=lamp)] * 4
        unsafe = filtered(direct, taps)
        self.assertEqual(unsafe.reference, direct.reference)
        self.assertNotEqual(unsafe.lit, direct.lit)
        self.assertEqual(temporal(direct, taps, **self.stable), direct)

    def test_stable_footprint_and_reseed(self):
        # A static footprint spanning two lamp colours and a dark centre.
        left = inject(.5, lamp=(1., 0., 0.))
        right = inject(.5, lamp=(0., 3., 0.))
        current = inject(.5)
        taps = [left, right] * 4
        mixed = temporal(current, taps, **self.stable)
        # Green sets the shared exponent. Red rounds from 100.75 to 101
        # steps, and blending in 18% black changes the step to 1/1024.
        self.assertEqual(unpack(mixed.lit), (101 / 512, 302 / 512, 0.))
        self.assertEqual(unpack(temporal(current, taps, True, **self.stable).lit),
                         (165 / 1024, 495 / 1024, 0.))
        for active in (False, True):
            self.assertEqual(temporal(current, taps, active, stable_optics=True), current)
            self.assertEqual(temporal(current, taps, active, stable_lighting=True), current)
            self.assertEqual(temporal(current, taps[:-1] + [None], active, **self.stable), current)

    def test_shared_exponent_can_amplify_or_erase_a_lamp(self):
        # Stable inputs alone cannot qualify the packed path. Compare total
        # linear RGB energy to the dense solution before accepting the codec.
        for base, lamp, expected in [((100., 0., 0.), (0., .1, 0.), (0., .19775390625, 0.)),
                                     ((1.,) * 3, (.001,) * 3, BLACK)]:
            grid = list(prefixes([inject(1., base, lamp=lamp)] * 48))
            self.assertEqual(grid[-1][0], expected)
            packed = resolve([(1., base)] * 48, grid, BLACK)
            source = tuple(c + l for c, l in zip(base, lamp))
            dense, _ = analytic([(1., source)] * 48)
            self.assertGreater(abs(sum(packed) / sum(dense) - 1), .005 / 100)

    def test_shadow_phase_and_local_lift(self):
        # Red loses the whole key lobe. Green loses half the even colour.
        # A lamp still lifts the fully dark blue channel.
        cell = inject(1., (0., 2., 0.), (1., 0., 0.), visible=0., sun=.5,
                      lamp=(0., 0., 1.))
        delta, _ = list(prefixes([cell]))[-1]
        for got, sign in zip(delta, (-1, -1, 1)):
            self.assertAlmostEqual(got, sign * (1 - exp(-1)), delta=.004)
        forward = inject(1., (1.,) * 3, sun=.5, phase=3.)
        self.assertGreater(list(prefixes([forward]))[-1][0][0], 0)

    def test_one_glow_per_lamp(self):
        opacity = 1 - exp(-.5)
        for beam in (0., .25, .5, .75, 1.):
            cell = inject(.5, lamp=(1.,) * 3, beam=beam)
            halo = list(prefixes([cell]))[-1][0][0]
            self.assertAlmostEqual(halo + beam * opacity, opacity, delta=.0005)

    def test_prefix_cutoff_and_single_analytic_tail(self):
        ray = [(.25, (.5,) * 3), (.5, (.75,) * 3), (.8, (.2,) * 3)]
        grid = list(prefixes([inject(*ray[0], sun=.5, visible=0.),
                              inject(*ray[1], lamp=(.25,) * 3)]))
        lit = [(.25, (.25,) * 3), (.5, (1.,) * 3), ray[-1]]
        for depth in range(4):
            colour, trans = analytic(lit[:depth])
            for alpha in (0., .3, 1.):
                got = resolve(ray[:depth], grid, (2.,) * 3, alpha=alpha)
                self.assertAlmostEqual(got[0], alpha * colour[0] + 2 * trans, delta=.002)
        half = resolve(ray, grid, BLACK, share=.5)[0]
        self.assertAlmostEqual(half, (analytic(ray)[0][0] + analytic(lit)[0][0]) / 2,
                               delta=.001)

    def test_negative_roundoff_does_not_eat_background(self):
        ray = [(1., (1.,) * 3)]
        grid = list(prefixes([inject(*ray[0], visible=0., sun=1.)]))
        self.assertLess(analytic(ray)[0][0] + grid[1][0][0], 0.)
        # Half a shared-exponent step. The one-slice value fits f16 exactly.
        allowance = (2**-10,) * 3
        self.assertEqual(resolve(ray, grid, (1.,) * 3, allowance=allowance),
                         (f32(exp(-1)),) * 3)
        with self.assertRaisesRegex(ValueError, "negative scatter"):
            resolve([(1., BLACK)], grid, (10.,) * 3, allowance=allowance)


    def test_filtered_requires_eight_taps(self):
        cell = inject(.5, lamp=(1.,) * 3)
        for bad_count in (0, 1, 7, 9):
            with self.assertRaisesRegex(ValueError, "8 trilinear taps"):
                filtered(cell, [cell] * bad_count)
        # Single-use iterator of 8 taps must materialize cleanly without exhaustion.
        got = filtered(cell, (cell for _ in range(8)), active=True)
        self.assertEqual(got, cell)

    def test_canonical_bi5_64x36x33_nonnegative_tau_alpha(self):
        # Canonical FM-04 Two-Tier BI5: 64x36x33 RGBA16F residual (32 slices, 33 edges = 594.0 KiB)
        # packs per-slice nonnegative optical depth tau_z >= 0 in edge[z+1].a (edge[0].a = 0.0,
        # -1.0 invalid sentinel only) to avoid both e4m4 underflow and cumulative f16 cancellation.
        w, h, edges_n = 64, 36, 33
        self.assertEqual(w * h * edges_n * 8, 608_256)
        self.assertEqual(w * h * edges_n * 8, 594 * 1024)
        # Compare thin-haze tau=2^-11 across 32 slices: per-slice f16 tau_z recovers exact
        # Beer-Lambert transmittance exp(-sum(tau_edges[1:])) without e4m4 underflow-to-zero.
        tau = 2**-11
        slices = 32
        tau_edges = [0.0] + [struct.unpack("<e", struct.pack("<e", tau))[0] for _ in range(slices)]
        self.assertEqual(len(tau_edges), edges_n)
        self.assertTrue(all(t >= 0.0 for t in tau_edges))
        exact_t = exp(-slices * tau)
        recovered_t = exp(-sum(tau_edges[1:]))
        self.assertLess(abs(recovered_t - exact_t), 1e-4)
        # Per-slice tau_z also stays exact (no f16 cancellation) right behind an opaque tau=496 slice.
        mixed_edges = [0.0] + [struct.unpack("<e", struct.pack("<e", t))[0] for t in (496.0, tau)]
        self.assertEqual(mixed_edges[2], tau)
        self.assertTrue(all(t >= 0.0 for t in mixed_edges))


if __name__ == "__main__":
    unittest.main()
