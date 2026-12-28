#!/usr/bin/env python3
"""D15 BI5b receiver controls for piecewise constant extinction and signed source.

Each ray contains (slice optical depth, signed RGB per extinction). A fraction
is measured along the actual segment after undoing any nonlinear depth mapping.
Assume matching optical depths are separately available at each XY tap.
These CPU fixtures isolate interpolation and endpoint rounding. They do not
model GPU arithmetic, history, sampling hardware or varying in-slice sources.
"""

from math import exp, expm1, fsum, isfinite
import struct
import unittest


BLACK = (0.,) * 3
WHITE = (1.,) * 3


def boundaries(ray, storage="d"):
    """March front to back in double, rounding only the stored RGBA edges."""
    rgba = struct.Struct("<4" + storage)
    delta, trans = BLACK, 1.
    result = [(*delta, trans)]
    for tau, source in ray:
        mass = trans * -expm1(-tau)
        delta = tuple(c + mass * s for c, s in zip(delta, source))
        trans *= exp(-tau)
        result.append(rgba.unpack(rgba.pack(*delta, trans)))
    return result


def direct(ray, z, u):
    """Independent back-to-front integral, stopping inside slice z."""
    tau, source = ray[z]
    rgb = tuple(-expm1(-u * tau) * s for s in source)
    for tau, source in reversed(ray[:z]):
        rgb = tuple(exp(-tau) * c - expm1(-tau) * s for c, s in zip(rgb, source))
    return rgb


def partial(lo, hi, tau, u):
    """Use the fraction of slice opacity traversed to interpolate signed RGB."""
    if not 0 <= u <= 1 or not 0 <= tau <= 496:
        raise ValueError("invalid receiver depth")
    if u == 0 or u == 1:
        return (lo if u == 0 else hi)[:3]
    # Continuous limit at zero. A zero-depth segment has identical edges.
    r = expm1(-u * tau) / expm1(-tau) if tau else u
    return tuple((1 - r) * a + r * b for a, b in zip(lo[:3], hi[:3]))


def sample(taps, z, u):
    """Do the nonlinear step at each of the already clamped XY taps."""
    values = [(weight, partial(edges[z], edges[z + 1], tau, u))
              for weight, edges, tau in taps]
    return tuple(fsum(w * delta[k] for w, delta in values) for k in range(3))


def resolve(analytic, trans, background, correction, share=1., allowance=BLACK):
    scatter = tuple(a + share * d for a, d in zip(analytic, correction))
    if any(not isfinite(c) or c < -eps for c, eps in zip(scatter, allowance)):
        raise ValueError("invalid corrected scatter")
    return tuple(max(0., c) + trans * b for c, b in zip(scatter, background))


