"""PX1/CB4 direction and release vectors. A 1-D wall fixture, not an engine run."""

from dataclasses import dataclass, replace
from math import copysign, floor, isfinite
from struct import pack
import unittest

if __package__:
    from . import m7_api
    from .test_m7_handoff import read_actions, short_root
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api
    from test_m7_handoff import read_actions, short_root


LOCK_ON, TOUCH = 1 << 6, 1 << 8
OWNER = (17, 6, 2, 81, 12)  # run, epoch, slot, actor, generation
ROSTER = {81: (12, 2), 90: (1, 0)}


def capture(level, buttons=0, forward=0):
    if not isfinite(level):
        raise ValueError("invalid axis")
    lean = int(copysign(floor(min(abs(level), 1) * 127 + .5), level))
    if not (lean or buttons or forward):
        return b"\0"
    return pack("<BIIBBHbbb", 1, 81, 12, 2, 0, buttons, 0, forward, lean)


def sample(actions):
    for actor, _, _, _, buttons, _, z, lean in read_actions(actions, ROSTER):
        if actor == OWNER[3]:
            return buttons, z, lean
    return 0, 0, 0  # explicit presence, primary omitted


@dataclass
class Viewer:
    owner: tuple = OWNER
    released: tuple = ()
    focus: tuple = ()
    first_person: bool = False

    def release(self, batch):
        binding, actions = batch[-1]
        self.released = ()
        if self.owner and binding == self.owner:
            self.released = binding, sample(actions)[2]

    def lean_q8(self):
        if self.released and self.owner == self.released[0]:
            return self.released[1]
        self.released = ()
        return None

    def frame(self, candidates, cycle=False, zone=None):
        visible = sorted((-score, key, zones) for key, score, zones, grant in candidates
                         if grant)
        if not visible:
            self.focus = ()
            return
        keys = [key for _, key, _ in visible]
        current = self.focus[0] if self.focus else None
        index = (keys.index(current) + cycle) % len(keys) if current in keys else 0
        _, key, allowed = visible[index]
        self.focus = key, zone if zone in allowed else None


@dataclass(frozen=True)
class Gameplay:
    remainder: int = 0
    raw: int = 0
    target: int = 0
    warp: int = 0
    head_mm: float = 0

    def step(self, actions, rate=20, warp_open=False):
        buttons, z, lean = sample(actions)
        carry, remainder = divmod(self.remainder + rate, 20)
        state = replace(self, remainder=remainder, raw=lean)
        if not carry:
            return state
        # M6 default_targeting.ron. Actor 3 is 6 m ahead, 5 is 1 m right.
        # Both are in range, SoftLock is on, facing +Z, stick forward or idle.
        if buttons & TOUCH:
            aim, distance, reach, keep = (.3 if z else .15), 1.5, 14, .15
        else:
            aim, distance, reach, keep = (1.6 if z else .5), 1, 12, .12
        ahead = aim + distance * (1 - 6 / reach) + keep * (self.target == 3)
        side = .5 * aim + distance * (1 - 1 / reach) + keep * (self.target == 5)
        target = 3 if ahead >= side else 5
        # A plane 300 mm to the right stops the 180 mm sphere at +120 mm.
        head = min(380 * lean / 127, 300 - 180)
        return replace(state, target=target, warp=self.warp if warp_open else target, head_mm=head)

    def digest(self):
        # Fixture digest over the exact model fields, not CHECKSUM_LAYOUT 12.
        return short_root(pack("<BbIId", self.remainder, self.raw, self.target, self.warp, self.head_mm))


