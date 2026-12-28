"""Independent offline controls for deck_recovery. Requires Python 3.9+ and rustc."""
import cmath
import math
from pathlib import Path
import platform
import random
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

ROOT = Path(__file__).resolve().parent / "deck_recovery"
B = 16384000
G = 9.81
FERRY = (1.09, 0.65, 12, 0.5, 2, 0, 2, 0, 0, 0, 0, 0)
Q = 16384
D = 11585


def build(folder):
    rustc = shutil.which("rustc") or str(Path.home() / ".cargo/bin/rustc")
    cmd = [rustc, "--edition=2021", "-O", "-C", "overflow-checks=yes",
           "-C", "llvm-args=-fp-contract=off", "-D", "warnings"]
    if platform.machine().lower() in ("x86_64", "amd64"):
        cmd.extend(("-C", "target-feature=-fma"))
    lib = folder / "libdeck_recovery.rlib"
    exe = folder / ("probe.exe" if sys.platform == "win32" else "probe")
    tests = folder / ("tests.exe" if sys.platform == "win32" else "tests")
    for flags in (["--crate-name", "deck_recovery", "--crate-type=lib", ROOT / "lib.rs", "-o", lib],
                  ["--extern", "deck_recovery=" + str(lib), ROOT / "main.rs", "-o", exe],
                  ["--test", ROOT / "lib.rs", "-o", tests]):
        subprocess.run(cmd + flags, check=True, timeout=120)
    return exe, tests


def field(values):
    return " ".join(map(str, values))


def probe(exe, inputs):
    rows = subprocess.run([exe], input="\n".join(inputs) + "\n", check=True,
                          capture_output=True, text=True, timeout=45).stdout.splitlines()
    if len(rows) != len(inputs):
        raise ValueError("native output count")
    return [row.split() for row in rows]


def fixture():
    # The authored bank includes two orthogonal axes per frame, eight
    # genuinely different tilts and a different brace with equal yaw score.
    axes = [((0, Q, 0), (0, 0, Q)), ((0, D, D), (0, -D, D)),
            ((0, 0, Q), (0, -Q, 0)), ((0, -D, D), (0, -D, -D)),
            ((0, -Q, 0), (0, 0, -Q)), ((0, 0, -Q), (0, Q, 0)),
            ((-Q, 0, 0), (0, 0, Q)), ((Q, 0, 0), (0, 0, Q))]
    for i, (up, fwd) in enumerate(axes):
        yield up, fwd
        for _ in range(i % 4):
            up, fwd = ((v[2], v[1], -v[0]) for v in (up, fwd))
        yield up, fwd


def arm_gap(x, z, height, radius, side):
    """Distance from finite parabolic elbow path via all stationary points."""
    def derivative(w):
        return w - z - w * (450 - w*w/640 - height)/320

    points = [-400., 400.]
    if height < 130:
        p = math.sqrt((130-height)*640/3)
        if p < 400:
            points[1:1] = [-p, p]
    for a, b in list(zip(points, points[1:])):
        if derivative(a)*derivative(b) < 0:
            for _ in range(55):
                m = (a+b)/2
                if derivative(a)*derivative(m) <= 0:
                    b = m
                else:
                    a = m
            points.append((a+b)/2)
    return min(math.hypot(x-side*250, w-z, 450-w*w/640-height)
               for w in points) - radius


def select(axes, mask, free, prior, obstacles):
    candidates = []
    for i, origin in enumerate(fixture()):
        if not (mask & (1 << i) and free & (1 << (i % 2))):
            continue
        # Complex phasors eliminate yaw. Python integers are unbounded.
        a, b, vert = 0, 0, 0
        for (x, y, z), (u, v, w) in zip(axes, origin):
            a += x*u + z*w
            b += x*w - z*u
            vert += y*v
        angle = complex(a, b)
        yaw = angle/abs(angle) if angle else 1j**prior
        gaps = []
        for x, z, h, r in obstacles:
            local = complex(x, z)*yaw
            gaps.append(arm_gap(local.real, local.imag, h, r, 1 if i % 2 else -1))
        gap = min(gaps, default=math.inf)
        if 0 < gap <= 5.1:
            # Deliberate ambiguity band, see separate near-tangency controls.
            return None
        if gap > 0:
            score = vert + math.isqrt(a*a+b*b)
            candidates.append((score, -i, a, b, yaw))
    if not candidates:
        return "unfit"
    score, neg, a, b, yaw = max(candidates)
    return -neg, score, a, b, yaw


def motion_values(args):
    h, spin, ticks, mu, px, pz, x, z, vx, vz, ax, az = args
    p = complex(px, pz)
    q = complex(x, z)
    v = complex(vx, vz) - 1j*spin*q
    return math.sqrt(G/h), spin, ticks/60., mu, p, q, v, complex(ax, az)


