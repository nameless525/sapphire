"""M7 swivel control. Python 3.9+, Rust, nm. Run under python3 -ISB.

--trace prints the small common hold. --overlay prints the full original
schema with changed fields and an extra top-level swivel object. --benchmark
times the planner and a separate direct comparison, without Studio or I/O.
"""
from __future__ import annotations

import json
from pathlib import Path
import platform
import shutil
from statistics import median
import sys
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from . import test_m7_load_transfer as original
    from .fp_gate import fused
    from .load_transfer import swivel_studio as display
    from .swivel import enclose
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_load_transfer as original
    from fp_gate import fused
    from load_transfer import swivel_studio as display
    from swivel import enclose

TOOLS = Path(__file__).resolve().parent
SRC = TOOLS / "swivel"
SENTINEL = (b"D1 swivel 771 frames, 54 elbow changes, 60 support updates, "
            b"greedy blocked at 107, 4 speed changes")
execute = original.execute


def flags():
    options = [original.compiler(), "--edition=2021", "-C", "llvm-args=-fp-contract=off",
               "-D", "warnings", "-C", "overflow-checks=yes", "-O"]
    if platform.machine().lower() in ("x86_64", "amd64"):
        options.extend(["-C", "target-feature=-fma"])
    return options


def build(out):
    execute(*flags(), "--crate-name=swivel", "--emit=link,obj,asm", "--out-dir", out, SRC/"check.rs")
    return out/"swivel"


def packed(out):
    # Test-only bridge in the same module as private K5 functions. Stage
    # exact copies in scratch and leave all original module paths intact.
    (out/"motion").mkdir()
    for p in (TOOLS/"motion").glob("*.rs"):
        shutil.copyfile(p, out/"motion"/p.name)
    root = out/"k5.rs"
    root.write_bytes((TOOLS/"anim_core_v2.rs").read_bytes()+b"\n"+(SRC/"access.rs").read_bytes())
    execute(*flags(), "-A", "dead-code", "--crate-type=lib", "--out-dir", out, root)
    exe = out/"packed"
    execute(*flags(), "--cfg", "swivel_packed", "--extern", "k5="+str(out/"libk5.rlib"),
            SRC/"check.rs", "-o", exe)
    return json.loads(execute(exe, "--packed"))


def trace(exe):
    return json.loads(execute(exe, "--trace"))


def validate_hold(report):
    check = unittest.TestCase()
    check.assertEqual((report["schema"], report["hz"], report["blocked"], report["changes"]),
                      ("sapphire.swivel.v1", 60, 107, 4))
    check.assertEqual(report["radii_m"], [.043, .043, .038])
    check.assertEqual(report["ball_radius_m"], .017)
    check.assertEqual([k["tick"] for k in report["knots"]], list(range(102, 126)))
    shoulder, elbow = enclose.inn_check(report)
    check.assertLess(shoulder, 23000)
    check.assertLess(elbow, 8000)


