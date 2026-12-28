"""AK9 synthetic decision controls. Exact SI mechanics, scalar rig and contact witnesses.

These fixtures start after clock alignment, annotation and extraction. They do
not import captures, solve a rig, qualify thresholds or issue a release verdict.
"""
from fractions import Fraction as F
from typing import NamedTuple, Optional
import unittest


class Key(NamedTuple):
    source: int         # Original 48 kHz sample
    seconds: F          # Physical seconds on the interval under test
    decoded: F          # Mapped playback position, including fractional ticks


class Finding(NamedTuple):
    kind: str
    stage: str
    key: Key
    control: str
    reason: str
    observed: object
    limit: object


class Shot(NamedTuple):
    keys: tuple
    grip_deg: Optional[int] = None
    snap: Optional[tuple] = None     # Exact adjacent keys and both signed angles
    excursion_deg: int = 6
    tolerance_deg: int = 1
    rate_deg_s: int = 300
    min_span_s: F = F(1, 10)
    residual_m: F = F(1, 500)
    min_normal_n: int = 10


# Synthetic limits only. 3,600 source samples map to six ticks on the long edge.
KEYS = tuple(Key(s, F(i, 20), 3*i + F(1, 2))
             for s, i in zip((800, 3200, 6800, 9200), (0, 1, 3, 4)))
BEAT = (KEYS[1], KEYS[2], 0, 60)
SHOT = Shot(KEYS, snap=BEAT)


def exact(*values):
    if any(type(v) not in (int, F) for v in values):
        raise ValueError("unverified measurement")


def coverage(shot, rows):
    if not shot.keys or len(rows) != len(shot.keys):
        raise ValueError("missing, reordered or extra witness")
    previous = None
    for key, row in zip(shot.keys, rows):
        exact(*key)
        exact(*row.key)
        if row.key != key:
            raise ValueError("stale witness mapping")
        if previous and not (previous.source < key.source and previous.decoded < key.decoded
                             and F(1, 1000) <= key.seconds - previous.seconds <= F(1, 10)):
            raise ValueError("invalid physical time step")
        previous = key


class Pose(NamedTuple):
    key: Key
    finger: Optional[int]  # Required authored channel, before rest fallback
    elbow: int             # Unwrapped signed hinge degrees
    sole_mm: int = 0       # Displacement from fixed support-local plant
    depth_mm: int = 0      # Nonadjacent pair, penetration positive
    hand_mm: int = 0       # Solved error against moving socket
    closure: bool = True


def pose_lint(shot, rows, stage):
    """One visible digit, elbow, plant, pair, grip and protected closure."""
    coverage(shot, rows)
    exact(shot.excursion_deg, shot.tolerance_deg, shot.rate_deg_s)
    if shot.grip_deg is not None:
        exact(shot.grip_deg)
    if shot.excursion_deg <= 0 or shot.tolerance_deg < 0 or shot.rate_deg_s <= 0:
        raise ValueError("invalid pose calibration")
    if shot.snap is not None:
        start, end, before, after = shot.snap
        exact(before, after)
        if not any((shot.keys[i-1], shot.keys[i]) == (start, end) for i in range(1, len(rows))):
            raise ValueError("stale snap edge")
    findings = []
    for i, row in enumerate(rows):
        def fail(kind, control, reason, observed, limit):
            findings.append(Finding(kind, stage, row.key, control, reason, observed, limit))

        exact(row.elbow, row.sole_mm, row.depth_mm, row.hand_mm)
        if row.finger is None:
            fail("MannequinHands", "L.index", "absent channel", None, "required")
        else:
            exact(row.finger)
            if shot.grip_deg is not None:
                error = abs(row.finger - shot.grip_deg)
                if error > shot.tolerance_deg:
                    fail("MannequinHands", "L.index", "grip error (deg)", error, shot.tolerance_deg)
        if i:
            prev = rows[i-1]
            rate = F(abs(row.elbow - prev.elbow), row.key.seconds - prev.key.seconds)
            snap = shot.snap
            if snap and snap[:2] == (prev.key, row.key):
                error = max(abs(prev.elbow - snap[2]), abs(row.elbow - snap[3]))
                if error > shot.tolerance_deg:
                    fail("JointPop", "L.elbow", "wrong snap (deg)", error, shot.tolerance_deg)
            elif rate > shot.rate_deg_s:
                fail("JointPop", "L.elbow", "unmarked rate (deg/s)", rate, shot.rate_deg_s)
        if abs(row.sole_mm) >= 5:
            fail("FootSkateExceeded", "R.sole", "slide (mm)", abs(row.sole_mm), "<5")
        if row.depth_mm > 1:
            fail("SelfInterpenetration", "R.wrist/torso", "depth (mm)", row.depth_mm, 1)
        # Independent publication checks. A clean six-class report cannot waive them.
        if abs(row.hand_mm) > 2:
            fail("Contact", "L.grip", "anchor error (mm)", abs(row.hand_mm), 2)
        if row.closure is not True:
            fail("Closure", "lips", "lost seal", row.closure, True)

    if shot.grip_deg is None and all(r.finger is not None for r in rows):
        excursion = max(r.finger for r in rows) - min(r.finger for r in rows)
        if excursion < shot.excursion_deg:
            findings.append(Finding("MannequinHands", stage, rows[0].key, "L.index",
                                    "excursion (deg)", excursion, shot.excursion_deg))
    return findings