def bounded_foot(args):
    """Numerical boundedness integral, no closed form or ramp coefficient."""
    w, spin, start, _, p, q, v, accel = motion_values(args)
    base = gain = 0j
    # 5-point Gauss-Legendre per panel. Split at both changes of law.
    samples = ((0., 0.5688888888888889),
               (0.5384693101056831, 0.4786286704993665), (-0.5384693101056831, 0.4786286704993665),
               (0.9061798459386640, 0.2369268850561891), (-0.9061798459386640, 0.2369268850561891))
    edges = [0., start, start + 0.1] + [start + 0.1 + j/8 for j in range(1, 129)]
    for lo, hi in zip(edges, edges[1:]):
        for node, weight in samples:
            t = (hi+lo+(hi-lo)*node)/2
            scale = weight*(hi-lo)/2*w*math.exp(-w*t)
            r = cmath.exp(-1j*spin*t)
            load = min(1., max(0., (t-start)*10)) * .75
            base += scale * (r*p*(1-load) + accel/w**2)
            gain += scale * r*load
    return (q + v/w - base)/gain


def integrate(args, foot, ticks, steps=12):
    """Fourth-order integration in world axes against rotating point reactions."""
    w, spin, t0, _, p, q, v, a = motion_values(args)

    def accel(t, y):
        load = .75 * max(0., min(1., (t-t0)*10))
        point = a*t*t/2 + cmath.exp(-1j*spin*t)*(p + load*(foot-p))
        return w*w*(y-point)

    dt = 1/(steps*60)
    yield q, v, accel(0., q)
    for i in range(ticks*steps):
        t = i*dt
        u1, a1 = v, accel(t, q)
        u2, a2 = v + a1*dt/2, accel(t+dt/2, q+u1*dt/2)
        u3, a3 = v + a2*dt/2, accel(t+dt/2, q+u2*dt/2)
        u4, a4 = v + a3*dt, accel(t+dt, q+u3*dt)
        q += dt*(u1+2*u2+2*u3+u4)/6
        v += dt*(a1+2*a2+2*a3+a4)/6
        yield q, v, accel(t+dt, q)


