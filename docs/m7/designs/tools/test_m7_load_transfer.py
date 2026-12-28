"""M7 AK6/AK9 inn handover. Build the isolated Rust control and audit its trace.

Run from the kit root with python3 -ISB designs/tools/test_m7_load_transfer.py.
Use --trace for JSON or --benchmark for paired local elapsed-time samples.
The tests certify the synthetic point-contact model only, never a shipping rig.
"""
import json
from math import fsum, isqrt, sqrt
from pathlib import Path
import platform
import random
import shutil
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from .fp_gate import fused
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from fp_gate import fused

SRC = Path(__file__).resolve().parent / "load_transfer"
WORLD, EPS, SCALE = 255, 100, 10**9
VERIFIED = "feasible"
DEN = 729**2
ZERO = (0, 0, 0)


def execute(*cmd, **kwargs):
    p = subprocess.run(cmd, capture_output=True, timeout=180, **kwargs)
    if p.returncode:
        raise AssertionError((p.stderr + p.stdout[:4096]).decode("utf-8", "replace"))
    return p.stdout


def compiler():
    return shutil.which("rustc") or Path.home() / ".cargo" / "bin" / "rustc"


def build(out, tests=False):
    rustc = compiler()
    flags = [rustc, "--edition=2021", "-O", "-C", "overflow-checks=yes",
             "-C", "llvm-args=-fp-contract=off", "-D", "warnings"]
    if platform.machine().lower() in ("x86_64", "amd64"):
        flags.extend(["-C", "target-feature=-fma"])
    execute(*flags, "--crate-type=rlib", "--crate-name=load_transfer", "-C", "embed-bitcode=no",
            "--emit=link,obj,asm", "--out-dir", out, SRC / "lib.rs")
    exe = out / "inn"
    execute(*flags, "--extern", f"load_transfer={out / 'libload_transfer.rlib'}",
            SRC / "main.rs", "-o", exe)
    if tests:
        execute(*flags, "--test", SRC / "lib.rs", "-o", out / "checks")
    return exe


def add(a, b):
    return tuple(x+y for x, y in zip(a, b))


def sub(a, b):
    return tuple(x-y for x, y in zip(a, b))


def mul(a, s):
    return tuple(x*s for x in a)


def dot(a, b):
    return sum(x*y for x, y in zip(a, b))


def cross(a, b):
    x, y, z = a
    p, q, r = b
    return (y*r-z*q, z*p-x*r, x*q-y*p)


def norm(a):
    return sqrt(dot(a, a))


def rounded(a, k):
    return tuple(round(x*k) for x in a)


def reduced(bodies, sites, field):
    """Accumulate in world coordinates about the origin. Translate once per body."""
    totals = [[ZERO, ZERO] for _ in bodies]
    for (_, body, other, point, *_), force in zip(sites, field):
        for b, sign in [(body, 1), (other, -1)]:
            if b != WORLD:
                totals[b][0] = add(totals[b][0], mul(force, sign))
                totals[b][1] = add(totals[b][1], mul(cross(point, force), sign))
    return [(c, f, sub(m, cross(c, f))) for (c, _, _), (f, m) in zip(bodies, totals)]


def feasible(bodies, sites, field):
    if len(field) != len(sites):
        return False
    for (_, _, _, _, n, mu, cap), force in zip(sites, field):
        d = dot(n, force)
        tangential = cross(n, force)
        if not (0 <= d and d*d <= cap**2*dot(n, n)
                and dot(tangential, tangential)*10**6 <= (mu*d)**2):
            return False
    for (_, f, m), (_, g, k) in zip(bodies, reduced(bodies, sites, field)):
        if max(map(abs, sub(f, g))) > EPS or max(map(abs, sub(m, k))) > SCALE*EPS:
            return False
    return True