def overlay(out, exe):
    """Use the original trace verbatim except for the fields tested below."""
    data = json.loads(execute(original.build(out), "--trace"))
    data["swivel"] = control = trace(exe)
    rows = list(map(json.loads, execute(exe, "--audit").splitlines()))
    knots = control["knots"]
    check = unittest.TestCase()
    validate_hold(control)
    check.assertEqual(len(rows), 3*len(knots))
    axes = ("shoulder_l elbow_l wrist_l shoulder_r elbow_r wrist_r "
            "hip_l knee_l ankle_l hip_r knee_r ankle_r").split()
    check.assertEqual(len(data["takes"]), 3)
    for n, (take, route) in enumerate(zip(data["takes"], ("Direct", "Table", "Cancel"))):
        poses = supports = 0
        for i, knot in enumerate(knots):
            row = rows[n*len(knots)+i]
            frame = take["frames"][knot["tick"]]
            check.assertEqual((row["route"], row["tick"]), (route, frame["tick"]))
            actor = frame["actors"][1]
            for field, key in (("shoulder_r", "shoulder"), ("elbow_r", "neutral"),
                               ("wrist_r", "wrist"), ("hand_r", "hand")):
                check.assertEqual(actor["joints"][field], control[key])
            check.assertEqual(frame["cup"]["p"], control["cup"])
            check.assertEqual(row["elbow"], knot["elbow"])
            poses += row["elbow"] != actor["joints"]["elbow_r"]
            actor["joints"]["elbow_r"] = row["elbow"]
            actor["com"] = row["com"]
            center = tuple(sum(m*p[k] for m, p in original.anatomy(actor))/60 for k in range(3))
            check.assertLess(original.norm(original.sub(center, row["com"])), 1e-12)
            check.assertEqual(len(row["joint_Nm"]), len(axes))
            for key, moment in zip(axes, row["joint_Nm"]):
                if key in ("shoulder_l", "elbow_l", "wrist_l", "wrist_r"):
                    check.assertEqual(moment, actor["joint_torque_Nm"][key])
                actor["joint_torque_Nm"][key] = moment
            if n == 0:
                for key in ("shoulder", "elbow"):
                    check.assertAlmostEqual(knot[key+"_Nm"],
                                            original.norm(actor["joint_torque_Nm"][key+"_r"]))
            frame["demand"][1] = {key: row[key] for key in ("c_nm", "force_un", "torque_fnm")}
            feet = frame["contacts"][8:16]
            check.assertEqual([site["id"] for site in feet], list(range(9, 17)))
            check.assertEqual(len(row["sole_un"]), len(feet))
            forces = [[x/10**6 for x in f] for f in row["sole_un"]]
            supports += forces != [site["f"] for site in feet]
            for site, f in zip(feet, forces):
                site["f"] = f
        check.assertEqual((poses, supports), (18, 20))

    # Run the untouched original Python oracles on the new frames.
    audit = original.LoadTransferTests()
    audit.trace = data
    audit.test_dynamics_from_19_segments_and_oriented_object()
    audit.test_all_limb_moments_by_independent_distal_cuts()
    audit.test_actor_geometry_and_calibrated_contacts()
    audit.test_staggered_pinches_and_continuous_local_clearance()
    audit.test_independent_load_transaction_timeline()
    sight(data)
    return data