class Sample(NamedTuple):
    key: Key
    center: tuple       # Combined world CoM (x, y, z) in m


G = (0, -10, 0)


def flight(shot, rows, stage):
    """Fit constant-gravity motion with exact moments, then replay for peak error."""
    coverage(shot, rows)
    exact(shot.min_span_s, shot.residual_m)
    if shot.min_span_s <= 0 or shot.residual_m < 0:
        raise ValueError("invalid flight calibration")
    n, origin = len(rows), rows[0].key.seconds
    if n < 3 or rows[-1].key.seconds - origin < shot.min_span_s:
        raise ValueError("insufficient flight evidence")

    def detrended(row, t):
        return (row.center[j] - g*t*t/2 for j, g in enumerate(G))

    st = stt = F(0)
    sy, sty = [F(0)] * 3, [F(0)] * 3
    for row in rows:
        if len(row.center) != 3:
            raise ValueError("incomplete center")
        exact(*row.center)
        t = F(row.key.seconds - origin)
        st += t
        stt += t*t
        for j, y in enumerate(detrended(row, t)):
            sy[j] += y
            sty[j] += t*y
    denominator = n*stt - st*st  # Positive by the checked spacing.
    slope = [(n*sty[j] - st*sy[j]) / denominator for j in range(3)]
    mean_time = st / n
    means = [s / n for s in sy]
    peak, worst = -1, None
    for row in rows:
        t = F(row.key.seconds - origin)
        error = sum((y - means[j] - slope[j]*(t - mean_time))**2
                    for j, y in enumerate(detrended(row, t)))
        if error > peak:
            peak, worst = error, row.key
    if peak > shot.residual_m**2:
        return [Finding("AirborneBallisticViolation", stage, worst, "CoM",
                        "peak squared residual (m²)", peak, shot.residual_m**2)]
    return []


def balance(shot, rows, stage, support_x, torque_z=0):
    """One sagittal stencil. Horizontal 200 mm support, 60 kg, no other contacts.

    torque_z is dH_C/dt in N m. World y is up. The moving support origin
    enters only when comparing the resulting pressure point to the footprint.
    """
    coverage(shot, rows)
    exact(support_x, torque_z, shot.min_normal_n)
    if shot.min_normal_n <= 0:
        raise ValueError("invalid force calibration")
    a, b, c = rows
    left = b.key.seconds - a.key.seconds
    right = c.key.seconds - b.key.seconds
    for row in rows:
        x, y, z = row.center
        exact(x, y, z)
        if z != 0:
            raise ValueError("out of plane")

    def reaction(axis):
        before = (b.center[axis] - a.center[axis]) / left
        after = (c.center[axis] - b.center[axis]) / right
        return 60 * (2 * (after - before) / (left + right) - G[axis])

    normal = reaction(1)
    if normal <= shot.min_normal_n:
        raise ValueError("unresolved normal force")
    offset = b.center[0] - support_x + (torque_z - b.center[1]*reaction(0)) / normal
    if abs(offset) > F(1, 10):
        return [Finding("CoMBalanceBreak", stage, b.key, "R.sole",
                        "ZMP offset (m)", offset, (-F(1, 10), F(1, 10)))]
    return []


POSES = tuple(Pose(k, digit, elbow) for k, digit, elbow in
              zip(KEYS, (30, 32, 36, 36), (0, 0, 60, 60)))