class DeckRecovery(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        folder = TemporaryDirectory()
        cls.addClassCleanup(folder.cleanup)
        cls.exe, cls.rust_tests = build(Path(folder.name))

    def test_native(self):
        subprocess.run([self.rust_tests], check=True, timeout=45)

    def test_transport_by_differencing_world_positions(self):
        rng = random.Random(857)
        jets = []
        for i in range(384):
            def pair(m):
                return [rng.uniform(-m, m) for _ in range(2)]
            jets.append(pair(12)+pair(4)+[rng.uniform(-10, 10), rng.uniform(-5, 5),
                        rng.uniform(-12, 12), (0., .25, 1., 2., 4.)[i % 5], rng.uniform(-10, 10)]
                        + pair(5)+pair(4)+pair(7))
        rows = probe(self.exe, ["jet " + field(j) for j in jets])
        for j, out in zip(jets, rows):
            v, a, theta, spin, alpha, rate, dr = complex(*j[:2]), complex(*j[2:4]), *j[4:9]
            q, dq, ddq = (complex(*j[i:i+2]) for i in (9, 11, 13))

            def world(t):
                local_time = rate*t + dr*t*t/2
                local = q + local_time*dq + local_time**2*ddq/2
                return v*t + a*t*t/2 + local * cmath.exp(-1j*(theta+spin*t+alpha*t*t/2))

            dt = .0005
            x, y, z, u, w = [world(dt*i) for i in (-2, -1, 0, 1, 2)]
            vel = (x-8*y+8*u-w)/(12*dt)
            acc = (-x+16*y-30*z+16*u-w)/(12*dt**2)
            vx, vz, ax, az = map(float, out)
            self.assertLess(abs(complex(vx, vz) - vel), 3e-8)
            self.assertLess(abs(complex(ax, az) - acc), 1e-6)

    def test_quadrature_and_force_bounds(self):
        rng = random.Random(37821)
        cases = [FERRY]
        for i in range(192):
            x, z = rng.uniform(-3, 3), rng.uniform(-3, 3)
            vals = [rng.uniform(.7, 1.4), rng.uniform(-1.5, 1.5), rng.randint(7, 15),
                    rng.uniform(.1, 1.5), x, z, x+rng.uniform(-.25, .25), z+rng.uniform(-.25, .25),
                    rng.uniform(-.8, .8), rng.uniform(-.8, .8), rng.uniform(-2, 2), rng.uniform(-2, 2)]
            if i % 7 == 0:
                vals[1] = (0., 1e-10, -1e-10)[i % 3]
            cases.append(vals)
        outputs = probe(self.exe, ["force " + field(c) for c in cases])
        observed = set()
        for args, result in zip(cases, outputs):
            verdict, row = result[0], list(map(float, result[1:]))
            observed.add(verdict)
            foot, y1, y2, f0, f1, f2 = (complex(*row[j:j+2]) for j in range(0, 12, 2))
            w, spin, _, mu, p, _, _, a = motion_values(args)
            self.assertLess(abs(foot - bounded_foot(args)), 3e-10)
            curve = list(integrate(args, foot, args[2]+30))
            for index, center, force in ((args[2], y1, f1), (args[2]+6, y2, f2)):
                pos, _, acc = curve[index*12]
                self.assertLess(abs(center+a*(index/60)**2/2-pos), 2e-9)
                self.assertLess(abs(force-acc), 2e-8)
            self.assertLess(abs(f0-curve[0][2]), 2e-13)
            self.assertLessEqual(max(abs(acc) for _, _, acc in curve), row[-1]+1e-7)
            if verdict == "Fits":
                self.assertLess(row[-1], mu*G)
            if verdict == "Slip":
                # A slow turn may only slip well beyond this finite trace.
                # Solve steady centripetal balance for its rotating radius.
                radius = abs(.25*p+.75*foot)/(1+(spin/w)**2)
                asymptote = abs(a)+spin*spin*radius
                self.assertGreater(max(asymptote, max(abs(acc) for _, _, acc in curve)), mu*G)
        self.assertIn("Fits", observed)
        self.assertIn("Slip", observed)

    def test_contact_forces_and_counterforces(self):
        inputs = [FERRY, (1.15, -0.51, 15, .85, 1., 1., 1.03, .97, .14, -.02, .2, -.15)]
        for args in inputs:
            ticks = args[2]+21
            foot = bounded_foot(args)
            curve = list(integrate(args, foot, ticks, steps=24))
            data = probe(self.exe, ["sample " + field((*args, i*B//4, 60)) for i in range(4*ticks+1)])
            for i, result in enumerate(data):
                self.assertEqual(result[0], "ok")
                row = list(map(float, result[1:]))
                x, z, vx, vz, ax, az = row[:6]
                for got, want in zip((complex(x, z), complex(vx, vz), complex(ax, az)), curve[6*i]):
                    self.assertLess(abs(got-want), 2e-9)
                total = [0., 0., 0.]
                moment = [0., 0., 0.]
                for site, j in enumerate((6, 14)):
                    px, pz, fx, fy, fz, dx, dy, dz = row[j:j+8]
                    self.assertEqual((fx, fy, fz), (-dx, -dy, -dz))
                    self.assertLessEqual(math.hypot(fx, fz), args[3]*fy)
                    share = min(24, max(0, i-4*args[2]))/32
                    self.assertAlmostEqual(fy, (share if site else 1-share)*60*G, places=10)
                    origin = complex(*args[-2:])*(i/240)**2/2
                    point = (complex(px, pz)-origin)*cmath.exp(1j*args[1]*i/240)
                    self.assertLess(abs(point-(foot if site else complex(*args[4:6]))), 1e-10)
                    for k, f in enumerate([fx, fy, fz]):
                        total[k] += f
                    moment[0] += -args[0]*fz-(pz-z)*fy
                    moment[1] += (pz-z)*fx-(px-x)*fz
                    moment[2] += (px-x)*fy+args[0]*fx
                self.assertLess(math.dist(total, (60*ax, 60*G, 60*az)), 1e-10)
                self.assertLess(math.hypot(*moment), 1e-9)


    def test_late_alignment_defeats_endpoint_and_final_orbit(self):
        case = (1.09, 1.5, 12, .185, .85, 0, .89323, .06852, -.61449, -.02705, 0, 0)
        result = probe(self.exe, ["force " + field(case)])[0]
        self.assertEqual(result[0], "Slip")
        w, spin, _, mu, p, _, _, _ = motion_values(case)
        foot = bounded_foot(case)
        curve = list(integrate(case, foot, 33))
        for tick in (0, 12, 18):
            self.assertLess(abs(curve[tick*12][2]), mu*G)
        radius = abs(.25*p+.75*foot)/(1+(spin/w)**2)
        self.assertLess(spin*spin*radius, mu*G)
        self.assertGreater(abs(curve[-1][2]), mu*G+.03)

    def test_exact_yaw_and_continuous_blockers(self):
        rng = random.Random(229038)
        probes, expected = [], []
        for _ in range(2048):
            # A rotated basis from unit quaternions, independent of the
            # template generator. Compare unrounded orientations separately.
            x, y, z, w = [rng.gauss(0, 1) for _ in range(4)]
            n = x*x+y*y+z*z+w*w
            axes = [[2*(x*y-z*w), n-2*(x*x+z*z), 2*(y*z+x*w)],
                    [2*(x*z+y*w), 2*(y*z-x*w), n-2*(x*x+y*y)]]
            axes = [tuple(round(q*Q/n) for q in axis) for axis in axes]
            mask, free, prior = rng.randrange(65536), rng.randrange(1, 4), rng.randrange(4)
            blockers = [(rng.randint(-450, 450), rng.randint(-450, 450), rng.randint(180, 500),
                         rng.randint(80, 170)) for _ in range(rng.randrange(5))]
            wanted = select(axes, mask, free, prior, blockers)
            if wanted is None:
                continue
            probes.append("match " + field((*axes[0], *axes[1], mask, free, prior,
                                           len(blockers), *(v for b in blockers for v in b))))
            expected.append(wanted)
        self.assertGreater(len(expected), 1750)
        for want, got in zip(expected, probe(self.exe, probes)):
            if want == "unfit":
                self.assertEqual(got, ["unfit"])
                continue
            self.assertEqual(tuple(map(int, got[:4])), want[:4])
            self.assertLess(abs(complex(*map(float, got[4:]))-want[-1]), 1e-14)

    def test_zero_yaw_denominator_and_signed_quarter_turn(self):
        zero = "match 16384 0 0 0 0 16384 4096 1 3 0"
        positive = "match 0 16384 0 16384 0 0 3 3 3 0"
        negative = "match 0 16384 0 -16384 0 0 3 3 3 0"
        results = probe(self.exe, [zero, positive, negative])
        self.assertEqual(list(map(float, results[0])), [12, 0, 0, 0, 0, -1])
        self.assertEqual(list(map(float, results[1])), [0, 2*Q*Q, 0, Q*Q, 0, 1])
        self.assertEqual(list(map(float, results[2])), [0, 2*Q*Q, 0, -Q*Q, 0, -1])

    def test_elbow_late_collision_and_near_tangent(self):
        prefix = "match 0 16384 0 0 0 16384 3 3 0 1 "
        # Offset 100 mm along X. Closest point lies strictly inside a
        # subdivision leaf. Equality and uncertain leaves must both block.
        z = 219
        cases = [prefix + field((x, z, 450-z*z/640, 100)) for x in (-350., -350.0005, -350.01)]
        rows = probe(self.exe, cases)
        self.assertEqual([int(r[0]) for r in rows], [1, 1, 0])

    def test_malformed_and_closed_domains(self):
        invalid = ["match -32768 -32768 -32768 0 0 1 3 3 0 0",
                   "match 0 16384 0 0 0 16384 3 3 4 0",
                   "match 0 16384 0 0 0 16384 3 3 0 1 1 1 1 NaN",
                   "force 0.699 0.65 12 0.5 2 0 2 0 0 0 0 0",
                   "force 1.09 0.65 12 -0.1 2 0 2 0 0 0 0 0",
                   "jet 0 0 0 0 0 0 0 4.00001 0 0 0 0 0 0 0",
                   "sample " + field((*FERRY, 33*B+1, 60))]
        self.assertEqual(probe(self.exe, invalid), [["invalid"] for _ in invalid])


def cpu_samples(exe):
    from resource import getrusage, RUSAGE_CHILDREN
    from statistics import median

    def cpu():
        usage = getrusage(RUSAGE_CHILDREN)
        return usage.ru_utime + usage.ru_stime

    for case in ("open", "rail", "mixed", "one_hand", "blocked", "sparse"):
        reference = None
        samples = [[], [], []]
        for i in range(10):
            for j in range(3):
                arm = (i + (2-j if i % 2 else j)) % 3
                before = cpu()
                result = subprocess.run([exe, "--child", case, str(arm)], check=True,
                                        capture_output=True, text=True, timeout=120)
                duration = round((cpu()-before)*1e9)
                if reference is None:
                    reference = result.stdout
                if reference != result.stdout or not reference.endswith("queries 1048576\n"):
                    raise ValueError("child benchmark reports disagree")
                if i:
                    samples[arm].append(duration)
        print(reference, end="")
        for name, raw in zip(("direct", "paired", "lazy"), samples):
            print(case, name, "cpu_ns", raw)
            print(case, name, "ns/query", *(round(v/1048576, 2) for v in (min(raw), median(raw), max(raw))))


if __name__ == "__main__":
    if sys.argv[1:] == ["--cpu"]:
        with TemporaryDirectory() as folder:
            binary, _ = build(Path(folder))
            cpu_samples(binary)
    elif sys.argv[1:] == ["--benchmark"]:
        with TemporaryDirectory() as folder:
            binary, tests = build(Path(folder))
            for command in ([tests], [binary, "--sizes"], [binary, "--bench"]):
                subprocess.run(command, check=True, timeout=120)
    else:
        unittest.main()
