"""D4/D9 point, D1 swept clearance and D4/D7 temporal controls. Optional --bench."""
from fractions import Fraction as F
from math import isclose, prod, sqrt
from pathlib import Path
import platform
import random
import shutil
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

SRC = Path(__file__).resolve().parent / "contact_field"
RUSTC = shutil.which("rustc") or str(Path.home() / ".cargo/bin/rustc")
SUMMARY = "cases 4096 used 3999 clear 2705 splits 11653 zero 1752 eight 1324"
ZERO = (0, 0, 0)
SIGNS = [tuple(1 if i & (1 << j) else -1 for j in range(3)) for i in range(8)]


def build(dst):
    flags = [RUSTC, "--edition=2021", "-O", "-D", "warnings",
             "-C", "overflow-checks=yes", "-C", "embed-bitcode=no", "-C", "llvm-args=-fp-contract=off"]
    if platform.machine().lower() in ("x86_64", "amd64"):
        flags += ["-C", "target-feature=-fma"]
    subprocess.run([*flags, "--crate-type=lib", "--crate-name=contact_field",
                    "--out-dir", dst, "lib.rs"], cwd=SRC, check=True, timeout=90)
    exe = dst / "probe"
    subprocess.run([*flags, "--extern", f"contact_field={dst / 'libcontact_field.rlib'}",
                    "main.rs", "-o", exe], cwd=SRC, check=True, timeout=90)
    return exe


def run_probe(exe, mode, rows=()):
    return subprocess.check_output([exe, mode], input="".join(r + "\n" for r in rows),
                                   text=True, timeout=60).splitlines()


def benchmark():
    with TemporaryDirectory() as directory:
        rows = run_probe(build(Path(directory)), "--bench")
    if rows[0] != SUMMARY or len(rows) != 49:
        raise ValueError(rows)
    print(subprocess.check_output([RUSTC, "--version"], text=True).strip(), platform.machine())
    print(SUMMARY)
    for name in ("field", "sweep", "zero", "eight"):
        data = [(int(a)/int(n), int(b)/int(n)) for case, n, a, b in
                (row.split() for row in rows[1:]) if case == name]
        if len(data) != 12:
            raise ValueError(data)
        ratios = [a/b for a, b in data]
        a, b = map(median, zip(*data))
        print(f"{name} median ns/probe {a:.3f} -> {b:.3f}, paired median {median(ratios):.3f}x, "
              f"range {min(ratios):.3f} to {max(ratios):.3f}, wins {sum(x>1 for x in ratios)}/12")


def line(*args):
    return " ".join(map(str, args))


def point(c, p=(128,)*3, pitch=(96,)*3, scale=(4096,)*3, base=(),
          lo=ZERO, hi=(31,)*3, rev=(1, 1)):
    return line("F", *rev, *lo, *hi, *p, *pitch, *scale, 12 if base else 80, *base, *c)


def value(c, f):
    return sum(q*prod(t if sign > 0 else 256-t for sign, t in zip(s, f))
               for s, q in zip(SIGNS, c)) / F(256**3)


def point_reference(c, p, pitch, scale, base):
    # Finite differences across whole faces are exact for one trilinear cell.
    f = [v % 256 if v < 31*256 else 256 for v in p]
    k = F(12 if base else 80, 127)
    base_um, *dg = base or (0, 0, 0, 0)
    d = value(c, f)*k*1000 + base_um
    g = []
    for i in range(3):
        faces = [value(c, f[:i]+[t]+f[i+1:]) for t in (0, 256)]
        g.append((faces[1]-faces[0])*k*8/pitch[i] + F(dg[i], 65536))
    if max(map(abs, g)) < F(1, 65536):
        return "NoNormal"
    if abs(d) < 12000 and sum(x*x for x in g) < F(49, 400):
        return "Medial"
    v = [x*4096/y for x, y in zip(g, scale)]
    norm = sqrt(sum(x*x for x in v))
    return d, g, [float(d)/max(norm, 4096/max(map(abs, scale))), *(float(x)/norm for x in v)]