def sight(data):
    """Seal a common sight corridor for every D16 stripe point, both eyes.

    The supporting half-spaces are independent of lateral position and of
    the chosen path. Use binary64 source intervals in metres, with 0.1 mm
    on eye depth for the display rounding plus the depth guard. The ordinary
    endpoints move affinely. enclose.certified bounds the nonlinear swivel.
    """
    check = unittest.TestCase()
    millimeter = enclose.SCALE//1000
    check.assertGreater((2550-2260)**2, 5*(43+86)**2)
    for take in data["takes"]:
        frames = take["frames"][120:133]
        check.assertEqual([f["tick"] for f in frames], list(range(120, 133)))
        for frame in frames:
            host, guest = frame["actors"]
            # Target is on the top, 35 mm toward the resident. Every ray
            # has X >= 34, Y >= 1294, 2Y-X >= 2550 throughout, in mm.
            cx, cy, _ = enclose.vec(frame["cup"]["p"])
            hx, hy, _ = enclose.vec(guest["joints"]["head"])
            tx, ty = cx + enclose.ratio(35, 1000), cy + enclose.ratio(90, 1000)
            ex = hx - enclose.ratio(30, 1000)
            for xlo, xhi, y in ((tx.lo, tx.hi, ty.lo),
                                (ex.lo-millimeter//10, ex.hi+millimeter//10, hy.lo)):
                check.assertGreaterEqual(xlo, 34*millimeter)
                check.assertGreaterEqual(y, 1294*millimeter)
                check.assertGreaterEqual(2*y-xhi, 2550*millimeter)
            for side in ("_l", "_r"):
                for name in ("shoulder", "elbow", "wrist"):
                    key = name+side
                    check.assertLess(enclose.exact(host["joints"][key][0]).hi, -34*millimeter)
                    x, y, _ = enclose.vec(guest["joints"][key])
                    check.assertLess((2*y-x).hi, 2260*millimeter)
            for actor in (host, guest):
                strip = actor["grip"]
                for point in strip["hinges"] + strip["centers"]:
                    top = enclose.exact(point[1]) + strip["radius_m"]
                    check.assertLess(top.hi, 1241*millimeter)


class SwivelTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = TemporaryDirectory(prefix="sapphire_swivel_")
        cls.addClassCleanup(tmp.cleanup)
        cls.out = Path(tmp.name)
        cls.exe = build(cls.out)

    def test_native(self):
        self.assertEqual(execute(self.exe).splitlines(), [SENTINEL])
        self.assertFalse(fused.ANYWHERE.findall((self.out/"swivel.s").read_text()))
        self.assertNotRegex(execute("nm", "-u", self.out/"swivel.o").decode(), fused.BANNED_LIBM)
        tests = self.out/"tests"
        execute(*flags(), "--test", SRC/"check.rs", "-o", tests)
        result = execute(tests, "--test-threads=1", "--color", "never")
        self.assertIn(b"0 failed", result)
        self.assertGreaterEqual(result.count(b" ... ok"), 11)

    def test_all_three_takes(self):
        data = overlay(self.out, self.exe)
        self.assertEqual(data["swivel"], trace(self.exe))
        view = display.project(data)
        self.assertEqual(display.render(view), display.OUTPUT.read_bytes())
        self.assertEqual((len(view["poses"]), len(view["gaps_mm"])), (13, 24))
        self.assertEqual([min(column) for column in zip(*view["gaps_mm"])], [-19.723, 11.565])
        self.assertEqual([k["tick"] for k, g in zip(view["trace"]["knots"], view["gaps_mm"])
                          if g[0] < 0], list(range(109, 119)))
        for changes in view["changes"].values():
            self.assertEqual(sum("actors" in v for v in changes.values()), 18)
            self.assertEqual(sum("vertical" in v for v in changes.values()), 20)
        # Neither a different arm nor an otherwise invisible change to a
        # third party's force is a valid display delta.
        f = data["takes"][1]["frames"][113]
        for row, key, value in [(f, "custody", "Resident"),
                                (f["actors"][1]["joints"], "wrist_r", [0., 0., 0.]),
                                (f["contacts"][0], "f", [0., 0., 0.])]:
            old = row[key]
            self.assertNotEqual(old, value)
            row[key] = value
            with self.assertRaises(ValueError):
                display.project(data)
            row[key] = old

    def test_ideal_motion(self):
        validate_hold(trace(self.exe))

    def test_corrupted_control(self):
        # A matching grip and two individually valid poses do not certify
        # velocity continuity. The same applies to an edited tip trajectory.
        for field, value in (("speed_dps", 0), ("ball", [0., 0., 0.])):
            report = trace(self.exe)
            knot = report["knots"][4]
            self.assertNotEqual(knot[field], value)
            knot[field] = value
            with self.assertRaises(AssertionError):
                validate_hold(report)

    def test_pulse_and_cancel(self):
        paths = json.loads(execute(self.exe, "--pulse"))
        for upper, lower in enclose.pulse_check(paths):
            self.assertLess(upper, 16500)
            self.assertLess(lower, 8600)

    def test_decoded_contacts(self):
        report = packed(self.out)
        self.assertEqual((report["bins"], report["seams"]), (23*1024, 8))
        self.assertGreater(report["fits"], 130000)
        self.assertGreater(report["min_gap_mm"], 11.5)
        self.assertLess(report["neutral_sample_mm"], -19.7)
        for value, limit in zip(report["max_mm"], (.062, .044, .036, .068)):
            self.assertLess(value, limit)


def benchmark(exe):
    print(execute(exe).decode().strip())
    for raw in execute(exe, "--benchmark").splitlines():
        print(raw.decode())
        row = json.loads(raw)
        for name, values in row.items():
            if isinstance(values, list):
                count, unit = (row["frames"], "frame") if "frames" in row else (row["plans"], "plan")
                us = [ns/count/1000 for ns in values]
                print(f"{name} median {median(us):.3f} us/{unit}, range {min(us):.3f} to {max(us):.3f}")


if __name__ == "__main__":
    if sys.argv[1:] in (["--trace"], ["--overlay"], ["--benchmark"]):
        with TemporaryDirectory(prefix="sapphire_swivel_") as directory:
            out = Path(directory)
            exe = build(out)
            if sys.argv[1] == "--trace":
                raw = execute(exe, "--trace")
                validate_hold(json.loads(raw))
                sys.stdout.buffer.write(raw)
            elif sys.argv[1] == "--overlay":
                print(json.dumps(overlay(out, exe), allow_nan=False, separators=(",", ":")))
            else:
                benchmark(exe)
    else:
        unittest.main()