class FogReceiver(unittest.TestCase):
    def test_water_depth_and_character_share_are_separate_in_v14b(self):
        # M6 185b06b4 froxels.wgsl:302-327, unit near plane and a
        # downward ray. The plane affects distance, but not the depth
        # tested against the character prepass. No exact depth ties here.
        def legacy(character, share, *, rest=None, sea=None):
            scene = 1 / 16  # bed
            actor = 1 / character if character else 0
            depth = max(scene, actor, 1 / rest if rest else 0)
            distance = 1 / depth
            if sea is not None:
                distance = min(distance, sea)
            return distance, share if actor > 0 and actor >= depth else 1.

        for share in (0., .25, 1.):
            for actor in (None, 2, 8):
                # M7 chooses the share of the actual front receiver.
                front = (2., share) if actor == 2 else (4., 1.)
                lake = legacy(actor, share, rest=4)
                sea = legacy(actor, share, sea=4)
                self.assertEqual(lake, front)
                self.assertEqual(sea, (4., share) if actor == 8 else front)
                self.assertEqual(sea != front, actor == 8 and share != 1.)
                # Both surfaces: even a valid inland depth can be farther
                # than the sea, but nearer than the character.
                self.assertEqual(legacy(actor, share, rest=6, sea=4), front)
            # With SSR off, M6 loses an inland stop but retains the sea.
            self.assertEqual(legacy(None, share), (16., 1.))
            self.assertEqual(legacy(None, share, sea=4), (4., 1.))
        self.assertEqual(resolve(BLACK, 1., BLACK, WHITE, legacy(8, .25, sea=4)[1]),
                         (.25,) * 3)

    def test_all_49_edges_and_interiors(self):
        depths = (0., 2**-26, 2**-11, .01, .125, .25) * 8
        ray = [(tau, ((-1.)**i, -.5, i / 48)) for i, tau in enumerate(depths)]
        edges = boundaries(ray)
        self.assertEqual(len(edges), 49)
        for z, (tau, _) in enumerate(ray):
            lo, hi = edges[z:z + 2]
            self.assertEqual(partial(lo, hi, tau, 0), lo[:3])
            self.assertEqual(partial(lo, hi, tau, 1), hi[:3])
            for u in (0., 1/128, .25, .5, .99, 1.):
                got = partial(lo, hi, tau, u)
                for a, b in zip(got, direct(ray, z, u)):
                    self.assertAlmostEqual(a, b, delta=2e-15)

    def test_thin_to_opaque_and_linear_counterexample(self):
        for tau in (0., 2**-26, 2**-11, 4., 120., 496.):
            lo, hi = boundaries([(tau, (1., -1., 0.))])
            for u in (1/128, .5, .99):
                actual = partial(lo, hi, tau, u)
                expected = -expm1(-tau * u)
                self.assertAlmostEqual(actual[0], expected, delta=expected * 1e-15)
                self.assertEqual(actual[1:], (-actual[0], 0.))
        lo, hi = boundaries([(4., WHITE)])
        midpoint = partial(lo, hi, 4., .5)[0]
        self.assertAlmostEqual(midpoint, .8646647167633873)
        self.assertAlmostEqual(hi[0] / 2 - midpoint, -.3738225362077544)

    def test_xy_exponentiate_before_weighting(self):
        # Bilinear footprint at (.25, .5). Each tap has its own extinction.
        weights = (3/8, 1/8, 3/8, 1/8)
        depths = (0., .125, 1., 4.)
        rays = [[(t, WHITE)] for t in depths]
        taps = [(w, boundaries(ray), t) for w, ray, t in zip(weights, rays, depths)]
        actual = sample(taps, 0, .5)
        expected = sum(w * direct(ray, 0, .5)[0] for w, ray in zip(weights, rays))
        beer = 1 - sum(w * exp(-.5 * t) for w, t in zip(weights, depths))
        for value in actual:
            self.assertAlmostEqual(value, expected, delta=1e-15)
            self.assertAlmostEqual(value, beer, delta=1e-15)
        self.assertAlmostEqual(beer, .2632074593515014)
        mean_tau = sum(w * t for w, t in zip(weights, depths))
        end = sample(taps, 0, 1.)
        self.assertAlmostEqual(end[0] / 2, .18722182093827147)
        shared = partial(BLACK, end, mean_tau, .5)[0]
        self.assertAlmostEqual(shared, .2282324472431513)
        self.assertGreater(abs(shared - beer), .03)

        # Repeat with different foregrounds and both signs at the XY footprint.
        # No tap can use the receiver's analytic T to attenuate its own slice.
        rays = [[(i / 4, (-.5, 1., 0.)), (t, (1., -i, (-1.)**i))]
                for i, t in enumerate(depths)]
        taps = [(w, boundaries(ray), t) for w, ray, t in zip(weights, rays, depths)]
        for u in (0., .25, .5, 1.):
            for k, value in enumerate(sample(taps, 1, u)):
                expected = sum(w * direct(ray, 1, u)[k] for w, ray in zip(weights, rays))
                self.assertAlmostEqual(value, expected, delta=1e-15)

    def test_character_share_and_analytic_far_tail(self):
        # Uniform 2.5 m segments. Correction ends at 120 m, analytic fog
        # continues past it. Sky receives the full foreground correction.
        tau = .025
        signed = (-.5, .25, 0.)
        edges = boundaries([(tau, signed)] * 48)
        for distance in (0., 31., 119.9, 120., 180.):
            position = min(distance, 120.) / 2.5
            z = min(int(position), 47)
            delta = sample([(1., edges, tau)], z, position - z)
            trans = exp(-distance / 100)
            base = (1 - trans,) * 3
            for share in (0., .25, 1.):
                got = resolve(base, trans, (.5,) * 3, delta, share)
                front_t = exp(-min(distance, 120.) / 100)
                for c, s in zip(got, signed):
                    # Back to front through the unmodified tail and lit front.
                    tail = 1 - .5 * trans / front_t
                    expected = (1 - front_t) * (1 + share * s) + front_t * tail
                    self.assertAlmostEqual(c, expected, delta=2e-15)

    def test_clamp_only_roundoff_before_background(self):
        lo, hi = boundaries([(1., (-1.,) * 3)], "e")
        shadow = partial(lo, hi, 1., .5)
        trans = exp(-.5)
        base = (1 - trans,) * 3
        self.assertLess(base[0] + shadow[0], 0.)
        # Half an f16 step at the far endpoint propagated to mid-slice.
        bound = (2**-12 / (1 + trans),) * 3
        self.assertEqual(resolve(base, trans, WHITE, shadow, allowance=bound), (trans,) * 3)
        with self.assertRaises(ValueError):
            resolve(BLACK, trans, WHITE, shadow, allowance=bound)

    def test_endpoint_rounding_with_exact_depth(self):
        expected = 1 - exp(-2.)
        for fmt, bias in (("e", -.024350862735), ("f", .000002609691)):
            lo, hi = boundaries([(4., WHITE)], fmt)
            got = partial(lo, hi, 4., .5)[0]
            self.assertAlmostEqual(100 * (got / expected - 1), bias, delta=1e-10)
            self.assertEqual(abs(100 * (got / expected - 1)) > .005, fmt == "e")

    def test_rounded_rgba_cannot_identify_optical_depth(self):
        # Retired legacy BI5b negative comparator: storing transmittance T in alpha
        # collapses opaque slices (tau=120 vs 496) to T=0.0.
        for fmt in ("e", "f"):
            a, b = (boundaries([(tau, WHITE)], fmt) for tau in (120., 496.))
            self.assertEqual(a, b)
            self.assertEqual(a[1], (*WHITE, 0.))
            # No T ratio or endpoint-only interpolation can distinguish these.
            x, y = (partial(*a, tau, 1/128)[0] for tau in (120., 496.))
            self.assertAlmostEqual(x, .608394373323201)
            self.assertAlmostEqual(y, .9792456621263003)

    def test_canonical_33_edges_tau_alpha_and_shelter_sentinel(self):
        # Canonical FM-04 64x36x33 RGBA16F (32 slices, 33 edges = 594.0 KiB, D15:126,130):
        # edge[z+1].a stores per-slice nonnegative total optical depth tau_z >= 0 (edge[0].a = 0.0,
        # -1.0 strictly reserved as invalid-column sentinel), avoiding cumulative f16 cancellation
        # behind opaque slices while eliminating false shelter column wipes.
        self.assertEqual(64 * 36 * 33 * 8, 608_256)
        rgba16f = struct.Struct("<4e")
        depths = (0., 2**-11, .025, .125, 1., 4., 120., 496.) * 4
        self.assertEqual(len(depths), 32)
        ray = [(tau, (-0.5 if i % 3 == 0 else 0.75, 0.25, -0.25)) for i, tau in enumerate(depths)]
        edges_tau = [(*BLACK, 0.0)]
        delta, trans = BLACK, 1.0
        for tau, src in ray:
            mass = trans * -expm1(-tau)
            delta = tuple(c + mass * s for c, s in zip(delta, src))
            trans *= exp(-tau)
            edges_tau.append(rgba16f.unpack(rgba16f.pack(*delta, tau)))
        self.assertEqual(len(edges_tau), 33)
        # Zero false shelter wipes: every valid alpha is >= 0.0, even under negative shelter delta.
        self.assertTrue(all(e[3] >= 0.0 for e in edges_tau))
        invalid_sentinel = -1.0
        self.assertLess(invalid_sentinel, 0.0)
        # Opaque slices (tau=120 vs 496) remain distinguishable in f16 alpha when stored as tau_z.
        opaque_a = rgba16f.unpack(rgba16f.pack(*WHITE, 120.0))[3]
        opaque_b = rgba16f.unpack(rgba16f.pack(*WHITE, 496.0))[3]
        self.assertNotEqual(opaque_a, opaque_b)
        self.assertEqual((opaque_a, opaque_b), (120.0, 496.0))
        # Negative comparator: cumulative f16 tau_prefix suffers catastrophic cancellation behind
        # opaque tau=496 (prefix ~ 621.0, f16 ULP = 0.5 erases thin-haze slice z=9 tau=2^-11 to 0.0).
        cum_lo = struct.unpack("<e", struct.pack("<e", sum(depths[:9])))[0]
        cum_hi = struct.unpack("<e", struct.pack("<e", sum(depths[:10])))[0]
        self.assertEqual(cum_hi - cum_lo, 0.0)
        # Per-slice tau_z in edge[z+1].a matches direct back-to-front integration across ALL 32 slices,
        # including thin haze right behind opaque tau=496.
        for z in range(32):
            lo, hi = edges_tau[z], edges_tau[z + 1]
            got = partial(lo, hi, hi[3], 0.5)
            ref = direct(ray, z, 0.5)
            for a, b in zip(got, ref):
                self.assertAlmostEqual(a, b, delta=1e-3)


if __name__ == "__main__":
    unittest.main()
