"""D38. Planar prescribed saddle on the exact D8 carrier schedule.

Motion increments are certified inputs from this released control. No future
mount pose, physics query, render interpolation or IK result supplies them.
"""
from cmath import rect
from copy import deepcopy
from dataclasses import dataclass
from fractions import Fraction
from math import radians
from pathlib import Path
import sys
import unittest

if __package__:
    from . import test_m7_editor as editor
    from .test_m7_carrier import BUS, D, Frame, Placement, bus
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_editor as editor
    from test_m7_carrier import BUS, D, Frame, Placement, bus


HALF = Fraction(1, 2)
FOOT = .23 - .69j
HAND = .42 + .22j


@dataclass(frozen=True)
class Motion:
    travel: int = 1  # Units of the D8 bus fixture
    rise: int = 20   # Millimetres of saddle motion relative to the mount
    bank: int = 0    # Signed degrees in the local frame
    slip: int = 0    # Independently moving loaded stirrup, unsupported here


@dataclass(frozen=True)
class Path:
    receipt: int
    root: int
    height: int
    bank: int
    motion: Motion

    def sample(self, receipt, u):
        if (type(receipt) is not int or receipt != self.receipt
                or type(u) not in (Fraction, int) or not 0 <= u <= 1):
            raise ValueError("outside released path")
        root = bus(self.root + u*self.motion.travel)
        up = (self.height + u*self.motion.rise) / 1000
        angle = radians(self.bank + u*self.motion.bank)
        saddle = Frame(root.place(1j*float(up)), root.rotation * rect(1, angle))
        # One separately moving bit ring in this planar rig.
        bit = root.place(1 + 1j*float(2*up))
        return saddle, bit


def seat(saddle, index):
    return Frame(saddle.place(-.6*index), saddle.rotation)


class Stage:
    def __init__(self, riders=1):
        self.mount = Placement()
        self.riders = [Placement() for _ in range(riders)]
        self.path = Path(0, 0, 0, 0, Motion(0, 0))
        self.order = []

    def advance(self, receipt, mount_q, rates, motion=Motion(), *, held=False, carry=True,
                cuts=(), loads=(), validate=lambda i, u, frame: None):
        if (type(receipt) is not int or receipt != self.path.receipt + 1
                or len(rates) != len(self.riders)):
            raise ValueError("incomplete release")
        # Private model copies. The production writer must reserve staging.
        mount, riders = deepcopy((self.mount, self.riders))
        first = len(mount.solves)
        p = self.path
        root = p.root + p.motion.travel
        height = p.height + p.motion.rise
        bank = p.bank + p.motion.bank
        if held or not carry:
            motion = Motion(0, 0)
        mount.release(mount_q, lambda u: bus(root + u*motion.travel), carry=carry, held=held)
        new_mount = mount.solves[first:]
        if not new_mount:
            motion = Motion(motion.travel, 0)
        if motion.slip:
            raise ValueError("incompatible loaded stirrup")
        path = Path(receipt, root, height, bank, motion)
        actions = [(u, -1, None) for _, u, _, _ in new_mount]
        for i, owner in enumerate(riders):
            start = len(owner.solves)
            # Collect exact fractions and binding decisions without evaluating
            # the socket. The owner clock is independent of support motion.
            owner.release(rates[i], lambda u: Frame(0j, 1), carry=carry, held=held,
                          cuts=cuts[i] if cuts else (), loads=loads[i] if loads else ())
            for j in range(start, len(owner.solves)):
                actions.append((owner.solves[j][1], i, j))
        events = []
        previous = None
        shared = rider_uses = 0
        # Merge ordered requests. A mount tick wins only at an exact tie.
        for u, i, j in sorted(actions):
            if u != previous:
                saddle, _ = path.sample(receipt, u)
                previous = u
                shared += 1
            if i >= 0:
                owner = riders[i]
                frame = seat(saddle, i)
                validate(i, u, frame)
                k, _, _, reset = owner.solves[j]
                owner.solves[j] = k, u, frame, reset
                rider_uses += 1
            events.append((u, i))
        # This fixture admits only continuous linear local laws with fixed
        # stirrups. Check the display tail even if no rider boundary was owed.
        if previous != 1:
            path.sample(receipt, 1)
        self.mount, self.riders, self.path = mount, riders, path
        self.order.extend(events)
        return len(new_mount), rider_uses, shared

    def read(self, receipt, u, i=0):
        saddle, bit = self.path.sample(receipt, u)
        owner = self.riders[i]
        if owner.pending or u < owner.visible_from:
            return None
        frame = seat(saddle, i)
        return frame.origin, frame.place(FOOT), frame.place(HAND), bit


