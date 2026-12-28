"""Synthetic group-tick, curl and attachment witnesses. No runtime qualification."""
from dataclasses import dataclass, replace
from fractions import Fraction
from itertools import product
from math import atan2, cos, degrees, exp, hypot, isfinite, nextafter, radians, sin
from pathlib import Path
import sys
import unittest

if __package__:
    from .test_m7_loads import FULL, STEP, limit
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_loads import FULL, STEP, limit


@dataclass(frozen=True)
class Checkpoint:
    tick: int = 0
    distance_mm: int = 3990
    far: bool = False
    dwell: int = 30
    ramp: int = 0


def play(pumps, start=Checkpoint(), *, display_feedback=False, pin=None):
    """Observe a single optional component. Loads are synthetic mode markers."""
    s = start
    displayed = 3990
    trace = []
    for count in pumps:
        for _ in range(count):
            tick = s.tick + 1
            distance = displayed if display_feedback else s.distance_mm
            request = distance**2 > 4000**2
            far = request if s.dwell >= 30 else s.far
            if tick == pin:
                far = False
            dwell = 1 if far != s.far else min(30, s.dwell + 1)
            ramp = min(15, s.ramp + 1) if far else max(0, s.ramp - 1)
            # The outgoing tick supplies the next uncheated anchor.
            s = Checkpoint(tick, 4010 if tick < 33 else 3990, far, dwell, ramp)
            owner, load = ("K", 1) if far else ("D", 3)
            broken = tick == 2 and load > 2
            cue = (tick, "lost") if broken else None
            trace.append((s, request, owner, load, broken, cue))
        displayed = s.distance_mm
    return trace


def play_hysteresis(distances_mm, start=Checkpoint(distance_mm=3790, far=False, dwell=30, ramp=0),
                    *, promote_mm=3800, demote_mm=4200, pin_tick=None):
    """D11 I20 FocalTier hysteresis witness (<3.80 m promote / >4.20 m demote)."""
    s = start
    trace = []
    for tick, dist in enumerate(distances_mm, 1):
        if s.far:
            request = not (dist**2 < promote_mm**2)
        else:
            request = dist**2 > demote_mm**2
        far = request if s.dwell >= 30 else s.far
        if tick == pin_tick:
            far = False
        dwell = 1 if far != s.far else min(30, s.dwell + 1)
        ramp = min(15, s.ramp + 1) if far else max(0, s.ramp - 1)
        s = Checkpoint(tick, dist, far, dwell, ramp)
        trace.append((s, request))
    return trace