def separation_bound(bodies, sites, axis):
    """Independent lower bound on the separation gap with 15 guard digits."""
    power = 0
    for (_, f, m), twist in zip(bodies, axis):
        v, w = twist[:3], twist[3:]
        power += SCALE*dot(f, v) + dot(m, w) - SCALE*EPS*sum(map(abs, twist))
    for _, body, other, p, n, mu, cap in sites:
        def velocity(i):
            if i == WORLD:
                return ZERO
            y = axis[i]
            return add(mul(y[:3], SCALE), cross(y[3:], sub(p, bodies[i][0])))
        q = sub(velocity(body), velocity(other))
        t = cross(n, q)
        guard = 10**15
        radial = isqrt(dot(t, t)*guard**2)
        radial += radial**2 < dot(t, t)*guard**2
        length = isqrt(dot(n, n)*guard**2)
        num = cap*max(0, 1000*dot(n, q)*guard + mu*radial)
        power -= -(-num // (1000*length))
    return power


def row(bodies, sites, field, axis, limit=512):
    x = [len(bodies), len(sites), limit]
    for c, f, m in bodies:
        x.extend((*c, *f, *m))
    for key, body, other, p, n, mu, cap in sites:
        x.extend((key, body, other, *p, *n, mu, cap))
    for entries in (field, axis):
        for values in entries:
            x.extend(values)
    return " ".join(map(str, x))


def generated():
    rng = random.Random(47049)
    return [random_scene(rng, count, impossible)
            for count in range(1, 4) for impossible in (False, True) for _ in range(64)]


def random_scene(rng, count, impossible=False):
    """Oblique, uneven supports and optional internal force pairs. Start from forces."""
    bodies = [((i*250_000_000, 220_000_000, 0), ZERO, ZERO) for i in range(count)]
    sites, field = [], []
    for i, (c, _, _) in enumerate(bodies):
        for j in range(4 + int(i > 0)):
            local = (rng.randrange(-20, 21)*10**7, rng.randrange(-28, -15)*10**7,
                     rng.randrange(-20, 21)*10**7)
            n = rng.choice([(0, 10000, 0), (6000, 8000, 0), (0, 8000, -6000), (-2800, 9600, 0)])
            normal = mul(n, rng.randint(500, 4800))
            tang = cross(n, tuple(rng.randint(-40, 40) for _ in range(3)))
            field.append(add(normal, tang))
            sites.append((len(sites)+1, i, WORLD if j < 4 else i-1,
                          add(c, local), n, rng.randint(300, 750), 100_000_000))
    bodies = reduced(bodies, sites, field)
    axis = [[rng.randint(-4096, 4096) for _ in range(6)] for _ in bodies]
    if impossible:
        c, f, m = bodies[0]
        bodies[0] = (c, add(f, (0, 2_000_000_000, 0)), m)
        axis = [[0, 1, 0, 0, 0, 0] for _ in bodies]
    return bodies, sites, field, axis


def anatomy(actor):
    """Reconstruct the segment masses independently from named joint positions."""
    p = actor["joints"]

    def mid(a, b):
        return mul(add(p[a], p[b]), 0.5)

    points = [(11, p["pelvis"]), (6, mid("pelvis", "chest")), (9, p["chest"]),
              (4, p["head"]), (1, mid("chest", "head"))]
    for side in ("_l", "_r"):
        shoulder, elbow, wrist, hand = (name+side for name in ("shoulder", "elbow", "wrist", "hand"))
        hip, knee, ankle, sole = (name+side for name in ("hip", "knee", "ankle", "sole"))
        points.extend([(1.15, p[shoulder]), (1.7, mid(shoulder, elbow)), (1.2, mid(elbow, wrist)),
                       (0.45, p[hand]), (6, mid(hip, knee)), (3, mid(knee, ankle)), (1, p[sole])])
    return points


def dynamics(previous, current, following):
    """Sum point accelerations. Model the box inertia by eight quadrature points."""
    com = tuple(fsum(m*p[k] for m, p in current)/fsum(m for m, p in current) for k in range(3))
    force = torque = ZERO
    for (_, a), (mass, b), (_, c) in zip(previous, current, following):
        acc = mul(sub(add(a, c), mul(b, 2)), 3600)
        load = mul(add(acc, (0, 9.81, 0)), mass)
        force = add(force, load)
        torque = add(torque, cross(sub(b, com), load))
    return com, force, torque


def masses(frame):
    cup = frame["cup"]
    c, s = cup["yaw_cs"]
    quadrature = [(0.25, add(cup["p"], mul((c*x+s*z, y, -s*x+c*z), 1/sqrt(3))))
                  for x in (-0.045, 0.045) for y in (-0.09, 0.09) for z in (-0.035, 0.035)]
    return [anatomy(actor) for actor in frame["actors"]] + [quadrature]


def sweep_clear(strip, depth=6):
    """Sufficient hull test for affine movement of a segment in cup coordinates.

    Its bilinear patch lies in the hull of the four endpoints. Split in time
    and along the segment on a miss. The 1 nm allowance covers SI conversion.
    """
    for k, h in enumerate((.052, .097, .042)):
        lo, hi = min(p[k] for p in strip), max(p[k] for p in strip)
        if lo >= h-1e-9 or hi <= -h+1e-9:
            return True
    if not depth:
        return False
    a, b, c, d = strip
    ac, bd = mul(add(a, c), .5), mul(add(b, d), .5)
    for v, w, x, y in ((a, b, ac, bd), (ac, bd, c, d)):
        vw, xy = mul(add(v, w), .5), mul(add(x, y), .5)
        if not (sweep_clear((v, vw, x, xy), depth-1) and sweep_clear((vw, w, xy, y), depth-1)):
            return False
    return True


def as_problem(frame):
    bodies = [(d["c_nm"], d["force_un"], d["torque_fnm"]) for d in frame["demand"]]
    sites, forces = [], []
    for site in frame["contacts"]:
        sites.append((site["id"], site["body"], WORLD if site["other"] == -1 else site["other"],
                      rounded(site["p"], SCALE), site["direction"], round(1000*site["mu"]),
                      round(1e6*site["cap_n"])))
        forces.append(rounded(site["f"], 1e6))
    return bodies, sites, forces


class LoadTransferTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = TemporaryDirectory(prefix="sapphire_inn_")
        cls.addClassCleanup(tmp.cleanup)
        cls.out = Path(tmp.name)
        cls.exe = build(cls.out, tests=True)
        cls.trace = json.loads(execute(cls.exe, "--trace"))

    def test_native_contract(self):
        for src in ("lib.rs", "main.rs"):
            self.assertTrue((SRC / src).read_text().startswith("#![forbid(unsafe_code)]"))
        asm = (self.out / "load_transfer.s").read_text()
        self.assertFalse(fused.ANYWHERE.findall(asm))
        unresolved = execute("nm", "-u", self.out / "load_transfer.o").decode()
        self.assertFalse(fused.BANNED_LIBM.findall(unresolved))
        self.assertNotRegex(unresolved, r"\b_*(malloc|calloc|realloc|free)\b|rust_(alloc|dealloc|realloc)")
        tests = execute(self.out / "checks", "--test-threads=1")
        self.assertIn(b"0 failed", tests)
        self.assertGreaterEqual(tests.count(b" ... ok"), 21)
        report = json.loads(execute(self.exe))
        self.assertEqual((report["frames"], report["sites"], report["peak_sites"]), (771, 16311, 26))
        self.assertLessEqual(report["max_force_un"], 100)
        self.assertLessEqual(report["max_moment_fnm"], 100*10**9)
        self.assertTrue(0 < report["affine_certificates"] < report["pairs"])
        self.assertLessEqual(report["bytes"]["window"], 2432)
        self.assertLessEqual(report["bytes"]["search_scratch"], 4096)

    def test_cross_compile_baseline_x86_if_installed(self):
        target = "x86_64-unknown-linux-gnu"
        libdir = execute(compiler(), "--print", "target-libdir", "--target", target).decode().strip()
        if not list(Path(libdir).glob("libstd-*.rlib")):
            self.skipTest("x86_64 Rust standard library missing")
        listing = self.out / "x86.s"
        execute(compiler(), "--target", target, "--edition=2021", "-O", "-D", "warnings",
                "-C", "llvm-args=-fp-contract=off", "-C", "overflow-checks=yes",
                "-C", "target-feature=-fma", "--crate-type=lib", "--emit=asm", "-o", listing,
                SRC / "lib.rs")
        asm = listing.read_text()
        self.assertFalse(fused.ANYWHERE.findall(asm))
        self.assertFalse(fused.BANNED_LIBM.findall(asm))

    def test_trace_replay(self):
        a = execute(self.exe, "--trace")
        b = execute(self.exe, "--trace")
        self.assertTrue(a == b, "two independent process traces differ")
        self.assertTrue(a == execute(self.exe, "--trace-window"), "window changed trace bytes")
        self.assertEqual(self.trace["schema"], "sapphire.load-transfer.v1")
        self.assertEqual(self.trace["actors"], ["Maren", "Resident"])
        self.assertEqual(self.trace["hz"], 60)
        self.assertTrue(1 <= self.trace["item"]["id"] < 2**48)
        self.assertEqual(self.trace["item"]["mass_kg"], 2)
        self.assertEqual(sum(self.trace["segment_g"]), 60000)

    def probes(self, rows, mode="--probe"):
        output = execute(self.exe, mode, input=("\n".join(rows)+"\n").encode())
        results = list(map(json.loads, output.splitlines()))
        self.assertEqual(len(results), len(rows))
        return results

    def test_oblique_multibody_differential(self):
        cases = generated()
        encoded = [row(*case) for case in cases]
        plain = self.verify_proposals(cases, self.probes(encoded, "--reference"))
        conditioned = self.verify_proposals(cases, self.probes(encoded))
        self.assertEqual(plain["impossible"], 192)
        self.assertEqual(conditioned, {VERIFIED: 192, "impossible": 192, "unknown": 0})
        self.assertGreaterEqual(conditioned[VERIFIED], plain[VERIFIED])

    def verify_proposals(self, cases, results):
        counts = {VERIFIED: 0, "unknown": 0, "impossible": 0}
        for (b, s, f, y), result in zip(cases, results):
            self.assertEqual(result["ok"], feasible(b, s, f))
            self.assertLessEqual(result["gap"], separation_bound(b, s, y))
            self.assertLessEqual(result["steps"], 512)
            counts[result["status"]] += 1
            if result["status"] == VERIFIED:
                self.assertTrue(result["ok"] and feasible(b, s, result["field"]))
            if result["status"] == "impossible":
                self.assertFalse(result["ok"])
                self.assertGreater(separation_bound(b, s, result["axis"]), 0)
        return counts

    def test_find_alternative_support_distributions(self):
        # Solve only each frame's wrench constraints. The motion track still
        # requires its own hand allocation and additional approvals.
        cases = [(*as_problem(f), [[0]*6]*3)
                 for take in self.trace["takes"] for f in take["frames"]]
        result = self.verify_proposals(cases, self.probes([row(*case) for case in cases]))
        self.assertEqual(result[VERIFIED], 771)

    def test_two_lifters_cannot_share_an_offset_load_equally(self):
        # A 120 N beam with its center displaced 100 mm needs a 40/80 N split.
        b = [((100_000_000, 0, 0), (0, 120_000_000, 0), ZERO)]
        sites = [(i+1, 0, WORLD, (x, 0, 0), (0, 10000, 0), 0, 100_000_000)
                 for i, x in enumerate((-300_000_000, 300_000_000))]
        rows = [row(b, sites, [(0, 10**6*n, 0), (0, 10**6*(120-n), 0)], [[0]*6])
                for n in range(20, 101)]
        probes = self.probes(rows)
        self.assertEqual([i for i, r in enumerate(probes, 20) if r["ok"]], [40])
        self.assertEqual({r["status"] for r in probes}, {VERIFIED})
        _, _, m = reduced(b, sites, [(0, 60_000_000, 0)]*2)[0]
        self.assertEqual(m, (0, 0, -12*10**15))

    def test_braking_can_defeat_every_grip_despite_adequate_force(self):
        # Hold every demand and site at its dry tick-180 value. Reduce
        # friction only for the four receiving pads. Balance their vertical
        # forces in pairs, keeping the same net force and normal pressure.
        dry = next(take for take in self.trace["takes"] if take["name"] == "dry")
        bodies, sites, field = as_problem(dry["frames"][180])
        index = {site[0]: i for i, site in enumerate(sites)}
        for left, right in ((22, 23), (24, 25)):
            i, j = index[left], index[right]
            for k in (i, j):
                sites[k] = (*sites[k][:5], 465, sites[k][6])
            delta = (field[j][1] - field[i][1]) // 2
            field[i] = add(field[i], (0, delta, 0))
            field[j] = sub(field[j], (0, delta, 0))
        actual = reduced(bodies, sites, field)
        self.assertTrue(feasible(actual, sites, field))  # Every cone and cap.
        for (_, f, _), (_, g, _) in zip(bodies, actual):
            self.assertLessEqual(max(map(abs, sub(f, g))), EPS)
        self.assertGreater(norm(sub(bodies[2][2], actual[2][2])), .040 * 10**15)
        self.assertFalse(feasible(bodies, sites, field))

        # Separate every possible field with the original moment demands.
        axis = [[0]*6, [0]*6, [-103, 75, 20, 715, 0, 3678]]
        result, = self.probes([row(bodies, sites, field, axis, 0)])
        self.assertFalse(result["ok"])
        self.assertEqual(result["gap"], 1_598_886_997_637_212)
        self.assertLessEqual(result["gap"], separation_bound(bodies, sites, axis))

    def test_six_rebalanced_grips_complete_the_original_dry_witness(self):
        # Independent integer check. Even the original dry soles can be
        # retained if we only replace the new four-pad records at six ticks.
        proof = json.loads(execute(self.exe, "--grip-limit"))
        self.assertEqual(proof["schema"], "sapphire.grip-limit.v1")
        self.assertEqual(proof["gap465"], 1_598_886_997_637_212)
        self.assertEqual(proof["mu_milli"], 466)
        self.assertEqual([r["tick"] for r in proof["changes"]], list(range(177, 183)))
        records = {r["tick"]: r["pads_un"] for r in proof["changes"]}
        dry = next(take for take in self.trace["takes"] if take["name"] == "dry")
        for frame in dry["frames"]:
            tick = frame["tick"]
            b, sites, field = as_problem(frame)
            pads = [k for k, site in enumerate(sites) if 22 <= site[0] <= 25]
            for k in pads:
                sites[k] = (*sites[k][:5], 466, sites[k][6])
            self.assertEqual(feasible(b, sites, field), tick not in records)
            if tick in records:
                self.assertEqual([sites[k][0] for k in pads], [22, 23, 24, 25])
                self.assertEqual(len(records[tick]), 4)
                for k, force in zip(pads, records[tick]):
                    field[k] = force
            self.assertTrue(feasible(b, sites, field), tick)

    def test_wet_load_capacity_is_a_bounded_interval(self):
        # Both hands wet. Compare all 37 allocations to the exact 1-D answer.
        # Each subproblem owns a fixed fraction. The split itself is immutable.
        probes, expected = [], []
        for mu in (200, 250, 500):
            for k in range(37):
                for share in (k, 36-k):
                    load = 19_620_000*share//36
                    bodies = [(ZERO, (0, load, 0), ZERO)]
                    sites = [(1, 0, WORLD, (-35_000_000, 0, 0), (10000, 0, 0), mu, 25_000_000),
                             (2, 0, WORLD, (35_000_000, 0, 0), (-10000, 0, 0), mu, 25_000_000)]
                    field = [(25_000_000, load//2, 0), (-25_000_000, load//2, 0)]
                    probes.append(row(bodies, sites, field, [(0, 1, 0, 0, 0, 0)], 0))
                    expected.append(load <= 50_000*mu)
        records = self.probes(probes)
        self.assertEqual([r["ok"] for r in records], expected)
        self.assertEqual([r["gap"] <= 0 for r in records], expected)
        self.assertEqual({r["status"] for r in records}, {"unknown"})
        for index, interval in enumerate((range(18, 19), range(14, 23), range(37))):
            valid = [k for k in range(37) if all(r["ok"] for r in
                     records[74*index+2*k:74*index+2*k+2])]
            self.assertEqual(valid, list(interval))

    def test_reject_partial_stale_impossible_inputs(self):
        b, s, f, y = random_scene(random.Random(12), 1)
        good = row(b, s, f, y)
        bad = [good[:-10], good+" 1", "4 27 0", row(b, s[::-1], f, y)]
        for col, invalid in ((0, 0), (1, 7), (2, 0), (3, (2**31-1, 0, 0)),
                             (4, ZERO), (5, 1600), (6, -10)):
            item = list(s[0])
            item[col] = invalid
            bad.append(row(b, [item]+s[1:], f, y))
        outcomes = self.probes(bad + [good])
        self.assertTrue(all(d["status"] == "invalid" for d in outcomes[:-1]))
        self.assertTrue(outcomes[-1]["ok"])

    def test_dynamics_from_19_segments_and_oriented_object(self):
        for take in self.trace["takes"]:
            frames = take["frames"]
            mass = [masses(frame) for frame in frames]
            for i, frame in enumerate(frames):
                bodies, sites, field = as_problem(frame)
                self.assertTrue(feasible(bodies, sites, field), (take["name"], i))
                for actor, (center, f, torque) in enumerate(bodies):
                    c, target, moment = dynamics(mass[max(0, i-1)][actor], mass[i][actor],
                                                  mass[min(len(mass)-1, i+1)][actor])
                    self.assertLess(norm(sub(c, mul(center, 1e-9))), 1e-9)
                    self.assertLess(norm(sub(target, mul(f, 1e-6))), 1e-6)
                    self.assertLess(norm(sub(moment, mul(torque, 1e-15))), 1e-8)

    def test_all_limb_moments_by_independent_distal_cuts(self):
        # For each distal cut independently reduce the corresponding subset
        # of segment masses, then translate from its own center to the joint.
        for take in self.trace["takes"]:
            frames = take["frames"]
            points = [masses(f) for f in frames]
            for t, f in enumerate(frames):
                for i, actor in enumerate(f["actors"]):
                    p = actor["joints"]
                    measured = actor["joint_torque_Nm"]
                    self.assertEqual(len(measured), 12)
                    for side, base in (("_l", 6), ("_r", 13)):
                        for limb, start, cap in (
                            (("shoulder", "elbow", "wrist"), base, (30, 15, 3)),
                            (("hip", "knee", "ankle"), base+3, (150, 150, 80)),
                        ):
                            for level, name in enumerate(limb):
                                joint = p[name+side]
                                c, force, moment = dynamics(*(
                                    points[s][i][start+level:start+3]
                                    for s in (max(0, t-1), t, min(len(frames)-1, t+1))))
                                goal = add(moment, cross(sub(c, joint), force))
                                for d in f["contacts"]:
                                    if start == base+3:
                                        sign = -int(d["body"] == i and d["feature"] == "sole"+side)
                                    elif side == "_l":
                                        sign = -int(level < 2 and d["body"] == i and d["feature"] == "elbow_l")
                                    else:
                                        sign = int(d["other"] == i and d["feature"] == "hand_r")
                                    if sign:
                                        goal = add(goal, mul(cross(sub(d["p"], joint), d["f"]), sign))
                                self.assertLess(norm(sub(goal, measured[name+side])), 1e-8)
                                self.assertLess(norm(goal), cap[level])
            if take["name"] == "dry":
                loaded = frames[130]["actors"][1]["joint_torque_Nm"]["wrist_r"]
                self.assertAlmostEqual(norm(loaded), 9.81*(2*.095+.45*.050))

    def test_actor_geometry_and_calibrated_contacts(self):
        for take in self.trace["takes"]:
            frames = take["frames"]
            step = [f["actors"][1]["joints"]["sole_r"] for f in frames]
            self.assertGreater(max(p[1] for p in step), 0.045)
            self.assertAlmostEqual(step[0][0]-step[-1][0], 0.225)
            self.assertEqual(len(set(map(tuple, step[30:]))), 1)
            for i, f in enumerate(frames):
                c, s = f["cup"]["yaw_cs"]
                self.assertAlmostEqual(c*c+s*s, 1.)
                cup = f["cup"]["p"]
                self.assertGreaterEqual(cup[1], 1.11-1e-12)

                def local(x, y, z):
                    return add(cup, (c*x+s*z, y, -s*x+c*z))

                expected = set(range(1, 18))
                if i <= 30:
                    expected.difference_update(range(13, 17))
                if f["table_units"] == 65532:
                    expected.add(26)
                for a, actor in enumerate(f["actors"]):
                    j = actor["joints"]
                    self.assertEqual(len(j), 19)
                    for side in ("_l", "_r"):
                        for p, q, length in (("shoulder", "elbow", .32), ("elbow", "wrist", .27),
                                             ("hip", "knee", .445), ("knee", "ankle", .435)):
                            self.assertAlmostEqual(norm(sub(j[p+side], j[q+side])), length)
                    if not a:
                        self.assertLess(norm(sub(j["elbow_l"], (-.295, 1.07, -.17))), 1e-9)
                    if f["grip_units"][a]:
                        sign = 1 if a else -1
                        self.assertLess(norm(sub(j["wrist_r"], local(.095*sign, -.028*sign, 0))), 1e-9)
                        self.assertLess(norm(sub(j["hand_r"], local(.045*sign, -.028*sign, 0))), 1e-9)
                    if f["grip_units"][a] == 65532:
                        expected.update(range(18+4*a, 22+4*a))
                self.assertEqual([d["id"] for d in f["contacts"]], sorted(expected))
                for d in f["contacts"]:
                    idx = d["id"]
                    body, other, normal = d["body"], d["other"], (0, 1, 0)
                    if idx < 17:
                        self.assertEqual((body, other), ((idx-1)//8, -1))
                        sole = "sole_l" if (idx-1) % 8 < 4 else "sole_r"
                        p = f["actors"][body]["joints"][sole]
                        self.assertEqual(p[1], 0)
                        pos = add(p, (-.115 if idx % 2 else .115, 0,
                                      -.05 if (idx-1) % 4 < 2 else .05))
                        mu, cap = .65, 800
                    elif idx == 17:
                        self.assertEqual((body, other), (0, -1))
                        pos, mu, cap = (-.295, 1.02, -.17), .45, 50
                    elif idx < 26:
                        self.assertEqual((body, other), (2, (idx-18)//4))
                        x = -.020 if idx % 2 == 0 else .020
                        z = -1 if (idx-18) % 4 < 2 else 1
                        pos = local(x, -.028 if other else .028, .035*z)
                        normal = (-s*z, 0, -c*z)
                        mu, cap = take["receiver_mu"] if other else .50, 12.5
                    else:
                        self.assertEqual((body, other), (2, -1))
                        pos, mu, cap = (cup[0], 1.02, cup[2]), .4, 250
                    self.assertLess(norm(sub(d["p"], pos)), 1e-9)
                    self.assertEqual(tuple(d["direction"]), rounded(normal, 10000))
                    self.assertLess(norm(sub(d["n"], normal)), .00008)
                    self.assertEqual((d["mu"], d["cap_n"]), (mu, cap))
                    pressure = dot(d["f"], normal)
                    self.assertTrue(0 <= pressure <= cap)
                    self.assertLessEqual(norm(cross(d["f"], normal)), mu*pressure)

    def test_staggered_pinches_and_continuous_local_clearance(self):
        # A straight sweep through the entire cup has clear endpoints.
        self.assertFalse(sweep_clear([(-.1, 0., .01), (-.1, 0., -.01), (.1, 0., .01), (.1, 0., -.01)]))
        for take in self.trace["takes"]:
            prev = {}
            for f in take["frames"]:
                t = f["tick"]
                c, s = f["cup"]["yaw_cs"]

                def local(p):
                    x, y, z = sub(p, f["cup"]["p"])
                    return (c*x-s*z, y, c*z+s*x)

                for i, actor in enumerate(f["actors"]):
                    grip = actor["grip"]
                    self.assertEqual(grip["radius_m"], .007)
                    j = actor["joints"]
                    # Fixture envelope only. No claim about an anatomical rig.
                    self.assertGreater(dot(sub(j["wrist_r"], j["elbow_r"]),
                                           sub(j["hand_r"], j["wrist_r"])), .42*.27*.05)
                    for slot in range(2):
                        key = (i, slot)
                        hinge = grip["hinges"][slot]
                        near = grip["centers"][2*slot+i]
                        far = grip["centers"][2*slot+1-i]
                        self.assertAlmostEqual(norm(sub(near, hinge)), .025)
                        self.assertAlmostEqual(norm(sub(far, near)), .040)
                        self.assertAlmostEqual(norm(sub(far, hinge)), .065)
                        self.assertGreater(min(hinge[1], far[1])-.007, 1.02)
                        current = (local(hinge), local(far))
                        if t:
                            self.assertTrue(sweep_clear((*prev[key], *current)), (take["name"], t, i, slot))
                        prev[key] = current
                        if f["grip_units"][i] == 65532:
                            for lane in range(2):
                                p = grip["centers"][slot*2+lane]
                                index = 18+4*i+2*slot+lane
                                site = next(v for v in f["contacts"] if v["id"] == index)
                                self.assertLess(norm(sub(add(p, mul(site["n"], .007)), site["p"])), 1e-6)
                    if i == 1 and t == 89:
                        spread = [norm(sub(grip["centers"][2*slot], grip["hinges"][slot]))
                                  for slot in range(2)]
                        self.assertAlmostEqual(spread[0], spread[1])
                        # The second strip is still fully open, 25 ms behind.
                        first, second = (abs(local(grip["centers"][k])[2]) for k in (2, 0))
                        self.assertLess(first, second)
                        self.assertAlmostEqual(second, .042+.065*.9/1.2025)

    def test_independent_load_transaction_timeline(self):
        self.assertEqual([t["direct"] for t in self.trace["takes"]], ["verified", "denied", "cancelled"])
        direct, _, cancelled = self.trace["takes"]
        self.assertTrue(direct["frames"][:126] == cancelled["frames"][:126])
        self.assertNotEqual(direct["frames"][126]["action"], cancelled["frames"][126]["action"])
        for take in self.trace["takes"]:
            dry, cancel = take["name"] == "dry", take["name"] == "cancel"
            frames = take["frames"]
            self.assertEqual([f["tick"] for f in frames], list(range(257)))
            self.assertEqual([f["tick"] for f in frames if f["action"] == "speech_hold"],
                             list(range(102, 126)))
            prev = frames[0]
            for t, f in enumerate(frames):
                custody = int(dry and t >= 131)
                place = 2 if not cancel and t >= 209 else custody
                owner = 2 if not cancel and t >= 210 else int(dry and t >= 132)
                self.assertEqual(f["inventory"], [int(i == place) for i in range(3)])
                self.assertEqual(f["sequence"], custody+int(place == 2))
                self.assertEqual(f["location"], ("Maren", "Resident", "Counter")[place])
                self.assertEqual(f["owner"], ("Maren", "Resident", "Counter")[owner])
                self.assertEqual(f["custody"], ("Maren", "Resident")[custody])
                self.assertEqual(f["surface_kg"], prev["pending_kg"])
                self.assertAlmostEqual(sum(f["pending_kg"]), 122)
                j = max(0, min(4, t-97))
                if t > 125:
                    j = max(0, 129-t) if cancel else min(9, t-121) if dry else 4
                k = 0 if cancel else max(0, min(9, t-199))
                b, q = j*j*(27-2*j), k*k*(27-2*k)
                shares = [(729-b)*(729-q), b*(729-q), 729*q]
                self.assertEqual(f["share_units"], shares)
                self.assertEqual(sum(shares), DEN)
                self.assertAlmostEqual(fsum(f["pending_kg"][:2])+f["pending_kg"][4],
                                       60+2*shares[0]/DEN)
                self.assertAlmostEqual(fsum(f["pending_kg"][2:4]), 60+2*shares[1]/DEN)
                self.assertAlmostEqual(f["pending_kg"][5], 2*shares[2]/DEN)
                for a, part in enumerate(shares):
                    actual = [d["f"] for d in f["contacts"] if d["body"] == 2 and
                              (d["other"] == a or (a == 2 and d["other"] == -1))]
                    force = tuple(fsum(row[k] for row in actual) for k in range(3))
                    goal = mul(f["demand"][2]["force_un"], part/DEN/1e6)
                    self.assertLess(norm(sub(force, goal)), 5e-6)
                    posture = f["grip_units"] + [f["table_units"]]
                    old = prev["grip_units"] + [prev["table_units"]]
                    self.assertLessEqual(abs(posture[a]-old[a]), 10922)
                    if part:
                        self.assertEqual((posture[a], old[a]), (65532, 65532))
                prev = f


def benchmark(exe):
    report = json.loads(execute(exe))
    timing = json.loads(execute(exe, "--benchmark"))
    print(json.dumps(report, sort_keys=True))
    stream = ("\n".join(row(*case) for case in generated())+"\n").encode()
    for mode in ("--reference", "--probe"):
        proposals = list(map(json.loads, execute(exe, mode, input=stream).splitlines()))
        result = {key: sum(p["status"] == key for p in proposals)
                  for key in ("feasible", "impossible", "unknown")}
        result["max_steps"] = max(p["steps"] for p in proposals)
        result["total_steps"] = sum(p["steps"] for p in proposals)
        print(mode, json.dumps(result, sort_keys=True))
    print(json.dumps(timing, sort_keys=True))
    for key in ("direct", "window"):
        us = [t/timing["frames_per_batch"]/1000 for t in timing[key]]
        print(f"{key} median {median(us):.3f} us/tick, range {min(us):.3f} to {max(us):.3f}")
    us = [t/timing["takes_per_batch"]/1000 for t in timing["preflight"]]
    print(f"contact preflight median {median(us):.3f} us/take")
    # Account for whole child processes as a separate paired control.
    try:
        import resource
    except ImportError:
        print("process CPU comparison unavailable on this host")
        return

    def cpu():
        usage = resource.getrusage(resource.RUSAGE_CHILDREN)
        return usage.ru_utime + usage.ru_stime

    series = {"direct": [], "window": []}
    for i in range(15):
        for key in (("direct", "window") if i % 2 == 0 else ("window", "direct")):
            start = cpu()
            ticks = int(execute(exe, "--batch-"+key))
            delta = cpu()-start
            if i >= 2:
                series[key].append(round(1e6*delta/ticks, 6))
    print("CPU us/tick", json.dumps(series, sort_keys=True))
    for key, us in series.items():
        print(f"{key} CPU median {median(us):.3f} us/tick over {ticks} ticks/batch")


if __name__ == "__main__":
    if sys.argv[1:] in (["--trace"], ["--grip-limit"], ["--benchmark"]):
        with TemporaryDirectory(prefix="sapphire_inn_") as tmp:
            binary = build(Path(tmp))
            if sys.argv[1] != "--benchmark":
                subprocess.run([binary, sys.argv[1]], check=True, timeout=180)
            else:
                benchmark(binary)
    else:
        unittest.main()