class SaddlePath(unittest.TestCase):
    def test_fast_rider_and_passenger_share_path_without_a_future_solve(self):
        stage = Stage(2)
        self.assertEqual(stage.advance(1, 256, (512, 512)), (1, 4, 2))
        self.assertEqual(stage.order, [(HALF, 0), (HALF, 1), (1, -1), (1, 0), (1, 1)])
        for i, rider in enumerate(stage.riders):
            for _, u, frame, _ in rider.solves:
                self.assertAlmostEqual(bus(u).local(frame.origin), -.6*i + .02j*float(u))
                self.assertEqual(stage.read(1, u, i)[0], frame.origin)
        first = stage.riders[0].solves[0][2]
        self.assertAlmostEqual(1000*abs(bus(HALF).place(.02j)-first.origin), 10)
        for receipt, u in ((2, 0), (1, Fraction(5, 4)), (0, 1), (1, .5)):
            self.assertRaises(ValueError, stage.read, receipt, u)
        # Staggered phases give three distinct owner times.
        stage = Stage(2)
        stage.mount.now = 125
        stage.riders[1].now = 250
        self.assertEqual(stage.advance(1, 256, (256, 256)), (1, 2, 3))

    def test_empty_rider_intervals_follow_rise_bank_and_hand_to_bit(self):
        stage = Stage()
        for receipt, rise in enumerate((20, -20, 20, -20), 1):
            stage.advance(receipt, 256, (64,), Motion(bank=15, rise=rise))
            before = tuple(stage.order)
            for u in (0, Fraction(1, 4), HALF, 1, HALF):
                pelvis, foot, hand, bit = stage.read(receipt, u)
                time = receipt-1 + u
                root = bus(time)
                angle = rect(1, radians(15*time))
                height = float((u if rise > 0 else 1-u)/50)
                self.assertAlmostEqual(root.local(pelvis), height*1j)
                self.assertAlmostEqual(root.local(foot), height*1j + FOOT*angle)
                self.assertAlmostEqual(root.local(hand), height*1j + HAND*angle)
                self.assertAlmostEqual(root.local(bit), 1 + 2j*height)
            self.assertEqual(tuple(stage.order), before)
            self.assertEqual(len(stage.riders[0].solves), int(receipt == 4))
        self.assertEqual(len(stage.mount.solves), 4)

    def test_clock_pause_physical_hold_no_carry_and_thaw(self):
        stage = Stage()
        stage.advance(1, 256, (0,))
        fixed = stage.read(1, 1)
        self.assertAlmostEqual(fixed[0], bus(1).place(.02j))
        stage.advance(2, 0, (512,), held=True, loads=(((1, 3), (2, 4)),))
        stage.advance(3, 512, (512,), carry=False)
        self.assertEqual(stage.read(3, HALF), fixed)
        self.assertEqual((stage.mount.now, stage.riders[0].now), (1000, 2000))
        self.assertEqual(stage.riders[0].loads, [])
        for _, _, placement, _ in stage.riders[0].solves:
            self.assertEqual(placement.origin, fixed[0])
        stage.advance(4, 64, (256,), loads=(((3, 9),),))
        self.assertEqual(stage.riders[0].loads, [9])
        self.assertAlmostEqual(stage.read(4, 1)[0], bus(2).place(.02j))
        self.assertEqual(len(stage.mount.solves), 1)

    def test_passenger_hold_closes_over_exempt_mount_and_driver(self):
        stage = Stage(2)
        stage.advance(1, 256, (256, 64), Motion(bank=30))
        frozen = tuple(stage.read(1, 1, i) for i in range(2))
        stage.advance(2, 256, (512, 0), Motion(2, 15, 30), held=True,
                      loads=(((2, 9), (3, 10)), ((1, 3),)))
        self.assertEqual((stage.mount.now, *(o.now for o in stage.riders)), (2000, 3000, 250))
        self.assertEqual(tuple(stage.read(2, HALF, i) for i in range(2)), frozen)
        self.assertFalse(any(o.loads for o in stage.riders))
        stage.advance(3, 256, (256, 192), Motion(rise=-20, bank=-30))
        self.assertEqual(tuple(stage.read(3, 0, i) for i in range(2)), frozen)
        self.assertAlmostEqual(stage.read(3, 1)[0], bus(2).origin)
        self.assertEqual(len(stage.riders[1].solves), 1)

    def test_banked_first_person_grip_uses_the_same_world_projection(self):
        stage = Stage()
        stage.advance(1, 256, (64,), Motion(bank=25))
        view = editor.ContactDepth()
        view.setUp()
        # Overlapping plane patches along one eye ray through the grip.
        # A rein passes 25 mm in front of the hand at this sample.
        for u, event in ((HALF, "mount"), (1, "cancel")):
            pelvis, _, hand, _ = stage.read(1, u)
            eye = pelvis + .65j
            distance = abs(hand - eye)
            planes = (("hand", distance, 0.), ("rein", distance-.025, 0.))
            upper, yaw, _ = view.frame(event, proof=True, late=3)
            self.assertFalse(upper)
            self.assertEqual(view.draw(planes, 0, yaw)[0], "rein")
            self.assertEqual(view.draw(planes, 0, yaw, ("hand",))[0], "hand")
        self.assertFalse(stage.riders[0].solves)

    def test_cut_at_crossing_detach_and_rebind_do_not_revive_the_old_seat(self):
        stage = Stage(2)
        cuts = (((HALF, ()), (1, (BUS, BUS))), ())
        loads = (((1, 1), (2, 2, 1), (2, 3, 2)), ((1, 4),))
        stage.advance(1, 256, (512, 256), cuts=cuts, loads=loads)
        self.assertIsNone(stage.read(1, HALF))
        self.assertIsNotNone(stage.read(1, 1))
        self.assertIsNotNone(stage.read(1, HALF, 1))
        self.assertEqual([p.loads for p in stage.riders], [[3], [4]])
        stage.advance(2, 256, (0, 64), carry=False, cuts=(((1, ()),), ()))
        self.assertIsNone(stage.read(2, 1))

    def test_cut_after_an_earlier_crossing_that_rounds_to_one(self):
        stage = Stage()
        stage.riders[0].low = 1000
        earlier = 1-Fraction(1, D)
        self.assertEqual(float(earlier), 1.)
        result = stage.advance(1, 256, (256,), cuts=(((1, ()),),), loads=(((1, 8),),))
        self.assertEqual(result, (1, 1, 2))
        self.assertEqual(stage.order, [(earlier, 0), (1, -1)])
        self.assertEqual(stage.riders[0].loads, [8])
        self.assertIsNone(stage.read(1, 1))

    def test_moving_stirrup_and_last_passenger_veto_leave_no_prefix(self):
        stage = Stage(2)
        def veto(i, u, frame):
            if i == 1 and u == 1:
                raise ValueError("late passenger veto")
        for option in (dict(validate=veto), dict(motion=Motion(slip=8))):
            with self.assertRaises(ValueError):
                stage.advance(1, 256, (512, 256), loads=(((1, 7),), ()), **option)
            self.assertEqual((stage.mount.now, stage.path.receipt, stage.order), (0, 0, []))
            self.assertTrue(all(not p.solves and not p.loads for p in stage.riders))
        stage.advance(1, 256, (512, 256), loads=(((1, 7),), ()))
        self.assertEqual(stage.riders[0].loads, [7])


if __name__ == "__main__":
    unittest.main()
