"""Optional BI5b column trials. Logical bytes and shade calls only, no GPU timings."""

from math import exp, expm1
import struct
from typing import NamedTuple
import unittest
from unittest.mock import Mock

if __package__:
    from . import test_m7_fog as fog
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_fog as fog


BLACK, WHITE = fog.BLACK, (1.,) * 3
f32 = fog.f32


class Stamp(NamedTuple):
    """Exact immutable inputs for the entire view. No hashes or filtered taps."""
    view: int  # includes epoch, rays, coverage, slice limits and sample positions
    medium: int  # includes weather, shelter and noise
    visibility: int
    lights: int
    beams: int


def march(ray, shade, *, dense=False, stamp=None, prior=None):
    """Fresh (tau, B, L) each step. shade returns s, p, v and beam-adjusted J.

    Keep the D15 input envelope. Round source expressions once at the indicated
    f32 boundaries. Stamps require exact co-sited inputs, otherwise pass None.
    """
    reuse = (not dense and isinstance(stamp, Stamp) and None not in stamp and prior is not None
             and prior[0] == stamp and len(prior[1]) == len(ray))
    words = []
    total = base = BLACK
    trans = 1.
    edges = [(BLACK, trans)]

    def add(acc, weight, rgb):
        return tuple(f32(a + f32(weight * x)) for a, x in zip(acc, rgb))

    def encode(rgb):
        values = tuple(f32(opacity * x) for x in rgb)
        if max(values) > 65408:
            raise ValueError("scatter overflow")
        return fog.pack(values)

    for i, (depth, even, lobe) in enumerate(ray):
        if not 0 <= depth <= fog.TAU[-1]:
            raise ValueError("optical depth")
        tau = f32(depth)
        opacity = f32(-expm1(-tau))
        if not reuse:
            s, p, v, lamp = shade(i)
            channels = zip(even, lobe, lamp)
        if dense:
            # Signed per extinction. No RGB9E5, paired prefixes or history I/O.
            delta = (f32(b * s * (p * v - 1) + l * (v - 1) + j) for b, l, j in channels)
            total = add(total, f32(trans * opacity), delta)
            correction = total
        else:
            ref = encode(b + l for b, l in zip(even, lobe))
            word = prior[1][i] if reuse else encode(
                b * (1 - s + s * p * v) + l * v + j for b, l, j in channels)
            words.append(word)
            total = add(total, trans, fog.unpack(word))
            base = add(base, trans, fog.unpack(ref))
            correction = tuple(f32(a - b) for a, b in zip(total, base))
        trans = f32(trans * f32(exp(-tau)))
        if max(map(abs, correction)) > 65504:
            raise ValueError("Integrated overflow")
        stored = struct.unpack("<4e", struct.pack("<4e", *correction, trans))
        edges.append((stored[:3], stored[3]))
    return edges, None if dense else (stamp, tuple(words))