def arc(keys):
    # Independent launch (2, 3, -1) m/s with a nonzero initial position.
    return tuple(Sample(k, (7 + 2*t, 1 + 3*t - 5*t*t, 2 - t))
                 for k in keys for t in (k.seconds,))


class MotionLint(unittest.TestCase):
    def test_reject_stale_mapping_and_unusable_calibration(self):
        moved = KEYS[-1]._replace(decoded=13)
        with self.assertRaisesRegex(ValueError, "mapping"):
            pose_lint(SHOT, POSES[:-1] + (POSES[-1]._replace(key=moved),), "decoded")
        with self.assertRaisesRegex(ValueError, "snap"):
            pose_lint(SHOT._replace(snap=(KEYS[0], KEYS[2], 0, 60)), POSES, "controls")
        for bad in (SHOT._replace(rate_deg_s=0), SHOT._replace(grip_deg=float("nan"))):
            with self.assertRaises(ValueError):
                pose_lint(bad, POSES, "source")
        with self.assertRaises(ValueError):
            flight(SHOT._replace(residual_m=-1), arc(KEYS), "source")

    def test_grip_requires_an_authored_target_and_channel(self):
        fixed = SHOT._replace(grip_deg=30)
        held = tuple(r._replace(finger=30) for r in POSES)
        self.assertEqual(pose_lint(fixed, held, "source"), [])
        self.assertEqual(pose_lint(SHOT, POSES, "source"), [])  # Exactly 6°.
        finding, = pose_lint(SHOT, held, "source")
        self.assertEqual((finding.kind, finding.observed, finding.limit),
                         ("MannequinHands", 0, 6))
        for shot in (fixed, SHOT):
            missing = held[:2] + (held[2]._replace(finger=None),) + held[3:]
            self.assertEqual(pose_lint(shot, missing, "controls"), [
                Finding("MannequinHands", "controls", Key(6800, F(3, 20), F(19, 2)),
                        "L.index", "absent channel", None, "required")])
        finding, = pose_lint(fixed, (held[0]._replace(finger=0),) + held[1:], "decoded")
        self.assertEqual(finding.observed, 30)

    def test_snap_permits_one_signed_edge_only(self):
        self.assertEqual(pose_lint(SHOT, POSES, "decoded"), [])
        issue, = pose_lint(SHOT._replace(snap=None), POSES, "decoded")
        self.assertEqual(issue, Finding("JointPop", "decoded", KEYS[2], "L.elbow",
                                        "unmarked rate (deg/s)", 600, 300))
        reverse = tuple(r._replace(elbow=-r.elbow) for r in POSES)
        issue, = pose_lint(SHOT, reverse, "decoded")
        self.assertEqual(issue.observed, 120)
        for angle, count in ((75, 0), (76, 1)):
            neighbor = POSES[:3] + (POSES[3]._replace(elbow=angle),)
            self.assertEqual(len(pose_lint(SHOT, neighbor, "decoded")), count)

    def test_recheck_unchanged_witnesses_after_cleanup_and_decode(self):
        # Root correction moves solved points. Protected keys and targets stay fixed.
        def solved(root_mm):
            return tuple(r._replace(sole_mm=offset, hand_mm=offset)
                         for r, offset in zip(POSES, root_mm))

        self.assertEqual(pose_lint(SHOT, solved((0, 1, 2, 2)), "controls"), [])
        rows = solved((0, 1, 2, 5))  # Every adjacent displacement is under 5 mm.
        issues = pose_lint(SHOT, rows, "controls")
        self.assertEqual([(f.kind, f.key) for f in issues],
                         [("FootSkateExceeded", KEYS[-1]), ("Contact", KEYS[-1])])
        self.assertEqual(pose_lint(SHOT, rows, "controls"), issues)
        good = POSES[0]._replace(depth_mm=1, sole_mm=F(4999, 1000))
        self.assertEqual(pose_lint(SHOT, (good,) + POSES[1:], "controls"), [])
        bad = good._replace(depth_mm=F(1001, 1000), closure=False)
        self.assertEqual([f.kind for f in pose_lint(SHOT, (bad,) + POSES[1:], "decoded")],
                         ["SelfInterpenetration", "Closure"])
        with self.assertRaisesRegex(ValueError, "witness"):
            pose_lint(SHOT, POSES[:-1], "decoded")

    def test_uneven_physical_time_and_inertial_flight(self):
        world = arc(KEYS)
        self.assertEqual(flight(SHOT, world, "source"), [])
        # Remove an accelerating carrier. This spoils a valid world trajectory.
        local = tuple(Sample(k, (x - k.seconds**2, y, z)) for k, (x, y, z) in world)
        issue, = flight(SHOT, local, "source")
        self.assertEqual((issue.kind, issue.observed),
                         ("AirborneBallisticViolation", F(3, 800)**2))
        # Compare the wrong 60 Hz interpretation against a long enough sequence.
        keys = tuple(Key(i*800, F(i*(i+1), 200), i) for i in range(7))
        actual = arc(keys)
        self.assertEqual(flight(Shot(keys), actual, "source"), [])
        uniform = tuple(k._replace(seconds=F(i, 60)) for i, k in enumerate(keys))
        wrong_clock = tuple(Sample(k, row.center) for k, row in zip(uniform, actual))
        issue, = flight(Shot(uniform), wrong_clock, "source")
        self.assertEqual(issue.kind, "AirborneBallisticViolation")

    def test_max_vector_residual_and_earliest_tie(self):
        for dz, count in ((0, 0), (F(1, 10000), 1)):
            # Orthogonal to both the constant and the linear fit components.
            rows = tuple(Sample(k, (x + sign*F(1, 500), y, z + sign*dz))
                         for (k, (x, y, z)), sign in zip(arc(KEYS), (1, -1, -1, 1)))
            issues = flight(SHOT, rows, "decoded")
            self.assertEqual(len(issues), count)
            if count:
                self.assertEqual(issues[0].key, KEYS[0])

    def test_replay_long_arc_with_a_late_error(self):
        keys = tuple(Key(i*800, F(i, 60), i) for i in range(601))
        rows = list(arc(keys))
        # This second difference has zero sum and first moment. The fitted
        # trajectory is unchanged and the middle sample misses by exactly 4 mm.
        for i, delta in zip((-3, -2, -1), (2, -4, 2)):
            k, (x, y, z) = rows[i]
            rows[i] = Sample(k, (x, y + F(delta, 1000), z))
        issue, = flight(Shot(keys), rows, "decoded")
        self.assertEqual((issue.key, issue.observed), (keys[-2], F(4, 1000)**2))

    def test_short_duplicate_and_incomplete_flights_are_inconclusive(self):
        for keys in (KEYS[1:3], tuple(k._replace(seconds=k.seconds/4) for k in KEYS),
                     (KEYS[0], KEYS[1], KEYS[2]._replace(seconds=KEYS[1].seconds), KEYS[3])):
            with self.assertRaises(ValueError):
                flight(Shot(keys), arc(keys), "controls")
        with self.assertRaisesRegex(ValueError, "witness"):
            flight(SHOT, arc(KEYS[:3]), "controls")

    def test_world_wrench_on_moving_plane(self):
        shot = Shot(KEYS[:3])

        def inspect(speed=0, accel=0, lean=0, torque=0):
            def origin(t):
                return speed*t + accel*t*t/2
            rows = tuple(Sample(k, (origin(k.seconds) + lean, 1, 0)) for k in shot.keys)
            return balance(shot, rows, "decoded", origin(KEYS[1].seconds), torque)

        self.assertEqual(inspect(), [])
        self.assertEqual(inspect(speed=8), [])
        issue, = inspect(speed=8, accel=2)
        self.assertEqual((issue.kind, issue.key, issue.observed),
                         ("CoMBalanceBreak", KEYS[1], -F(1, 5)))
        self.assertEqual(inspect(speed=8, accel=2, lean=F(1, 5)), [])
        self.assertEqual(inspect(torque=60), [])  # Exactly on the edge.
        self.assertTrue(inspect(torque=61))
        # τ_z = (X - x) F_y + y F_x. An offset center breaks sign symmetry.
        issue, = inspect(lean=F(8, 100), torque=18)
        self.assertEqual(issue.observed, F(11, 100))
        self.assertEqual(inspect(lean=F(8, 100), torque=-18), [])
        falling = tuple(Sample(k, (0, 1 - 5*k.seconds**2, 0)) for k in shot.keys)
        with self.assertRaisesRegex(ValueError, "normal force"):
            balance(shot, falling, "decoded", 0)


if __name__ == "__main__":
    unittest.main()
