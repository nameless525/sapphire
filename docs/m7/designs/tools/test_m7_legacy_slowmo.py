"""D35/D42 timing model, independent of the VM and physics.

Reference vectors from M6 185b06b4, arena-skirmish with idle inputs and
on_beat every step, issuing the first command at tick 2. Compare the world
delta and post-step SlowMotion state. The model starts immediately before
tick 2 and uses only neutral or stop scales alongside PerfectDodge.
"""
from dataclasses import dataclass
from pathlib import Path
from struct import pack
import sys
import unittest

if __package__:
    from .test_m7_flag_schema import HookFault, QUEUE_LEN, exact, hook_queue
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_flag_schema import HookFault, QUEUE_LEN, exact, hook_queue


def decode(rate, steps):
    return exact(rate, 0, 0xffffffff), exact(steps, 0, 0xffff)


@dataclass
class Clock:
    pending: tuple = None
    rate: int = 1000
    left: int = 0
    refused: int = 0
    drained: tuple = ()  # ordered slow-motion inputs to the command hash

    def canonical(self):
        # G1 SlowMotion::write_canonical. Scale stacks have their own bytes.
        rate, steps = self.pending if self.pending is not None else (0xffffffff, 0xffff)
        return pack("<BIHHQ", self.pending is not None, rate, steps, self.left, self.refused)

    def step(self, *commands, stopped=False, other_slots=0, native=None, prior=0):
        # Prior entries model earlier hooks' marks, with no clock effects.
        # Check the isolated hook before mutating the fixture. Only the later
        # drain can affect the pending request.
        try:
            queued = hook_queue(commands, prior, decode)
        except HookFault:
            queued = ()
        # FixedFirst runs before Resolve, TimeScale and the script drain.
        delta = 0 if stopped else self.rate
        request = native if native is not None else self.pending
        self.pending = None
        if request is not None:
            self.rate, self.left = 1000, 0  # remove any previous entry first
            rate, steps = request
            if steps and other_slots + int(stopped) == 8:
                self.refused += 1
            elif steps:
                self.rate, self.left = rate, steps
        elif self.left and not stopped:
            self.left -= 1
            if not self.left:
                self.rate = 1000

        self.drained += queued
        for rate, steps in queued:
            if 1 <= rate <= 1000 and 1_000_000 % rate == 0:
                self.pending = rate, steps
        return delta


class LegacySlowMotion(unittest.TestCase):
    def test_g1_canonical_pending_and_settlement(self):
        clock = Clock()
        self.assertEqual(clock.canonical(), bytes.fromhex("00 ffffffff ffff 0000 0000000000000000"))
        clock.step((500, 2))
        self.assertEqual(clock.canonical(), bytes.fromhex("01 f4010000 0200 0000 0000000000000000"))
        clock.step((1000, 0))
        self.assertEqual(clock.canonical(), bytes.fromhex("01 e8030000 0000 0200 0000000000000000"))
        self.assertEqual(clock.step((1, 65535)), 500)
        clock.step(other_slots=8)
        self.assertEqual(clock.canonical(), bytes.fromhex("00 ffffffff ffff 0000 0100000000000000"))

    def test_g1_shared_queue_faults_and_earlier_settlement(self):
        for prior in range(QUEUE_LEN + 1):
            slots = QUEUE_LEN - prior
            for rate in (500, 3):
                commands = ((rate, 2),) * slots
                ok = Clock()
                ok.step(*commands, prior=prior)
                self.assertEqual(ok.drained, commands)
                self.assertEqual(ok.pending, (500, 2) if slots and rate == 500 else None)
                # Even an invalid but representable rate takes one slot.
                overflow = commands + ((rate, 2),)
                with self.assertRaises(HookFault) as caught:
                    hook_queue(overflow, prior, decode)
                self.assertEqual(caught.exception.discarded, slots)
                failed = Clock(pending=(250, 1))
                self.assertEqual(failed.step(*overflow, prior=prior), 1000)
                self.assertEqual(failed, Clock(rate=250, left=1))
                self.assertEqual((failed.step(), failed.step()), (250, 1000))
        for bad, discarded in (((False, 2), 3), ((500, "3"), 3), ((1, 65536), 2)):
            with self.assertRaises(HookFault) as caught:
                hook_queue(((500, 2), bad, (1000, 0)), 0, decode)
            self.assertEqual(caught.exception.discarded, discarded)

    def test_hook_and_native_requests_straddle_settlement(self):
        clock = Clock()
        self.assertEqual(clock.step((500, 2)), 1000)
        self.assertEqual((clock.pending, clock.left), ((500, 2), 0))
        self.assertEqual([(clock.step(), clock.left) for _ in range(4)],
                         [(1000, 2), (500, 1), (500, 0), (1000, 0)])
        clock.step((500, 2))
        self.assertEqual(clock.step(native=(125, 1)), 1000)
        self.assertEqual([clock.step(), clock.step()], [125, 1000])

    def test_next_hook_replaces_or_cancels_after_one_old_opening(self):
        for request, second in (((250, 1), 250), ((1000, 0), 1000), ((3, 0), 500)):
            clock = Clock()
            clock.step((500, 2))
            self.assertEqual([clock.step(request), clock.step(), clock.step(), clock.step()],
                             [1000, 500, second, 1000])

    def test_last_valid_wins_including_full_speed(self):
        clock = Clock()
        commands = ((500, 2), (1000, 2), (0, 0), (3, 1), (2000, 1), (2**32 - 1, 0))
        clock.step(*commands)
        self.assertEqual(clock.drained, commands)
        self.assertEqual(clock.pending, (1000, 2))
        self.assertEqual([(clock.step(), clock.left) for _ in range(3)],
                         [(1000, 2), (1000, 1), (1000, 0)])

    def test_binding_fault_discards_even_the_valid_prefix(self):
        for bad in ((-1, 0), (500.5, 1), (2**32, 1), (500, 65536), (500, 1.5),
                    (float("nan"), 1), (500, float("inf")), (False, 0)):
            clock = Clock()
            clock.step((500, 2), bad)
            self.assertEqual(clock, Clock(), bad)
        clock.step((625, 65535))
        clock.step()
        self.assertEqual((clock.left, clock.step()), (65535, 625))

    def test_zero_factor_holds_countdown_but_still_settles_requests(self):
        for followup, left, resumed in (((), 2, 500), (((500, 0),), 0, 1000)):
            clock = Clock()
            clock.step((500, 2))
            self.assertEqual(clock.step(*followup, stopped=True), 0)
            self.assertEqual(clock.left, 2)
            for _ in range(2):
                self.assertEqual((clock.step(stopped=True), clock.left), (0, left))
            self.assertEqual(clock.step(), resumed)

    def test_saturation_consumes_once_and_replacement_reuses_own_slot(self):
        clock = Clock()
        clock.step((500, 2))
        clock.step((200, 1), other_slots=8)
        self.assertEqual((clock.left, clock.refused, clock.pending), (0, 1, (200, 1)))
        self.assertEqual([clock.step(), clock.step(), clock.step()], [1000, 200, 1000])
        clock.step((500, 2))
        clock.step((250, 1))
        self.assertEqual([clock.step(other_slots=7), clock.step()], [500, 250])
        self.assertEqual(clock.refused, 1)


if __name__ == "__main__":
    unittest.main()