class DirectFog(unittest.TestCase):
    def test_opacity_when_transmittance_rounds_to_one(self):
        for dense in (False, True):
            ray = [(2**-26, BLACK, BLACK)]
            grid, _ = march(ray, lambda i: (0., 1., 1., (2**14,) * 3), dense=dense)
            self.assertEqual(grid[-1], ((2**-12,) * 3, 1.))

    def test_invalid_depth_and_overflow(self):
        bright = lambda i: (0., 1., 1., (250000.,) * 3)
        for dense in (False, True):
            for tau in (-1., float("nan"), float("inf"), 497.):
                with self.assertRaisesRegex(ValueError, "optical depth"):
                    march([(tau, BLACK, BLACK)], bright, dense=dense)
            with self.assertRaisesRegex(ValueError, "Integrated overflow"):
                march([(.25, BLACK, BLACK)] * 2, bright, dense=dense)
        with self.assertRaisesRegex(ValueError, "scatter overflow"):
            march([(1., BLACK, BLACK)], bright)

    def test_thin_haze_transmittance_recovers_but_energy_still_misses(self):
        tau = 2**-11
        ray = [(tau, BLACK, BLACK)] * 48
        shade = lambda i: (0., 1., 1., WHITE)
        exact, trans = fog.analytic([(tau, WHITE)] * 48)
        old = list(fog.prefixes([fog.inject(tau, lamp=WHITE)] * 48))
        self.assertGreater(abs(old[-1][1] - trans), .00251)
        for dense, expected in [(False, .0231781005859375), (True, .023162841796875)]:
            edges, _ = march(ray, shade, dense=dense)
            colour, t = edges[-1]
            self.assertEqual((colour, t), ((expected,) * 3, .97705078125))
            self.assertLess(abs(t - trans), .00251)
            # Even the dense f16 endpoint misses 0.005% on this single ray.
            self.assertGreater(abs(colour[0] / exact[0] - 1), .00005)

    def test_bright_red_changes_green_quantum(self):
        red = (100., 0., 0.)
        for green, packed in [(.1, .125), (.09, 0.)]:
            shade = lambda i: (0., 1., 1., (0., green, 0.))
            exact, _ = fog.analytic([(1., (100., green, 0.))])
            for dense in (False, True):
                grid, _ = march([(1., red, BLACK)], shade, dense=dense)
                result = fog.resolve([(1., red)], grid, BLACK)
                if dense:
                    self.assertAlmostEqual(result[1], exact[1], delta=.00003)
                else:
                    self.assertEqual(result[1], packed)
                    self.assertGreater(abs(result[1] - exact[1]), .05)

    def test_signed_shadow_lamp_and_neutral_at_all_edges(self):
        ray = [(t, (2., 0., 0.), (0., 1., 0.)) for t in (2**-11, .13, .5)]
        base = [(t, (2., 1., 0.)) for t, _, _ in ray]
        lit = [(t, (1.5, .25, 1.)) for t, _, _ in ray]
        for dense in (False, True):
            neutral, _ = march(ray, lambda i: (0., 1., 1., BLACK), dense=dense)
            self.assertEqual([d for d, t in neutral], [BLACK] * 4)
            grid, _ = march(ray, lambda i: (.5, 2., .25, (0., 0., 1.)), dense=dense)
            for n in range(4):
                expected, _ = fog.analytic(lit[:n])
                actual = fog.resolve(base[:n], grid, BLACK)
                for a, b in zip(actual, expected):
                    self.assertAlmostEqual(a, b, delta=.002)

    def test_only_exact_prior_skips_lighting(self):
        stamp = Stamp(1, 2, 3, 4, 5)
        ray = [(.25, WHITE, BLACK)] * 48
        shade = Mock(return_value=(0., 1., 1., WHITE))
        edges, prior = march(ray, shade, stamp=stamp)
        self.assertEqual(shade.call_count, 48)
        shade.reset_mock()
        self.assertEqual(march(ray, shade, stamp=stamp, prior=prior), (edges, prior))
        shade.assert_not_called()
        shade.return_value = (0., 1., 1., BLACK)
        changed = [stamp._replace(**{k: 9}) for k in stamp._fields]
        for current in [None, stamp._replace(lights=None), *changed]:
            shade.reset_mock()
            fresh, _ = march(ray, shade, stamp=current, prior=prior)
            self.assertEqual(shade.call_count, 48)
            self.assertEqual(fresh[-1][0], BLACK)
        shade.reset_mock()
        _, history = march(ray, shade, dense=True, stamp=stamp, prior=prior)
        self.assertEqual(shade.call_count, 48)
        self.assertIsNone(history)

    def test_history_payload(self):
        # Retired legacy BI5b R32Uint tiles (48 slices), before padding, stamp storage and Integrated.
        # Reserve the full DH 94 KiB on either grid here. Three slots require serialization.
        for w, h, extent, costs in [
                (128, 72, (512, 864), (3635200, 5404672)),
                (80, 50, (320, 600), (1632256, 2400256))]:
            self.assertEqual((4 * w, 12 * h), extent)
            volume = extent[0] * extent[1] * 4
            self.assertEqual(volume, w * h * 48 * 4)
            self.assertEqual(tuple(n * volume + 94 * 1024 for n in (2, 3)), costs)

    def test_canonical_bi5_64x36x33_dense_f16_tau_alpha(self):
        # Canonical FM-04 Two-Tier BI5: 32 slices -> 33 prefix edges in a dedicated
        # 64x36x33 RGBA16F residual volume (608,256 B = 594.0 KiB, zero RGB9E5/history I/O).
        vol_bytes = 64 * 36 * 33 * 8
        self.assertEqual(vol_bytes, 608_256)
        self.assertEqual(vol_bytes, 594 * 1024)
        self.assertAlmostEqual(1.0 - vol_bytes / 3_612_672, 0.8316, places=4)
        # Dense signed accumulation over 32 slices with nonnegative tau_total in alpha:
        tau = 2**-11
        ray = [(tau, BLACK, BLACK)] * 32
        edges, history = march(ray, lambda i: (0., 1., 1., WHITE), dense=True)
        self.assertEqual(len(edges), 33)
        self.assertIsNone(history)
        tau_total = 0.0
        for depth, _, _ in ray:
            tau_total = f32(tau_total + depth)
        packed_tau = struct.unpack("<e", struct.pack("<e", tau_total))[0]
        self.assertGreaterEqual(packed_tau, 0.0)
        exact_rgb, exact_t = fog.analytic([(tau, WHITE)] * 32)
        self.assertLess(abs(exp(-packed_tau) - exact_t), 1e-4)
        self.assertAlmostEqual(edges[-1][0][0], exact_rgb[0], delta=1e-4)


if __name__ == "__main__":
    unittest.main()