def sweep_row(a, b=(ZERO,)*3, radii=(80, 80), margin=0, rev=(1, 1), available=8):
    return line("S", *rev, available, *radii, margin, *sum(a, ()), *sum(b, ()))


def sweep_reference(a, b, radius, available):
    # Reconstruct the five Bernstein controls from five exact observations of
    # the quartic on each interval. No recursive coefficient updates.
    def distance(k):
        u = 1024-k
        def at(arc):
            return [u*u*x + 2*k*u*y + k*k*z for x, y, z in zip(*arc)]
        return sum((x-y)**2 for x, y in zip(at(a), at(b))) - (radius*1024**2)**2
    if distance(0) <= 0:
        return "Proof -1 0"
    tasks, splits = [(0, 256)], 0
    while tasks:
        l, h = tasks.pop()
        x, v, m, w, y = [distance(4*l+i*(h-l)) for i in range(5)]
        left, right, mid = 256*v-81*x-y, 256*w-81*y-x, 16*m-x-y
        # 48*(B1+B3), 96*(B1-B3), 72*B2 respectively.
        total = left+right-18*mid
        if x > 0 and y > 0 and 2*total >= abs(left-right) and 12*mid >= total:
            continue
        if splits == available:
            return f"Proof {l} {splits}"
        splits += 1
        tasks.extend([((l+h)//2, h), (l, (l+h)//2)])
    return f"Proof 256 {splits}"


def triangle_row(p, q, tolerance=16, error=0, rev=(1, 1)):
    return line("T", *rev, tolerance, error, *sum(p, ()), *sum(q, ()))


def radical_sign(a, b, d):
    """Sign of a + b sqrt(d), d>=0, including exact equality."""
    sign = lambda x: (x > 0) - (x < 0)
    if d == 0 or b == 0:
        return sign(a)
    if a*b >= 0:
        return sign(b)
    return sign(a)*sign(a*a-b*b*d)


def above_zero(y, strict):
    # Independent extremum test in the power basis. Evaluate all derivative
    # roots inside (0,1), carrying the square root symbolically.
    if min(y[:2]) < int(strict):
        return False
    a = y[0]
    d = (y[3]-3*y[2]+3*y[1]-a)//6
    c = (y[2]-2*y[1]+a)//2 - 3*d
    b = y[1]-a-c-d
    if d:
        disc = c*c-3*d*b
        if disc < 0:
            return True
        roots = [(-c, s, 3*d, disc) for s in (-1, 1)]
    elif c:
        roots = [(-b, 0, 2*c, 0)]
    else:
        return True
    for n, m, k, disc in roots:
        if k < 0:
            n, m, k = -n, -m, -k
        if radical_sign(n, m, disc) <= 0 or radical_sign(n-k, m, disc) >= 0:
            continue
        x, z = d, 0
        for power, term in enumerate([c, b, a], 1):
            x, z = x*n+z*m*disc+term*k**power, x*m+z*n
        if radical_sign(x, z, disc) < int(strict):
            return False
    return True


def support_reference(p, q, allowance):
    def evaluate(t):
        vertices = [[x+t*(y-x) for x, y in zip(u, v)] for u, v in zip(p, q)]
        area = [u[0]*v[2]-u[2]*v[0] for u, v in
                zip(vertices[1:]+vertices[:1], vertices[2:]+vertices[:2])]
        height = sum(v[1]*b for v, b in zip(vertices, area))
        return area + [allowance*sum(area)+s*height for s in (-1, 1)]
    for i, data in enumerate(zip(*(evaluate(t) for t in range(4)))):
        if not above_zero(data, i < 3):
            return "Outside" if i < 3 else "Gap"
    return "Pass"


class ContactFieldTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.exe = build(Path(temp.name))

    def probe(self, rows):
        outputs = run_probe(self.exe, "--probe", rows)
        self.assertEqual(len(outputs), len(rows))
        return outputs

    def test_deterministic_native_controls(self):
        for _ in range(2):
            self.assertEqual(run_probe(self.exe, "--check"), [SUMMARY])

    def test_tetrahedral_alias(self):
        # The unquantized example in metres and two legal direct R8 cells.
        cases = [(F(1, 1000), [F(4, 1000)+F(3*x+y*z, 10000) for x, y, z in SIGNS])]
        rows = []
        for slope, mixed in ((3, 1), (4, -1)):
            codes = [6+slope*x+mixed*y*z for x, y, z in SIGNS]
            cases.append((F(6, 1000), [F(80*q, 127000) for q in codes]))
            # At 5 mm all taps are strictly interior to the same 12 mm cell.
            vals = [value(codes, [128+F(128*5*s, 6) for s in signs]) for signs in SIGNS]
            cases.append((F(5, 1000), [F(80, 127000)*q for q in vals]))
            rows.append(point(codes))
        for (h, values), expect in zip(cases, (True, True, True, False, False)):
            def norm2(subset):
                return sum((sum(s[i]*v for s, v in subset)/(h*len(subset)))**2 for i in range(3))
            full = list(zip(SIGNS, values))
            tetra = [(s, v) for s, v in full if prod(s) == 1]
            self.assertLess(max(map(abs, values)), F(12, 1000))
            self.assertEqual(norm2(full) < F(49, 400), expect)
            self.assertEqual(norm2(tetra) < F(49, 400), not expect)
        self.assertEqual([r.split()[0] for r in self.probe(rows)], ["Medial", "Use"])

    def test_thresholds_and_anisotropy(self):
        # Exactly 7/20 in x. A one-code corner edit changes only the derivative.
        rows = [point([0, 1, 0, 2, 0, 61, 0, q], p=(0, 128, 1), pitch=(25, 96, 96))
                for q in (62, 63, 64)]
        rows += [point([0]*8, base=(d, 16384, 0, 0)) for d in (11999, 12000, -12000)]
        rows += [point([0]*8, base=(4000, 32768, 0, 0), scale=(-8192, 4096, 2048))]
        data = self.probe(rows)
        self.assertEqual([r.split()[0] for r in data], ["Medial", "Use", "Use", "Medial", "Use", "Use", "Use"])
        self.assertEqual(F(int(data[1].split()[3]), int(data[1].split()[6])), F(7, 20))
        self.assertEqual(list(map(float, data[-1].split()[7:])), [8000, -1, 0, 0])

    def test_slope_is_not_sweep_clearance(self):
        # q=4+3*sz-100*x*y at z=.5 gives 4-100*t^2 on the diagonal.
        codes = [4+3*z-100*(x == y == 1) for x, y, z in SIGNS]
        result = self.probe([point(codes, p=(0, 0, 128), pitch=(64,)*3)])[0]
        self.assertEqual(result.split()[0], "Use")
        self.assertEqual(value(codes, (F(256, 5), F(256, 5), 128)), 0)
        self.assertGreater(float(result.split()[7]), sqrt(2)*8000/5)

    def test_invalid_field(self):
        c = [0, 4]*4
        rows = [point(c, rev=(1, 2)), point(c, rev=(0, 0)), point(c, hi=(31, 31, 0)),
                point(c, lo=(1, 0, 0)), point(c, p=(0, 0, 7937)), point(c, hi=(32,)*3),
                point(c, pitch=ZERO), point(c, scale=(-32768, 0, 2048)),
                point(c[:-1]+[-128]), point(c, base=(0, 0, 65537, 0)), point([0]*8),
                point([0]*8, base=(18000, 0, 0, 0)),
                point([0]*7+[1], p=(0, 1, 1), base=(18000, 0, 0, 0))]
        self.assertEqual(self.probe(rows), ["Revision"]*2+["Footprint"]*4+["Transform"]*2+
                         ["Encoding", "Range"]+["NoNormal"]*3)

    def test_exact_interpolation(self):
        rng = random.Random(0xD409)
        cases = [([x*127 for x, y, z in SIGNS], (u,)*3, pitch, (4096,)*3, ())
                 for u in (0, 1, 255, 256, 7936) for pitch in ((1,)*3, (255,)*3, (1, 255, 255))]
        for i in range(768):
            c = [rng.randint(-127, 127) for _ in SIGNS]
            p = tuple(rng.randint(0, 7936) for _ in ZERO)
            pitch = tuple(rng.randint(1, 255) for _ in ZERO)
            scale = tuple(rng.choice((-1, 1))*rng.randint(1024, 16384) for _ in ZERO)
            base = () if i % 2 else (rng.randint(-12000, 12000), 32768, -32768, 0)
            cases.append((c, p, pitch, scale, base))
        for case, row in zip(cases, self.probe([point(*case) for case in cases])):
            result = point_reference(*case)
            if isinstance(result, str):
                self.assertEqual(row, result)
                continue
            d, g, metric = result
            tag, *parts = row.split()
            self.assertEqual(tag, "Use")
            n, m, x, y, z, den = map(int, parts[:6])
            self.assertEqual((F(n, m), [F(k, den) for k in (x, y, z)]), (d, g))
            self.assertEqual(len(parts), 10)
            for a, b in zip(metric, map(float, parts[6:])):
                self.assertTrue(isclose(a, b, rel_tol=2e-14, abs_tol=1e-14), (a, b))

    def test_curved_recovery_and_fourth_blocker(self):
        # ±250 mm arms. Clear at both ends, but the matching blocker is hit at t=.5.
        def arm(side):
            return tuple((4000*side, y, z) for y, z in ((3200, -6400), (11200, 0), (3200, 6400)))
        def block(side):
            return ((4000*side, 7200, 0),)*3
        rows = [sweep_row(arm(i), block(j), (800, 800)) for i in (-1, 1) for j in (-1, 1)]
        clear = [s.split()[1] == "256" for s in self.probe(rows)]
        self.assertEqual(clear, [False, True, True, False])
        # Stopping after the first three local proxies would over-advance.
        path = ((-1000, 0, 0), ZERO, (1000, 0, 0))
        rows = [sweep_row(path, ((x, 0, 0),)*3, (10, 10), available=2) for x in (200, 500, 300, -400)]
        proofs = self.probe(rows)
        self.assertEqual(sum(int(s.split()[2]) for s in proofs), 8)
        prefixes = [int(s.split()[1]) for s in proofs]
        self.assertLess(prefixes[3], min(prefixes[:3]))

    def test_graze_and_rebase(self):
        def grazing(y, offset=0):
            return sweep_row(tuple((offset+x, y, 0) for x in (-500, 0, 500)), ((offset, 0, 0),)*3)
        rows = [grazing(160, o) for o in (0, 799999500, -799999500)]
        rows += [grazing(161), grazing(159), sweep_row((ZERO,)*3),
                 sweep_row(((161, 0, 0), ZERO, ZERO)), sweep_row(((161, 0, 0),)*3, margin=1)]
        values = self.probe(rows)
        self.assertEqual(values[:3], ["Proof 127 8"]*3)
        self.assertEqual(values[3], "Proof 256 1")
        self.assertLess(int(values[4].split()[1]), 127)
        self.assertEqual(values[5:], ["Proof -1 0", "Proof 0 8", "Proof -1 0"])

    def test_nondyadic_touch_and_extreme_coordinates(self):
        # Isolated tangency at 1/3. Every one of the 257 dyadic endpoints clears.
        touch = ((-200, 160, 0), (100, 160, 0), (400, 160, 0))
        self.assertTrue(all((-200*256+600*k)**2 > 0 for k in range(257)))
        self.assertEqual(self.probe([sweep_row(touch)]), ["Proof 85 8"])
        # Largest relative coordinates at the world limit, with opposite signs.
        origin = ((799986000, -799986000, 799986000),)*3
        far = (800000000, -800000000, 800000000)
        near = (799972000, -799972000, 799972000)
        arc = (far, near, far)
        self.assertEqual(self.probe([sweep_row(arc, origin, (r, 0)) for r in (0, 4096)]),
                         [sweep_reference(arc, origin, r, 8) for r in (0, 4096)])

    def test_sweep_oracle(self):
        rng = random.Random(7818)
        rows, expected = [], []
        for i in range(1024):
            b = tuple(tuple(rng.randint(-50000, 50000) for _ in ZERO) for _ in ZERO)
            limit = (1000, 3000, 14000)[i % 3]
            a = tuple(tuple(x + rng.randint(-limit, limit) for x in v) for v in b)
            radius = rng.randint(0, min(limit, 4096))
            available = i % 9
            rows.append(sweep_row(a, b, (0, 0), radius, available=available))
            expected.append(sweep_reference(a, b, radius, available))
        self.assertEqual(self.probe(rows), expected)

    def test_invalid_sweep(self):
        z = (ZERO,)*3
        rows = [sweep_row(z, margin="-"), sweep_row(z, rev=(4, 5)), sweep_row(z, margin=4096),
                sweep_row(((14001, 0, 0),)*3), sweep_row(((-2**31, 0, 0),)*3), sweep_row(z, available=9)]
        self.assertEqual(self.probe(rows), ["Envelope", "Revision"]+["Range"]*4)

    def test_temporal_support(self):
        # Fixed XZ triangle. The trajectory interpolates two exact pins.
        def end(x, height):
            witness = height*x//160
            return ((-x, -witness, -20), (160-x, height-witness, -20), (-x, -witness, 140))
        a, b, c = end(16, 80), end(80, -80), end(116, -80)
        reverse = tuple((-x, y, -z) for x, y, z in a)
        rows = [triangle_row(a, a), triangle_row(c, c), triangle_row(a, c),
                triangle_row(a, b), triangle_row(a, b, error=1), triangle_row(a, reverse),
                triangle_row(a, a, rev=(4, 5)), triangle_row(a, a, error="-"),
                triangle_row(a, a, tolerance=17), triangle_row(((321, 0, 0),)*3, a)]
        self.assertEqual(self.probe(rows), ["Pass", "Pass", "Gap", "Pass", "Gap", "Outside",
                                           "Revision", "Envelope", "Envelope", "Range"])

    def test_narrow_interior_gap(self):
        # 17 uniform samples accept this skewed triangle. The exact cubic rejects it.
        p = ((-20, -10, -20), (140, 54, -20), (-20, -10, 140))
        q = ((-100, 42, -20), (57, -22, -23), (-102, 42, 140))

        def gap(t):
            area = (160-3*t)*160-6*t*t
            weight = ((20+80*t)*160+40*t)/area
            return ((64-128*t)*weight-(10-52*t))/8

        self.assertEqual(max(abs(gap(F(i, 16))) for i in range(17)), 2)
        self.assertEqual(gap(F(17, 32)), F(1665395833, 830449472))
        self.assertEqual(self.probe([triangle_row(p, q), triangle_row(q, p)]), ["Gap", "Gap"])

    def test_moving_triangle_exact_extrema(self):
        rng = random.Random(0xD407)
        rows, expected = [], []
        for i in range(3000):
            def triangle():
                h = (8, 16, 32, 256)[i % 4]
                return tuple((x+rng.randint(-70, 70), rng.randint(-h, h), z+rng.randint(-70, 70))
                             for x, z in ((-80, -80), (160, -80), (-80, 160)))
            p, q = triangle(), triangle()
            err = rng.randint(0, 16)
            rows.append(triangle_row(p, q, error=err))
            expected.append(support_reference(p, q, 16-err))
        self.assertEqual(set(expected), {"Pass", "Outside", "Gap"})
        self.assertEqual(self.probe(rows), expected)


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        benchmark()
    else:
        unittest.main()
