"""Q3 / AK3 transition ownership with a moving pin and one Q12 oscillator.

Exact two-tick cubic fixture for the ownership test. This does not approximate
or qualify either production decay curve.
"""
from dataclasses import dataclass, replace
from fractions import Fraction as F
import unittest


@dataclass(frozen=True)
class Blend:
    serial: int
    origin: F
    speed: F
    target: F
    age: int = 0

    def sample(self):
        x = min(F(self.age, 2), 1)
        residual = 1 - 3*x*x + 2*x*x*x
        derivative = 3*x*(x-1)
        delta = self.origin + self.age*self.speed - self.target
        return (self.target + residual*delta, residual*self.speed + derivative*delta)


@dataclass(frozen=True)
class Group:
    tick: int = 0
    blend: Blend = Blend(1, F(40), F(1), F(0))
    solved: F = F(22)
    reaction: int = 9
    phase: F = F(0)
    pending_inhale: tuple = ()
    modulation: F = F(0)


def advance(g, voice=7):
    """Tempo hold. The contact, decay and breath still have an owed tick."""
    n = g.tick + 1
    serial, target = (2, 1) if n == 1 else (3, 20)
    blend = g.blend
    if serial != blend.serial:
        blend = Blend(serial, *blend.sample(), F(target))
    blend = replace(blend, age=blend.age+1)
    # 0.5 Hz at 60 Hz. The voice start at step 12 of tick 1 arrives after step 3.
    phase = g.phase + F(1, 120)
    amplitude = g.pending_inhale[1] if g.pending_inhale[:1] == (voice,) else F(0)
    pending = (voice, F(1, 4)) if n == 1 else ()
    grip = F(22 + n)
    return Group(n, blend, grip, g.reaction-1, phase, pending, amplitude)


class Player:
    def __init__(self):
        self.group = Group()
        self.view_history = 1
        self.cues = []

    def pump(self, owed, cut=False, silent=False):
        if cut:
            self.view_history = None
        for _ in range(owed):
            self.group = advance(self.group)
            if self.group.tick == 2 and not silent:  # unrelated authored one-shot
                self.cues.append(self.group.tick)
        return self.group

    def seek(self, checkpoint, destination):
        self.group = checkpoint
        return self.pump(destination-checkpoint.tick, cut=True, silent=True)


class TransitionOwner(unittest.TestCase):
    def test_halfway_residual_only_once(self):
        g = advance(Group())
        value, speed = g.blend.sample()
        self.assertEqual((value, speed), (21, F(-59, 2)))
        self.assertEqual(value - g.blend.target, 20)
        stacked = replace(g.blend, target=value)
        self.assertEqual(stacked.sample()[0] - g.blend.target, 30)

    def test_interrupt_uses_live_base_and_derivative_before_contact(self):
        g = advance(Group())
        h = advance(g)
        self.assertEqual((h.blend.origin, h.blend.speed), (21, F(-59, 2)))
        self.assertEqual(h.blend.sample()[0], F(23, 4))
        self.assertEqual((g.solved, h.solved), (23, 24))
        for wrong in (replace(h.blend, origin=g.solved), replace(h.blend, speed=0)):
            self.assertNotEqual(wrong.sample(), h.blend.sample())

    def test_view_cut_redraw_reverse_seek_and_resume(self):
        control = Player()
        trace = [control.group] + [control.pump(1) for _ in range(5)]
        edited = Player()
        self.assertEqual(edited.pump(1), trace[1])
        self.assertEqual(edited.pump(0, cut=True), trace[1])
        self.assertIsNone(edited.view_history)
        for _ in range(16):
            self.assertEqual(edited.pump(0), trace[1])
        self.assertEqual(edited.pump(1), trace[2])
        self.assertEqual(edited.pump(3), trace[5])
        self.assertEqual(edited.seek(trace[1], 2), trace[2])
        self.assertEqual(edited.pump(3), trace[5])
        self.assertEqual(edited.cues, [2])
        self.assertEqual(edited.cues, control.cues)

    def test_inhale_reads_a_single_phase_and_checks_the_voice(self):
        g = advance(Group())
        self.assertEqual((g.phase, g.modulation), (F(1, 120), 0))
        h = advance(g)
        self.assertEqual((h.phase, h.modulation), (F(2, 120), F(1, 4)))
        # Three disjoint amplitudes sample the same rising linear curve.
        def read(sample, gain):
            return sample.phase * (1 + sample.modulation) * gain

        chest, detail, face = (read(h, gain) for gain in (1, 2, 3))
        self.assertEqual((chest, detail, face), (F(1, 48), F(1, 24), F(1, 16)))
        self.assertNotEqual(read(advance(h), 3), face)
        self.assertEqual(advance(g, voice=8).modulation, 0)
        self.assertEqual(advance(h).modulation, 0)
        self.assertEqual(Player().pump(4).phase, F(4, 120))


if __name__ == "__main__":
    unittest.main()
