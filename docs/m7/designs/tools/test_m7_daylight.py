"""Portable D39 clear-sky controls. No GPU, cached crates or third-party Python modules."""
from ast import literal_eval
from fractions import Fraction
import math
from pathlib import Path
import re
import struct
import sys
import unittest

if __package__:
    from .daylight import probe
    from .daylight.ambient import probe as ambient
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from daylight import probe
    from daylight.ambient import probe as ambient

SRC = Path(__file__).resolve().parent / "daylight"
WGSL = (SRC / "sky.wgsl").read_text(encoding="utf-8")


def numbers(name):
    text = WGSL.split(f"const {name} = ", 1)[1].split(";", 1)[0]
    literals = re.sub(r"array<vec2f,12>|vec[23]f", "", text)
    return tuple(float(x) for x in literals.replace("(", "").replace(")", "").split(","))


R, O, (M,), K = map(numbers, ("R", "O", "M", "K"))
NODES = numbers("GL")
GL = tuple(zip(NODES[::2], NODES[1::2]))


def reference(y, v, s, c, channel, refined=False):
    """One direct radiance. No column decomposition, shortcuts or table."""
    g = 0.8
    ray = 3 * (1 + c*c) / (16 * math.pi)
    mie = 3 * (1 - g*g) * (1 + c*c) / (8 * math.pi * (2 + g*g) * (1 + g*g - 2*g*c)**1.5)
    r = (5.802e-6, 13.558e-6, 33.1e-6)[channel]
    o = (0.650e-6, 1.881e-6, 0.085e-6)[channel]
    m = 3.996e-6

    def extinction(z):
        return (r * math.exp(-z / 8000) + 1.11*m * math.exp(-z / 1200)
                + o * max(0, 1 - abs(z - 25000) / 15000))

    n, k = (512, 128) if refined else (16, 8)
    dt, ds = 45000/n, 28000/k
    t, total = 1.0, 0.0
    for i in range(n):
        h = max(0, y + v*(i + 0.5)*dt)
        tau = ds * sum(extinction(max(0, h + s*(j + 0.5)*ds)) for j in range(k))
        dr, dm = r * math.exp(-h/8000), m * math.exp(-h/1200)
        weight = -math.expm1(-dt*extinction(h)) / extinction(h) if refined else dt
        total += 14 * t * weight * ((ray*dr + mie*dm)*math.exp(-tau) + 0.08*dr)
        t *= math.exp(-dt*extinction(h))
    return total


def average(x):
    return 1 - x*(0.5 - x/6) if x < 1/32 else (1 - math.exp(-x)) / x


def ozone(h, rise, continuous):
    def ramp(p):
        if continuous:
            u = max(0, min(1, (p+rise)/max(1e-8, rise)))
            return max(0, p) + 0.5*rise*u*u
        if rise < 1e-8:
            return 8*max(0, p)
        n = max(0, min(8, math.floor(p/rise + 8.5)))
        return n*(p + rise*(8 - 0.5*n))
    a, b, c = (ramp(h-k) for k in K)
    return max(0, min(1 if continuous else 8, (a - 2*b + c) / 15000))


