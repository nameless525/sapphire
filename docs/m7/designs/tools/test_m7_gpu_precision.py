"""CPU rounding controls for GVP1, VX-1 and GI1. No device arithmetic assumed."""
from fractions import Fraction
from math import acos, cos, degrees, floor, isqrt, sin, sqrt, trunc
from struct import Struct
import unittest


F32, U32, HALF = map(Struct, ("<f", "<I", "<e"))


def f(x):
    return F32.unpack(F32.pack(x))[0]


def dot(a, b):
    x, y, z = (f(i*j) for i, j in zip(a, b))
    return f(f(x+y)+z)


def cross(a, b):
    return tuple(f(f(a[j]*b[k])-f(a[k]*b[j])) for j, k in ((1, 2), (2, 0), (0, 1)))


def unit(v):
    length = f(sqrt(dot(v, v)))
    return tuple(f(x/length) for x in v)


def decode(pair, nudge=False):
    # M6 sapphire_assets/src/mesh/encoding.rs oct_decode. Perturb one
    # negative component by a single binary32 step after SNORM conversion.
    x, y = (max(-1., f(i/32767)) for i in pair)
    if nudge:
        if not (-1.0 < x < 0.0):
            raise ValueError("nudge requires x in (-1, 0)")
        x = F32.unpack(U32.pack(U32.unpack(F32.pack(x))[0]+1))[0]
    z = f(f(1-abs(x))-abs(y))
    t = max(-z, 0.)
    return unit((f(x+(-t if x >= 0 else t)), f(y+(-t if y >= 0 else t)), z))


def outline(normal, local, *, fallback=None):
    # frame.wgsl outline_frame_tangent and outline_from_tangent_space.
    t = cross(tuple(map(f, (.4, .55, .73))), normal)
    squared = dot(t, t)
    if fallback is None:
        fallback = squared <= f(1e-4)
    if fallback:
        t = cross(tuple(map(f, (.83, -.31, .46))), normal)
    t = unit(t)
    b = cross(normal, t)
    return squared, unit(tuple(dot(local, axis) for axis in zip(t, b, normal)))


def axis_from_codes(a, b):
    if not all(type(q) is int and abs(q) <= 32767 for q in (a, b)):
        raise ValueError("expected canonical SNORM16 words")
    x, y = (32767+b, 32767+a) if a < 0 and b < 0 else (a, b)
    if not (7200 <= x < 8400 and 10150 <= y < 11350):
        return False
    z = 32767-x-y
    terms = 55*z-73*y, 73*x-40*z, 40*y-55*x
    return sum(min(abs(t), 32768)**2 for t in terms) <= x*x+y*y+z*z