class FramingTests(unittest.TestCase):
    def test_display_feedback_changes_break_and_cue(self):
        separate = play([1] * 4, display_feedback=True)
        burst = play([4], display_feedback=True)
        self.assertEqual(separate[1][2:], ("K", 1, False, None))
        self.assertEqual(burst[1][2:], ("D", 3, True, (2, "lost")))

    def test_partition_redraw_pin_and_silent_seek(self):
        for pin in (None, 3):
            full = play([1] * 52, pin=pin)
            self.assertEqual([r[1] for r in full[:4]], [False, True, True, True])
            self.assertEqual(full[2][2], "D" if pin else "K")
            for pumps in product(range(5), repeat=4):
                if sum(pumps) == 4:
                    self.assertEqual(play([*pumps, *([4] * 12)], pin=pin), full)
            for index, row in enumerate(full, 1):
                n, tail = divmod(len(full) - index, 4)
                replay = play([0, *([4] * n), tail], row[0], pin=pin)
                self.assertEqual(replay, full[index:])
        self.assertFalse(play([1], Checkpoint(distance_mm=4000))[0][1])
        self.assertEqual(play([0, 0]), [])
        ramps = [r[0].ramp for r in play([4] * 13)]
        self.assertEqual(ramps[1:16], list(range(1, 16)))
        self.assertEqual(ramps[33:48], list(range(14, -1, -1)))

    def test_lod_hysteresis_and_g6_digit_bodies_ramp(self):
        # Audit-char-pose P0-8: 0.40 m spatial hysteresis band (<3.80 m promote / >4.20 m demote)
        # prevents 0.5 s FocalTier thrashing for an actor swaying across 3.99 <-> 4.01 m.
        sway = [3990 if (t // 30) % 2 == 0 else 4010 for t in range(180)]
        trace = play_hysteresis(sway)
        self.assertTrue(all(not row[0].far for row in trace))
        # Crossing above 4.20 m demotes cleanly; swaying back into [3.80, 4.20] stays far;
        # crossing below 3.80 m after 30-tick dwell promotes cleanly.
        walk = [4210] * 35 + [3950] * 35 + [3790] * 35
        wtrace = play_hysteresis(walk)
        self.assertTrue(wtrace[0][0].far)
        self.assertTrue(all(row[0].far for row in wtrace[:70]))
        self.assertFalse(wtrace[70][0].far)
        # G6 digit fade-out ramp (<= 0.5 deg/tick) and Bodies slot release synchronized to
        # D3's max(15, ceil(dist_mm), ceil(angle_deg / 0.5)) (up to 30 ticks at 30 mm / 12 deg).
        curl_deg = 45.0
        digit_ticks = 0
        while curl_deg > 0.0:
            step = min(0.5, curl_deg)
            self.assertLessEqual(step, 0.5)
            curl_deg -= step
            digit_ticks += 1
        self.assertEqual(digit_ticks, 90)
        bodies_release_ticks = lambda dist_mm, angle_deg: max(15, int(-(-dist_mm // 1)), int(-(-angle_deg * 2 // 1)))
        self.assertEqual(bodies_release_ticks(30, 12), 30)
        self.assertEqual(bodies_release_ticks(5, 2), 15)


@dataclass(frozen=True)
class PropLoad:
    """Q21 fixture with one always-admitted creak and a 120 ms mix cooldown."""
    source: tuple = ()  # prop, generation, load source, LOD, calibration
    tick: int = 0
    force: int = 0
    deadline: int = 0

    def observe(self, source, tick, force, *, silent=False):
        if tick != self.tick + 1:
            raise ValueError("missing owner tick")
        sample = tick * 800  # unit-rate fixture only
        rate = (force - self.force) * 60 if source == self.source else None
        start = rate is not None and rate >= 180 and sample >= self.deadline
        deadline = sample + 5760 if start else self.deadline
        return PropLoad(source, tick, force, deadline), rate, start and not silent


class PropSeekTests(unittest.TestCase):
    def test_exact_seek_before_rise_and_during_cooldown(self):
        source = (7, 3, "D7", 1, 2)
        state, trace = PropLoad(), []
        for tick in range(1, 12):
            state, rate, cue = state.observe(source, tick, 9 + 3*tick)
            trace.append((state, rate, cue))
        self.assertEqual([s.tick for s, _, cue in trace if cue], [2, 10])
        self.assertEqual(trace[1][0].deadline, 7360)
        for cut in range(1, 11):
            restored = replace(trace[cut-1][0])
            self.assertEqual(restored.observe(source, cut+1, 9 + 3*(cut+1)), trace[cut])
        # A silent advance must still set the logical deadline. Discarding
        # the predecessor instead would miss the rise at the seek boundary.
        seed = trace[0][0]
        silent, rate, cue = seed.observe(source, 2, 15, silent=True)
        self.assertEqual((silent, rate, cue), (trace[1][0], 180, False))
        self.assertEqual(silent.observe(source, 3, 18), trace[2])
        for changed in ((8, 3, "D7", 1, 2), (7, 4, "D7", 1, 2), (7, 3, "L12", 1, 2),
                        (7, 3, "D7", 2, 2), (7, 3, "D7", 1, 3)):
            self.assertEqual(seed.observe(changed, 2, 15)[1:], (None, False))
        with self.assertRaises(ValueError):
            seed.observe(source, 3, 18)


@dataclass(frozen=True)
class Digit:
    phase_samples: int = 0
    goal: float = 0
    lag: float = 0
    previous: float = 0
    blockers: tuple = (45, 55, 60)  # First obstruction angles on each swept path.


def curl(digit, cache):
    """Fixed palm and target. Illustrative 25 ms exponential, immediate retract."""
    if digit not in cache:
        cache[digit] = min(digit.goal + digit.lag, *digit.blockers)
    stop = cache[digit]
    return min(stop, stop + (digit.previous - stop) * exp(-800 / 1200))


class CurlTests(unittest.TestCase):
    def test_stagger_damping_and_fourth_blocker(self):
        # At tick 2 the second digit is 400 samples past its 25 ms stagger.
        base = Digit()
        target = replace(base, phase_samples=2 * 800 - 1200, goal=10 / (1 - exp(-800 / 1200)))
        cache = {}
        before = curl(base, cache)
        after = curl(target, cache)
        error_mm = 80 * sin(radians(after - before) / 2)
        self.assertAlmostEqual(error_mm, 6.97, places=2)
        self.assertGreater(error_mm, 1.5)
        damping = replace(target, previous=after)
        self.assertGreater(curl(damping, cache), after)
        lagged = replace(damping, lag=-1)
        self.assertLess(curl(lagged, cache), curl(damping, cache))
        blocked = replace(lagged, blockers=lagged.blockers + (3,))
        self.assertEqual(curl(blocked, cache), 3)
        for digit in (base, target, damping, lagged, blocked):
            self.assertEqual(curl(digit, cache), curl(digit, {}))


@dataclass(frozen=True)
class Socket:
    """Planar translation in mm and complex rotation for a rigid socket."""
    origin: complex
    rotation: complex

    def apply(self, local):
        return Socket(self.origin + self.rotation * local.origin, self.rotation * local.rotation)

    def relative(self, world):
        # Convert before subtraction so an overflowing difference of two
        # finite integer inputs also yields a rejectable nonfinite local.
        offset = complex(world.origin) - complex(self.origin)
        return Socket(offset / self.rotation, world.rotation / self.rotation)

    def rigid(self):
        z = self.rotation
        return (finite_point(self.origin) and finite_point(z)
                and abs(hypot(z.real, z.imag) - 1) <= 1e-12)


def finite_point(point):
    if type(point) not in (float, int, complex):
        return False
    try:
        return isfinite(point.real) and isfinite(point.imag)
    except OverflowError:
        return False


def distance_mm(a, b):
    return hypot(float(a.real) - float(b.real), float(a.imag) - float(b.imag))


def same_pose(a, b):
    """Absolute f64 roundoff budget for the planar witness only."""
    if not (a.rigid() and b.rigid()):
        return False
    delta = a.rotation.conjugate() * b.rotation
    return (distance_mm(a.origin, b.origin) <= 1e-8
            and abs(atan2(delta.imag, delta.real)) <= 1e-12)


def acyclic(parents):
    complete = set()
    for node in parents:
        path = set()
        while node is not None and node not in complete:
            if node in path:
                return False
            path.add(node)
            node = parents.get(node)
        complete.update(path)
    return True


def switch(old, sockets, followers, parents):
    """Other proposed edges are already merged. Refusal grants no fallback proof."""
    giver, receiver = sockets.get(old[0]), sockets.get("receiver")
    if (not acyclic({**parents, "mug": "receiver"})
            or any(not isinstance(s, Socket) or not s.rigid() for s in (giver, receiver, old[1]))):
        return old
    world = giver.apply(old[1])
    if not world.rigid():
        return old
    local = receiver.relative(world)
    if not local.rigid():
        return old
    rebuilt = receiver.apply(local)
    if not same_pose(rebuilt, world) or any(
            not finite_point(point) or distance_mm(point, rebuilt.origin) > 5
            for point in followers):
        return old
    return "receiver", local


class HandoffTests(unittest.TestCase):
    def test_repaired_receiver_and_moving_giver(self):
        old = ("giver", Socket(10, 1j))
        early = Socket(90, -1j)
        repaired = Socket(102, -1j)
        sockets = {"giver": Socket(100, 1j), "receiver": repaired}
        world = sockets["giver"].apply(old[1])
        stale = repaired.apply(early.relative(world))
        self.assertEqual(abs(stale.origin - world.origin), 12)
        followers = [world.origin, world.origin + 5]
        owner, local = switch(old, sockets, followers, {})
        self.assertEqual(owner, "receiver")
        self.assertEqual(repaired.apply(local), world)
        self.assertIs(switch(old, sockets, [*followers, world.origin + 6], {}), old)
        for key in sockets:
            singular = {**sockets, key: Socket(102, 0)}
            self.assertIs(switch(old, singular, followers, {}), old)
        cycle = {"receiver": "tray", "tray": "mug"}
        self.assertIs(switch(old, sockets, followers, cycle), old)

    def test_full_turn_and_reconstructed_pose(self):
        old = ("giver", Socket(10, 1j))
        giver = Socket(100, 1j)
        world = giver.apply(old[1])
        for step in range(360):
            a = radians(step)
            receiver = Socket(102, complex(cos(a), sin(a)))
            sockets = {"giver": giver, "receiver": receiver}
            owner, local = switch(old, sockets, [world.origin], {})
            self.assertEqual(owner, "receiver", step)
            rebuilt = receiver.apply(local)
            self.assertLess(abs(rebuilt.origin - world.origin), 1e-12)
            self.assertLess(abs(rebuilt.rotation - world.rotation), 1e-14)
        # No relative allowance from a large absolute translation. Angular
        # checks must reject a flip even if the origin agrees exactly.
        big = Socket(1e12, 1)
        self.assertFalse(same_pose(big, Socket(1e12 + .01, 1)))
        self.assertFalse(same_pose(big, Socket(1e12, -1)))

    def test_missing_scaled_nonfinite_and_unrepresentable(self):
        old = ("giver", Socket(1, 1))
        sockets = {"giver": Socket(0, 1), "receiver": Socket(2, -1j)}
        for key in sockets:
            gone = dict(sockets)
            del gone[key]
            self.assertIs(switch(old, gone, [], {}), old)
        for bad in (None, float("inf"), complex(0, float("nan")), 10**1000):
            self.assertIs(switch(old, sockets, [1, bad], {}), old)
        for bad in (Socket(0, -2j), Socket(0, .999), Socket(0, float("nan")),
                    Socket(0, float("inf")), Socket(complex(1, float("nan")), 1),
                    Socket(float("-inf"), 1), Socket(0, 0)):
            for key in sockets:
                self.assertIs(switch(old, {**sockets, key: bad}, [], {}), old)
            prior = ("giver", bad)
            self.assertIs(switch(prior, sockets, [], {}), prior)
        # All inputs finite, but the local offset loses 1 mm, overflows,
        # or the outgoing world composition itself overflows.
        self.assertIs(switch(old, {**sockets, "receiver": Socket(1e18, 1)}, [], {}), old)
        far = {"giver": Socket(1e308, 1), "receiver": Socket(-1e308, 1)}
        self.assertIs(switch(old, far, [], {}), old)
        far_int = {"giver": Socket(10**308, 1), "receiver": Socket(-10**308, 1)}
        self.assertIs(switch(old, far_int, [], {}), old)
        prior = ("giver", Socket(1e308, 1))
        self.assertIs(switch(prior, far, [], {}), prior)

    def test_full_proposal_and_inclusive_gap(self):
        old = ("giver", Socket(0, 1))
        sockets = {"giver": Socket(0, 1), "receiver": Socket(2, -1j)}
        parents = {"mug": "giver", "giver": "tray", "receiver": "tray"}
        self.assertEqual(switch(old, sockets, [5, 3+4j], parents)[0], "receiver")
        self.assertEqual(switch(old, sockets, [], parents)[0], "receiver")
        self.assertIs(switch(old, sockets, [nextafter(5, 6)], parents), old)
        self.assertIs(switch(old, sockets, [], {**parents, "a": "b", "b": "a"}), old)
        self.assertEqual(parents["mug"], "giver")


class CoupledSampleTests(unittest.TestCase):
    def test_visual_release_deadline_cannot_retire_coupled_sole(self):
        visual_ticks = 80 * 60 // 1000
        self.assertEqual(visual_ticks, 4)
        self.assertEqual((FULL - visual_ticks * STEP) * 3, FULL)
        self.assertEqual(Fraction(FULL, STEP * 60), Fraction(1, 10))
        # Exact smoothstep targets provide a separate oracle for this schedule.
        units = [FULL]
        for tick in range(1, 8):
            t = min(1, Fraction(tick, 6))
            target = round(FULL * (1 - t * t * (3 - 2 * t)))
            units.append(limit(units[-1], target))
        self.assertEqual(units[4:], [27912, 16990, 6068, 0])

    def test_interpolated_owner_and_linear_follower(self):
        def socket(t):
            angle = radians(-8 + 16 * t)
            return Socket(0, complex(cos(angle), sin(angle)))

        local = Socket(600, 1)
        a, b = (socket(t).apply(local).origin for t in (0, 1))

        def error(t, stretch=1):
            prop = socket(t).apply(local).origin
            follower = ((1 - t) * a + t * b) * stretch
            return abs(prop - follower)

        self.assertEqual((error(0), error(1)), (0, 0))
        self.assertAlmostEqual(error(.5), 5.839159, places=6)
        taps = [(i + .5) / 16 for i in range(16)]
        self.assertGreater(max(map(error, taps)), 2)
        self.assertLess(min(map(error, taps)), 2)
        # A valid canonical endpoint still fails under a one-sided view edit.
        self.assertGreater(error(0, 1.45), 2)

    def test_hold_moves_with_carrier_and_requires_both_supports(self):
        left, right = -120, 120
        carrier = Socket(800 + 40j, 1j)
        def foot(x):
            return carrier.apply(Socket(x, 1)).origin

        self.assertGreater(abs(foot(left) - left), 5)
        for shift, accepted in ((0, True), (4.99, True), (5, False), (10, False)):
            patches = foot(left), foot(right) + shift
            slide = [abs(foot(x) - y) for x, y in zip((left, right), patches)]
            self.assertEqual(max(slide) < 5, accepted)


class CameraTests(unittest.TestCase):
    def test_fused_hand_blocks_only_terminal_eye_is_exempt(self):
        # Actor, binding generation, surface and primitive in one fused draw.
        eye = (9, 12, 3, 77)
        palm = (9, 12, 3, 85)

        def blocked(key, depth_mm, *, sweep=False):
            return sweep or key != eye or not 999 <= depth_mm <= 1000

        self.assertFalse(blocked(eye, 1000))
        self.assertTrue(blocked(eye, 1000, sweep=True))
        self.assertTrue(blocked(eye, 800))
        self.assertTrue(blocked((9, 13, 3, 77), 1000))
        self.assertTrue(blocked(palm, 800))
        width = Fraction(90, 800) / Fraction(160, 1000)
        self.assertEqual(width, Fraction(45, 64))
        self.assertGreater(width, Fraction(15, 100))  # Full projected height.
        self.assertLess(width / 5, Fraction(15, 100))  # Width alone cannot flag area.

    def test_autonomous_motion_is_time_scaled_and_pre_latch(self):
        # For rotations about a common axis, unit quaternions reduce to a circle.
        def yaw(angle):
            half = radians(angle) / 2
            return complex(cos(half), sin(half))

        def distance(a, b):
            if a == b or a == -b:
                return 0
            q = a.conjugate() * b
            return degrees(2 * atan2(abs(q.imag), abs(q.real)))

        # Intentional 20-degree pan crossing 360, with a constant 5-degree offset.
        previous = yaw(350).conjugate() * yaw(355)
        for hz, allowance in ((30, 4), (60, 2), (120, 1)):
            self.assertEqual(120 * Fraction(1, hz), allowance)
            base = yaw(15 + allowance)
            current = yaw(10).conjugate() * base
            self.assertAlmostEqual(distance(previous, current), allowance)
            self.assertAlmostEqual(distance(previous, -current), allowance)
            self.assertGreater(distance(previous, current * yaw(.01)), allowance)
            latched = base * yaw(3)
            self.assertAlmostEqual(distance(base, latched), 3)
            self.assertGreater(distance(previous, yaw(10).conjugate() * latched), allowance)
        self.assertEqual(distance(previous, previous), 0)
        self.assertGreater(distance(previous, previous * yaw(.01)), 0)


if __name__ == "__main__":
    unittest.main()