def column(y, v, s, channel, continuous, guard=False):
    """Closed forms and transformed quadrature, in binary64 for the maths checks."""
    if not (0 <= y <= 8000 and (-6 if guard else -1) <= v <= 1 and 0 <= s <= 1):
        raise ValueError("outside the flight envelope")
    r, o = R[channel], O[channel]

    def sigma(dr, dm, d_o):
        return r*dr + 1.11*M*dm + o*d_o

    def trans(a, b, distance):
        low, rise = min(a, b), abs(a-b)
        dr, dm = (math.exp(-low/h)*average(rise/h) for h in (8000, 1200))
        return math.exp(-distance*sigma(dr, dm, ozone(low, rise, True)))

    def terms():
        if not continuous:
            ar, am = (sum(math.exp(-(j+0.5)*3500*s/h) for j in range(8)) for h in (8000, 1200))
            t = 1.0
            for i in range(16):
                h = max(0, y + (i+0.5)*2812.5*v)
                dr, dm = math.exp(-h/8000), math.exp(-h/1200)
                light = math.exp(-3500*sigma(ar*dr, am*dm, ozone(h, 3500*s, False)))
                yield t*2812.5, dr, dm, light
                t *= math.exp(-2812.5*sigma(dr, dm, max(0, 1-abs(h-25000)/15000)))
            return
        span = min(45000, y/-v) if v < 0 else 45000
        for u, weight in GL:
            t = span*(1-u*u if v < 0 else u*u)
            h = max(0, y+v*t)
            yield (2*u*span*weight*trans(y, h, t), math.exp(-h/8000), math.exp(-h/1200),
                   trans(h, h+28000*s, 28000))
        tail = 45000 - span
        if tail:
            yield trans(y, 0, span)*tail*average(tail*(r+1.11*M)), 1.0, 1.0, trans(0, 28000*s, 28000)

    a = b = c = 0.0
    for w, dr, dm, light in terms():
        a += w*dr*light
        b += w*dm*light
        c += w*dr
    return (14*a*r*3/(16*math.pi), 14*b*M*3*0.36/(8*math.pi*2.64*0.008), 14*c*r*0.08)


def half(x):
    return struct.unpack("<e", struct.pack("<e", x))[0]


def dual(rows, cosine):
    p, q, b = rows
    u = cosine**2
    t = 4*u/(3+u)
    return (1+u/3)*(p + t*(q-p)) + (1+u)*b/(1+40*(1-cosine))**1.5


def encode(a, b, c):
    return c+a, 0.75*(c+2*a), b


def floor_slope(y, i):
    if i < 75:
        return -y / (2812.5 * (0.5 + i/5))
    if i < 127:
        return (i-127)*y / (52 * 43593.75)
    return ((i-127)/128)**2


def floor_index(y, v):
    if v >= 0:
        return 127 + 128*math.sqrt(v)
    reach = -y / (v*2812.5)
    return max(0, 5*(reach-0.5)) if reach < 15.5 else 127 - 52*15.5/reach


def filtered(y, v, s, channel, continuous, cosine, adaptive=False):
    x = floor_index(y, v) if adaptive else (math.copysign(math.sqrt(abs(v)), v)+1)*127.5
    i = min(254, math.floor(x))

    def rows(index):
        t = 2*index/255 - 1
        slope = floor_slope(y, index) if adaptive else t*abs(t)
        k = column(y, slope, s, channel, continuous, guard=adaptive)
        return tuple(half(p) for p in encode(*k))

    return dual([a+(x-i)*(b-a) for a, b in zip(rows(i), rows(i+1))], cosine)