class LeanFocusTests(unittest.TestCase):
    def test_read_and_framing_have_no_sim_grant_or_subscription(self):
        getter = "Stage.input.lean_q8"
        calls = [getter] + ["Stage.camera." + verb for verb in (
            "set_lock_on", "cycle_lock_target", "lock_sub_zone", "set_perspective")]
        grants = m7_api.estimate_grants(calls, "stage")
        self.assertEqual(grants["namespace_mask"], "0x00000006")
        self.assertEqual(grants["subscriptions"], [])
        self.assertRaises(ValueError, m7_api.estimate_grants, [getter], "sim")
        self.assertRaises(ValueError, m7_api.estimate_grants, ["Stage.input.set_lean_q8"], "stage")
        self.assertIn("lean_q8() -> number?", next(m7_api.search(getter))["description"])

    def test_axis_and_last_released_owner(self):
        view = Viewer()
        self.assertIsNone(view.lean_q8())
        for n in range(-127, 128):
            self.assertEqual(sample(capture(n / 127))[2], n)
        self.assertEqual([sample(capture(x))[2] for x in (-2, -.5, .5, 2)], [-127, -64, 64, 127])
        self.assertRaises(ValueError, sample, capture(-1)[:-1] + b"\x80")
        self.assertRaises(ValueError, sample, b"")
        self.assertRaises(ValueError, capture, float("nan"))
        batch = [(OWNER, capture(1)), (OWNER, capture(-.5))]
        view.release(batch)
        self.assertEqual(view.lean_q8(), -64)
        Gameplay().step(capture(.5))  # speculative, no release
        self.assertEqual(view.lean_q8(), -64)
        other = pack("<BIIBBHbbb", 1, 90, 1, 0, 0, 0, 0, 0, 127)
        for omitted in (capture(0), other):
            view.release([(OWNER, omitted)])
            self.assertEqual(view.lean_q8(), 0)
        for invalid in [()] + [OWNER[:i] + (v+1,) + OWNER[i+1:] for i, v in enumerate(OWNER)]:
            view.release(batch)
            view.owner = invalid
            self.assertIsNone(view.lean_q8())
            view.release(batch)
            view.owner = OWNER
            self.assertIsNone(view.lean_q8())  # old grant cannot revive the sample

    def test_revocation_on_redraw(self):
        view = Viewer()
        view.frame([(3, 1, ("arm",), True)], zone="arm")
        self.assertEqual(view.focus, (3, "arm"))
        view.frame([(3, 1, (), True)], zone="arm")
        self.assertEqual(view.focus, (3, None))
        view.frame([(3, 1, ("arm",), False)], zone="arm")
        self.assertFalse(view.focus)

    def test_headless_and_scripted_frames(self):
        visible = [(3, 1, ("arm",), True), (5, 3, (), True)]
        # 19 no-carry controls at 1/20, a pad carry, then a switch inside a warp.
        reports = [(1, TOUCH | 1, 0, 1, False)] * 19 + [
            (-1, 0, 127, 1, False), (1, TOUCH, 127, 20, True), (0, 0, 0, 20, False)]

        def run(candidates):
            state, view = Gameplay(), Viewer()
            trace, frames = [], []
            for level, buttons, z, rate, warp_open in reports:
                if candidates:
                    view.first_person = not view.first_person
                    view.frame(candidates, cycle=True, zone="arm")
                data = capture(level, buttons, z)
                state = state.step(data, rate, warp_open)
                trace.append((data, state, state.digest()))
                if candidates:
                    view.release([(OWNER, data)])
                    frames.append((view.focus, view.first_person, view.lean_q8()))
            return trace, frames

        headless, _ = run([])
        scripted, frames = run(visible)
        self.assertEqual(scripted, headless)
        self.assertEqual(run([(7, 99, ("head",), False)] + visible[::-1]), (scripted, frames))
        self.assertEqual(frames[:2], [((5, None), True, 127), ((3, "arm"), False, 127)])
        self.assertEqual(headless[18][1], Gameplay(19, 127))
        self.assertEqual([state for _, state, _ in headless[19:]], [
            Gameplay(0, -127, 3, 3, -380), Gameplay(0, 127, 5, 3, 120), Gameplay(0, 0, 5, 5, 0)])
        self.assertFalse(any(sample(data)[0] & LOCK_ON for data, _, _ in scripted))
        checkpoint = headless[18][1]
        self.assertEqual(checkpoint.step(capture(0), 1).head_mm, 0)
        self.assertNotEqual(checkpoint.step(capture(1), 1), headless[19][1])
        state = checkpoint
        for (data, expected, digest), (_, _, _, rate, warp_open) in zip(headless[19:], reports[19:]):
            state = state.step(data, rate, warp_open)
            self.assertEqual((state, state.digest()), (expected, digest))


if __name__ == "__main__":
    unittest.main()