def axis_rows():
    # Independent identity |A × v|² = |A|²|v|² - (A·v)². In the positive
    # octant, at fixed x, solve a*y²+b*y+c <= 0 with integer endpoints.
    scale = 40**2+55**2+73**2-1
    a = 2*scale-18**2
    for x in range(32768):
        yz = 32767-x
        intercept = 40*x+73*yz
        b = 36*intercept-2*scale*yz
        c = scale*(x*x+yz*yz)-intercept**2
        disc = b*b-4*a*c
        if disc >= 0:
            h = isqrt(disc)
            lo, hi = -((b+h)//(2*a)), (h-b)//(2*a)
            if lo <= hi:
                yield x, lo, hi


def gi_range(light, remaining, ceiling):
    """One nonnegative channel, whole-footprint bounds in scene units.

    light includes transport/material weight. remaining includes other
    contributions and absolute numerical error outside gain evaluation.
    Inputs rounded outward to whole units for this coarse control only.
    """
    if (any(type(x) is not int or x < 0 for x in (light, remaining, ceiling))
            or ceiling not in (64512, 65024, 65504)):
        raise ValueError("unverified GI range")
    return 305*light+100*remaining <= 100*ceiling


class PrecisionTests(unittest.TestCase):
    def test_unsigned_grid_modes_on_every_lod(self):
        def mismatch(code, scale):
            return f(code/scale) != f(code*f(1/scale))
        # 256 × 128 wrapped grid, step 1, 2 and 8, each ordinal once per LOD.
        # Count vectors, not lanes or repeated indexed draws of a corner.
        self.assertFalse(any(mismatch(z, 65535) for z in range(80)))
        self.assertFalse(any(mismatch((y*65535+63)//127, 65535) for y in range(128)))
        self.assertTrue(mismatch(3, 255))  # Constant flags, exact vs reciprocal.
        x = [i for i in range(256) if mismatch(257*i, 65535)]
        self.assertEqual(x, [1, 2, 4, 8, 16, 32, 64, 128])
        width = sum(256//step for step in (1, 2, 8))
        count = sum(i % step == 0 for step in (1, 2, 8) for i in x)
        self.assertEqual((80*128*width, 80*128*count), (4_259_840, 204_800))
        for code in range(256):
            self.assertEqual(round(f(f(code*f(1/255))*255)), code)
        # No signed reciprocal rewrite is tested in the native probe.
        self.assertEqual([i for i in range(80) if mismatch(37*i, 32767)],
                         [17, 21, 25, 34, 42, 50, 68])

    def test_outline_axis_crosses_after_one_snorm_step_in_f32(self):
        for i in range(80):
            score, _ = outline(decode((37*i, -219)), decode((1, 2)))
            self.assertGreater(score, .3)
        # Outside the signed grid. These pairs round-trip through the M6
        # cooker for an outline placed along its chosen tangent.
        packed, local = (-22199, -24886), decode((32767, -1))
        a, b = decode(packed), decode(packed, nudge=True)
        self.assertLess(max(abs(x-y) for x, y in zip(a, b)), 2e-7)
        low, before = outline(a, local)
        high, after = outline(b, local)
        self.assertLess(low, f(1e-4))
        self.assertGreater(high, f(1e-4))
        self.assertGreater(degrees(acos(dot(before, after))), 153)
        _, fixed = outline(b, local, fallback=axis_from_codes(*packed))
        self.assertLess(max(abs(x-y) for x, y in zip(before, fixed)), 1e-6)

    def test_outline_integer_boundary(self):
        count = 0
        local = decode((1, 2))
        for x, lo, hi in axis_rows():
            count += 2*(hi-lo+1)
            for y in (lo-1, lo, hi, hi+1):
                for pair in ((x, y), (y-32767, x-32767)):
                    score, _ = outline(decode(pair), local)
                    self.assertEqual(axis_from_codes(*pair), lo <= y <= hi)
                    self.assertEqual(axis_from_codes(*pair), score <= f(1e-4))
        self.assertEqual(count, 141_962)
        for bad in (-32768, True, 1., 32768):
            with self.assertRaises(ValueError):
                axis_from_codes(bad, 1)

    def test_recover_canonical_snorm16_at_three_ulp_extremes(self):
        # Symmetric binary32 perturbations about either sign. Include zero
        # separately. The bounded error is a requirement on actual fetch too.
        for code in range(32768):
            bits = U32.unpack(F32.pack(code/32767))[0]
            for endpoint in (max(0, bits-3), bits+3):
                v = F32.unpack(U32.pack(endpoint))[0]
                self.assertEqual(round(f(v*32767)), code)

    def test_reverse_z_half_max_changes_both_decisions(self):
        # A single layer already defeats the proxy, no bilinear ambiguity.
        for candidate, wall, visible in ((.5-2**-14, .5, False),
                                         (.5+2**-13, .5+2**-14, True)):
            stored = HALF.unpack(HALF.pack(candidate))[0]
            self.assertEqual(stored, .5)
            self.assertEqual(candidate >= wall, visible)
            self.assertNotEqual(stored >= wall, visible)

    def test_additive_rounding_is_independent_of_transmission(self):
        # Start the soft color at one. All additions are purely additive,
        # T stays exactly one. Within [1,2) the ULP is a constant per lane.
        def accumulate(fraction_bits):
            scale = 1 << fraction_bits
            level = 1.
            for _ in range(32):
                level = round((level+3/256)*scale)/scale
                self.assertTrue(1 <= level < 2)
            return level
        self.assertEqual(tuple(map(accumulate, (6, 6, 5))), (1.5, 1.5, 1.))
        self.assertEqual(accumulate(10), 1.375)

    def test_unit_dipole_can_exceed_half_range_after_snorm8(self):
        axis = (sqrt(.5), sqrt(.5), 0.)
        packed = tuple(round(x*127) for x in axis)
        self.assertEqual(packed, (90, 90, 0))
        d = tuple(f(x/127) for x in packed)
        self.assertGreater(dot(d, d), 1)
        # RETIRED cubic ZH3 gain, kept as a control. GI1 v4 ships the quadratic
        # ZH2 below. Canonical RGB9E5 mantissa 341, shared exponent 30, visibility one.
        l0 = 341*2**(30-24)
        t = dot(d, axis)
        gain = 1+t+.5*t*(3*t*t-dot(d, d))
        self.assertLess(3*l0, 65504)
        self.assertGreater(gain*l0, 65504)
        with self.assertRaises(OverflowError):
            HALF.pack(gain*l0)
        self.assertFalse(gi_range(l0, 0, 65504))

    def test_shipping_zh2_limit_fits_both_hdr_formats(self):
        # GI1 v4, D39. L0_eff = min(L0 * v, 8192), inward-rounded |d| <= 1.
        def gain(d, n):
            t = dot(d, n)
            return 1 + 1.6*t + .4*(3*t*t - dot(d, d))
        limit = 8192
        # Exact maximum over |t| <= B|d| is at t = B|d| with |d| = 1.
        b = Fraction(10001, 10000)
        bound = 1 + Fraction(8, 5)*b + Fraction(2, 5)*(3*b*b-1)
        self.assertLess(bound + Fraction(1, 1000), Fraction(341, 100))
        self.assertEqual(round(limit*3.41), 27935)
        self.assertLess(27935, 64512)       # finite R11G11B10 blue
        worst = 0
        for i in range(1, 400):
            z = -1 + i/200
            r, phi = sqrt(max(0., 1-z*z)), i*2.399963229728653
            axis = (r*cos(phi), r*sin(phi), z)
            d = tuple(f(trunc(x*127)/127) for x in axis)
            self.assertLessEqual(sum(x*x for x in d), 1+1e-6)
            for n in (axis, unit(d)):
                worst = max(worst, gain(d, n))
        self.assertTrue(3.35 < worst < 3.41, worst)
        self.assertLessEqual(HALF.unpack(HALF.pack(limit*worst))[0], 27936)
        # The limit of the retired cubic gain does not protect this formula.
        axis = (1., 0., 0.)
        self.assertGreater(21_824*gain(axis, axis), 65504)
        with self.assertRaises(OverflowError):
            HALF.pack(21_824*gain(axis, axis))

    def test_guard_whole_filtered_footprint_and_accumulation(self):
        # Footprint control under the same retired cubic gain. For |t| <= B D and |d| <= D, t>=0 implies |d|² >= t²/B².
        # For t<0 the gain is <=1 since D²<2.
        d, b = Fraction(101, 100), Fraction(10001, 10000)
        bound = 1+b*d+b*(3*b*b-1)*d**3/2
        self.assertLess(bound+Fraction(1, 1000), Fraction(305, 100))
        # Two corners. The bright one is fully occluded. Filtering the
        # planes separately can still overflow with 20,000 units of fill.
        light, visibility = (65408, 0), (0, 1)
        self.assertEqual(sum(x*v for x, v in zip(light, visibility)), 0)
        self.assertGreater(20_000+3*(sum(light)/2)*(sum(visibility)/2), 65504)
        self.assertFalse(gi_range(max(light), 20_000, 65504))
        for maximum in (64512, 65024, 65504):
            self.assertTrue(gi_range(20_000, maximum-61_000, maximum))
            self.assertFalse(gi_range(20_000, maximum-60_999, maximum))
        self.assertFalse(gi_range(20_000, 4_000, 64512))
        self.assertTrue(gi_range(20_000, 4_000, 65504))
        for bad in (-1, True, float("nan")):
            with self.assertRaises(ValueError):
                gi_range(1, bad, 65504)

    def test_nudge_guard_under_opt_zh2_and_hero_rig_oct24(self):
        # RT-10: decode(..., nudge=True) must reject out-of-range x even under python3 -O.
        for bad_pair in ((0, 0), (1, 0), (-32767, 0), (32767, 0)):
            with self.assertRaises(ValueError):
                decode(bad_pair, nudge=True)

        # GI1 v3 and v4 share the quadratic ZH2 y = 1.0 + 1.6*t + 0.4*(3*t^2 - |d|^2)
        # Positive floor >= 0.0586, exact spherical average 1.0000. 19,200 is the RETIRED v3 limit.
        # It fits f16 (< 65,504) but not R11G11B10 (65,024 / 64,512). The shipping limit is 8,192.
        min_y = 10.0
        max_y = 0.0
        for id_ in range(21):
            d_mag = id_ / 20.0
            for ic in range(41):
                cos_th = -1.0 + 2.0 * ic / 40.0
                t = d_mag * cos_th
                y = 1.0 + 1.6 * t + 0.4 * (3.0 * t * t - d_mag * d_mag)
                min_y = min(min_y, y)
                max_y = max(max_y, y)
        self.assertGreaterEqual(min_y, 0.0585)
        self.assertLessEqual(max_y * 19_200, 65_280.0 + 1e-6)
        self.assertTrue(HALF.pack(max_y * 19_200))  # fits f16 without overflow
        # Inward Rgba8Snorm packing trunc(d * 127) guarantees |d| <= 1.0000 and prevents f16 +Inf:
        # standard round(d * 127) on a unit vector rounding to (-58, 67, 92)/127 produces |d| = 1.005811 ->
        # y_zh2 = 3.418622 -> 19,200 * y_zh2 = 65,637.5 > 65,504 (f16 OverflowError)!
        raw_v = (-57.6, 66.6, 91.5)
        raw_norm = sqrt(sum(c * c for c in raw_v))
        unit_v = tuple(c / raw_norm for c in raw_v)
        rounded_q = tuple(round(c * 127.0) for c in unit_v)
        self.assertEqual(rounded_q, (-58, 67, 92))
        rounded_d = tuple(q / 127.0 for q in rounded_q)
        rounded_d2 = sum(c * c for c in rounded_d)
        rounded_t = sum(a * b for a, b in zip(rounded_d, unit_v))
        rounded_y = 1.0 + 1.6 * rounded_t + 0.4 * (3.0 * rounded_t * rounded_t - rounded_d2)
        self.assertGreater(sqrt(rounded_d2), 1.005)
        self.assertGreater(19_200 * rounded_y, 65_504.0)
        with self.assertRaises(OverflowError):
            HALF.pack(19_200 * rounded_y)
        # Inward round-toward-zero trunc(d * 127) strictly preserves |d| <= 1.0000 and f16 safety
        # on the exact same unit vector and across a dense spherical sweep of unit dipoles.
        inward_q = tuple(trunc(c * 127.0) for c in unit_v)
        self.assertEqual(inward_q, (-57, 66, 91))
        inward_d = tuple(q / 127.0 for q in inward_q)
        inward_d2 = sum(c * c for c in inward_d)
        inward_t = sum(a * b for a, b in zip(inward_d, unit_v))
        inward_y = 1.0 + 1.6 * inward_t + 0.4 * (3.0 * inward_t * inward_t - inward_d2)
        self.assertLessEqual(sqrt(inward_d2), 1.0)
        self.assertLessEqual(19_200 * inward_y, 65_280.0)
        self.assertTrue(HALF.pack(19_200 * inward_y))
        for i in range(1, 200):
            z = -1.0 + 2.0 * (i / 200.0)
            r = sqrt(max(0.0, 1.0 - z * z))
            phi = i * 2.399963229728653
            u = (r * cos(phi), r * sin(phi), z)
            q = tuple(trunc(c * 127.0) / 127.0 for c in u)
            d2 = sum(c * c for c in q)
            self.assertLessEqual(d2, 1.0 + 1e-12)
            t_u = sum(a * b for a, b in zip(q, u))
            y_u = 1.0 + 1.6 * t_u + 0.4 * (3.0 * t_u * t_u - d2)
            self.assertLessEqual(19_200 * y_u, 65_280.0 + 1e-6)
            self.assertTrue(HALF.pack(19_200 * y_u))
        # Analytical spherical mean of (1 + 1.6*d*u + 0.4*(3*d^2*u^2 - d^2)) over u in [-1, 1] is 1.0
        n_q = 1000
        for d_mag in (0.0, 0.5, 1.0):
            avg = sum(1.0 + 1.6 * (d_mag * (-1 + 2 * (k + 0.5) / n_q))
                      + 0.4 * (3 * (d_mag * (-1 + 2 * (k + 0.5) / n_q)) ** 2 - d_mag * d_mag)
                      for k in range(n_q)) / n_q
            self.assertAlmostEqual(avg, 1.0, places=5)

        # HeroLightRig16 oct24 (2 x snorm12), the shipped encoder: nearest code when it is
        # well inside its cell, otherwise the best of the four neighbors. Max component
        # error <= 0.00068 << 0.004 and zero-vector guard.
        def decode24(dx, dy):
            dz = 1.0 - abs(dx) - abs(dy)
            t = max(-dz, 0.0)
            rx = dx + (-t if dx >= 0 else t)
            ry = dy + (-t if dy >= 0 else t)
            norm = sqrt(rx * rx + ry * ry + dz * dz)
            return (rx / norm, ry / norm, dz / norm)

        def oct24_roundtrip(v, best=True):
            l1 = abs(v[0]) + abs(v[1]) + abs(v[2])
            if l1 < 1e-12:
                return (0.0, 1.0, 0.0)
            ox, oy = v[0] / l1, v[1] / l1
            if v[2] < 0.0:
                ox, oy = (1.0 - abs(oy)) * (1.0 if ox >= 0 else -1.0), (1.0 - abs(ox)) * (1.0 if oy >= 0 else -1.0)
            fx, fy = ox * 2047.0, oy * 2047.0
            qx = max(-2047, min(2047, round(fx)))
            qy = max(-2047, min(2047, round(fy)))
            if not best or max(abs(fx - qx), abs(fy - qy)) <= 0.34:
                return decode24(qx / 2047.0, qy / 2047.0)
            bx, by = (max(-2047, min(2046, floor(x))) for x in (fx, fy))
            return min((decode24((bx + i) / 2047.0, (by + j) / 2047.0) for j in (0, 1) for i in (0, 1)),
                       key=lambda c: sum((a - b) ** 2 for a, b in zip(v, c)))

        self.assertEqual(oct24_roundtrip((0.0, 0.0, 0.0)), (0.0, 1.0, 0.0))

        def error(v, best=True):
            return max(abs(a - b) for a, b in zip(v, oct24_roundtrip(v, best)))
        max_err = plain = 0.0
        for i in range(1, 20_000):
            z = -1.0 + 2.0 * (i / 20_000.0)
            r = sqrt(max(0.0, 1.0 - z * z))
            phi = i * 2.399963229728653  # golden angle
            v = (r * cos(phi), r * sin(phi), z)
            max_err = max(max_err, error(v))
            plain = max(plain, error(v, False))
        self.assertLessEqual(max_err, 0.00068)
        # A bound of 0.0006 is too tight even for this encoder. Plain rounding misses both.
        worst = (-0.6053726888642932, 0.673592334175689, -0.4240250876032723)
        self.assertTrue(0.0006 < error(worst) <= 0.00068)
        self.assertGreater(plain, 0.00068)


if __name__ == "__main__":
    unittest.main()