class DaylightTests(unittest.TestCase):
    def test_wgsl_table_bindings_and_sampled_quadrature_nodes(self):
        host = (SRC / "main.rs").read_text(encoding="utf-8")
        arms = re.findall(r'arm\("(\w+)", "(\w+)", (true|false), (true|false)\)', host)
        self.assertEqual(tuple(name for name, *_ in arms), probe.ARMS)
        self.assertEqual(set(re.findall(r"@fragment fn (\w+)", WGSL)), {item for row in arms for item in row[:2]})
        self.assertEqual(re.findall(r"@binding\((\d+)\)", WGSL), ["0", "1", "2"])
        self.assertNotIn("@compute", WGSL)
        self.assertEqual(len(GL), 12)
        self.assertTrue(all(0 < x < 1 and 0 < w < 1 for x, w in GL))
        for i in range(24):
            self.assertAlmostEqual(sum(w*x**i for x, w in GL), 1/(i+1), delta=2e-10)

    def test_ozone_midpoint_suffix_and_exact_average(self):
        def raw(z):
            return max(0, 1-abs(z-25000)/15000)

        # Zero rise, ramp crossings in both directions, exact midpoint hits and both far tails.
        for step in (0, 1e-10, 1e-8, 0.0234, 1200, 1875, 3500):
            heights = [0, 50, 8000, 18000, 36000, 53000] + list(K)
            heights += [k - (j+0.5)*step for k in K for j in range(8)]
            for h in heights:
                discrete = sum(raw(h + (j+0.5)*step) for j in range(8))
                self.assertAlmostEqual(ozone(h, step, False), discrete, delta=1e-11)
                span = 8*step
                cuts = [0] + [k-h for k in K if 0 < k-h < span] + [span]
                area = sum((b-a)*(raw(h+a)+raw(h+b))/2 for a, b in zip(cuts, cuts[1:]))
                continuous = area/span if span else raw(h)
                self.assertAlmostEqual(ozone(h, span, True), continuous, delta=1e-11)
        # Below the horizon, even the exponential shortcut misses the ground clamp.
        self.assertGreater(sum(math.exp((j+0.5)*3500/1200) for j in range(8)), 8)
        for y, v, s in ((0, 0, -0.1), (-1, 1, 1), (8001, 0, 0), (0, math.nan, 1), (0, 0, math.inf)):
            with self.assertRaises(ValueError):
                column(y, v, s, 0, False)

    def test_small_optical_depth_and_constant_ground_tail(self):
        for x in (0, 1e-12, 1e-5, 0.0312499, 0.03125, 0.5, 1, 40):
            expected = -math.expm1(-x)/x if x else 1
            allowance = x**3/24 if x < 1/32 else 0
            self.assertAlmostEqual(average(x), expected, delta=allowance+1e-14)
        for channel in range(3):
            ground = column(0, -1, 0, channel, True)
            horizontal = column(0, 0, 0, channel, True)
            for a, b in zip(ground, horizontal):
                self.assertAlmostEqual(a, b, delta=2e-9)
            exact = reference(0, 0, 0, 1, channel)
            corrected = dual(encode(*ground), 1)
            self.assertGreater(exact-corrected, 0.01)  # Changing attenuation changes the art.

    def test_direct_discrete_rays_and_half_table(self):
        peak = 0
        for y, s in ((0, 0), (50, 1e-7), (2500, 0.35), (4500, 1.0), (8000, 0.01)):
            for v in (-1, -0.24, -y/45000, -0.003, 0, 0.001, 0.2, s, 1):
                for az in (0, 0.01, 1.8, math.pi):
                    c = max(-1, min(1, v*s + math.sqrt((1-v*v)*(1-s*s))*math.cos(az)))
                    for channel in range(3):
                        truth = reference(y, v, s, c, channel)
                        k = column(y, v, s, channel, False)
                        self.assertAlmostEqual(dual(encode(*k), c), truth, delta=1e-12)
                        observed = filtered(y, v, s, channel, False, c)
                        peak = max(peak, abs(observed/truth-1))
        self.assertLess(peak, 0.006)

    def test_corrected_against_nested_source_at_domain_edges(self):
        for y, v, s, c, channel in ((0, 1, 1, 1, 2), (0, -1, 0, 0, 1),
                                   (50, -0.003, 0, 0.9999, 0), (8000, -0.5, 1, -0.5, 2),
                                   (2500, -1/18, 0.003, 0.995, 1), (4500, 0.002, 0.01, 0.999, 2)):
            truth = reference(y, v, s, c, channel, refined=True)
            observed = dual(encode(*column(y, v, s, channel, True)), c)
            self.assertAlmostEqual(observed, truth, delta=8e-5)
            self.assertLess(abs(filtered(y, v, s, channel, True, c)/truth-1), 0.005)

    def test_floor_knots_crossings_and_guard_interpolation(self):
        for y in (50, 1406.25, 1800, 4400, 7800, 8000):
            for i in range(256):
                self.assertAlmostEqual(floor_index(y, floor_slope(y, i)), i, delta=1e-12)
            slopes = [-y/((j+0.5)*2812.5) for j in range(16)]
            for j, v in enumerate(slopes):
                self.assertAlmostEqual(floor_index(y, v), 5*j, delta=1e-12)
            for v in [-1, -0.073, -0.002, 0, 0.5, 1] + slopes:
                if v < -1:
                    continue
                c = math.sqrt(1-v*v)
                truth = reference(y, v, 0, c, 0)
                self.assertLess(abs(filtered(y, v, 0, 0, False, c, True)/truth-1), 0.0015)
            # Last midpoint just touches the floor. The ordinary 256 knots miss the kink.
            if y == 7800:
                v = slopes[-1]
                c = math.sqrt(1-v*v)
                self.assertGreater(abs(filtered(y, v, 0, 0, False, c)/reference(y, v, 0, c, 0)-1), 0.007)

    def test_pole_regression_cannot_be_hidden_by_average_error(self):
        s = math.sin(1.4)
        pole = reference(0, 1, s, s, 0)
        e = 0.99**2 * math.pi*0.48
        c = math.cos(1.4-e)
        old_ring = reference(0, math.sin(e), s, c, 0)
        self.assertGreater(abs(old_ring/pole-1), 0.25)
        self.assertLess(abs(filtered(0, 1, s, 0, False, s)/pole-1), 0.001)

    def test_held_and_dynamic_timing_pairing(self):
        rows = [",".join(probe.HEADER)]
        for w, h, dynamic in probe.CASES:
            for r in range(60):
                order = list(probe.ARMS)
                offset = (r//2) % len(order)
                order = order[offset:] + order[:offset]
                for slot, arm in enumerate(order[::-1] if r % 2 else order):
                    batch = 24 if w == 2560 else 48
                    rows.append(f"{w},{h},{str(dynamic).lower()},{r},{slot},{arm},{batch},1000,2000,3000,{r:016x}")
        data = probe.timings(rows)
        self.assertEqual(len(data), 5)
        for group in data.values():
            self.assertEqual(len(group["dual"]), 40)
        self.assertEqual(data[2560, 1440, False]["remap"][0][-1], 0.25)
        damaged = rows.copy()
        damaged[20] = damaged[20][:-16]+damaged[1][-16:]
        for bad in (rows[:-1], rows+[rows[-1]], [rows[0], rows[2], rows[1]], damaged):
            with self.assertRaises(ValueError):
                probe.timings(bad)


class IrradianceTests(unittest.TestCase):
    def test_projection_quadrature_and_fourier_coefficients(self):
        source = (SRC / "ambient" / "nodes.rs").read_text(encoding="utf-8")
        for n in (12, 24):
            body = source.split(f"const GL{n}:", 1)[1].split(" = &", 1)[1].split(";", 1)[0]
            nodes = literal_eval(body)
            self.assertEqual(len(nodes), n)
            for power in range(2*n):
                self.assertAlmostEqual(sum(w*x**power for x, w in nodes), 1/(power+1), delta=5e-15)
        series = literal_eval(source.split("const FOURIER:", 1)[1].split(" = ", 1)[1].split(";", 1)[0])
        self.assertEqual([len(row) for row in series], [5]*16)
        # Expand each factor of (1-r z)^(-3/2) (1-r/z)^(-3/2) directly.
        # Remove the common pole by multiplying by (1-r²)² before truncating.
        binomial = [Fraction(1)]
        for k in range(1, 21):
            binomial.append(binomial[-1]*Fraction(2*k+1, 2*k))
        for order in range(5):
            raw = [binomial[j]*binomial[j+order] for j in range(17)]
            terms = [a-2*b+c for a, b, c in zip(raw, [0]+raw, [0, 0]+raw)]
            self.assertEqual([row[order] for row in series], list(map(float, terms[:16])))
            bound = abs(terms[16]/terms[0]) * Fraction(16, 25)**16 / Fraction(9, 25) / Fraction(3, 5)
            self.assertLess(bound, Fraction(137, 100_000_000))

    def test_endpoint_correction_preserves_all_low_moments(self):
        # Azimuth and parity leave five integrals. Evaluate all with exact rationals.
        f = {2: -35, 4: 315, 6: -693, 8: 429}
        g = {33: 1295, 35: -3034, 37: 1763}
        self.assertEqual((sum(f.values()), sum(g.values())), (16, 24))
        for m in (0, 2, 4):
            self.assertEqual(sum(Fraction(c, i+m+1) for i, c in f.items()), 0)
        for m in (1, 3):
            self.assertEqual(sum(Fraction(c, i+m+1)-Fraction(c, i+m+3) for i, c in g.items()), 0)
        # The factored WGSL form should agree even along the nearly vertical directions.
        for i in range(257):
            y = i/128-1
            t = y*y
            u = t-1
            self.assertAlmostEqual(t*(1+u*(13.5+u*(37.125+u*26.8125))),
                                   sum(c*y**p for p, c in f.items())/16, delta=5e-14)
            self.assertAlmostEqual(y*t**16*(1+u*(20.5+u*20.5*21.5/6)),
                                   sum(c*y**p for p, c in g.items())/24, delta=5e-14)

    def test_irradiance_layout_and_paired_controls(self):
        wgsl = (SRC / "ambient" / "diffuse.wgsl").read_text(encoding="utf-8")
        self.assertEqual(tuple(re.findall(r"@fragment fn (\w+)", wgsl)), ambient.ARMS)
        self.assertRegex(wgsl, r"var<uniform>\s+sh:\s*array<vec4f,\s*7>")
        rows = [",".join(ambient.HEADER)]
        for w, h, n in ambient.CASES:
            for r in range(60):
                for slot in range(6):
                    i = (r//2 + (5-slot if r % 2 else slot)) % 6
                    rows.append(f"{w},{h},{r},{slot},{ambient.ARMS[i]},{n},1100,2200,3300,{r:016x}")
        data = ambient.timings(rows)
        self.assertEqual(len(data[2560, 1440]["endpoint"]), 48)
        for invalid in ("-1", "bad", "0", ""):
            bad = rows.copy()
            bad[1] = bad[1].replace("1100", invalid)
            with self.assertRaises(ValueError):
                ambient.timings(bad)

    def test_rebased_irradiance_for_each_input_coefficient(self):
        # Compare both bases over rationals. F and G may be arbitrary here.
        for x, y in ((0, -1), (0, 1), (1, 0), (Fraction(1, 3), Fraction(-4, 5))):
            t = Fraction(y*y)
            for f, g in ((0, 0), (1, -1), (Fraction(3, 5), Fraction(7, 8))):
                old = (1-f, x*(1+g), y+f, x*x, t-f, x*(y-g),
                       (3-30*t+35*t*t)/8-f, x*(y*(7*t-3)-4*g), (2*x*x+t-1)*(7*t-1))
                new = (1-f, x*(1+g), 1+y, x*x, t-1, x*(1+y), t*(t-1), x*y*(t-1), x*x*(t-1))
                for i in range(9):
                    a, b, c, d, e, h, j, k, m = (Fraction(q == i) for q in range(9))
                    packed = (a-c+e+j, b-h-4*k, c, d+12*m, e+5*j/8-m,
                              h+4*k, 35*j/8+7*m, 7*k, 14*m)
                    self.assertEqual(sum(p*v for p, v in zip(packed, new)), old[i])
                    if f == g == 0:
                        plain = (1, x, y, x*x, t, x*y, t*t, x*y*t, x*x*t)
                        coeff = (a+3*j/8+m, b, c, d-2*m, e-15*j/4-8*m, h-3*k,
                                 35*j/8+7*m, 7*k, 14*m)
                        self.assertEqual(sum(p*v for p, v in zip(coeff, plain)), old[i])


if __name__ == "__main__":
    unittest.main()
