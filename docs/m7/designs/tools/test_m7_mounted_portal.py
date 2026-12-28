"""CR2 and BS3. A rigid crossing followed by forced loss of the saddle.

One directed pair, one driver and an optional passenger. The sweep verdicts
are inputs. Exercise ownership and frame changes, without a physics engine.
"""
from dataclasses import dataclass, replace
from fractions import Fraction
from itertools import permutations, product
import struct
import unittest


CONT_FIELDS = (
    ("rel_p0_q12", "3i"), ("rel_p1_q12", "3i"), ("vel_q12", "3i"), ("safe_pt_q12", "3i"),
    ("pinned_plane_q12", "4i"), ("src_realm_plane_gen", "Q"), ("rem_end_fine", "3h"),
    ("body_slot", "H"), ("proj_gen", "I"), ("portal_pair_id", "I"), ("deadline_tick", "I"),
    ("body_and_d42_flags", "I"))
CONT = struct.Struct("<" + "".join(code for _, code in CONT_FIELDS))
# Low bit first.
CONT_FLAGS = (("reserved", 10), ("d42_phase", 8), ("d42_ttl", 6), ("d42_owed", 2),
              ("so3_valid", 1), ("hit_side", 1), ("transits", 3), ("consumed_force", 1))


def park(p0, p1, fine, plane, *, body_slot=0, **flags):
    """One D28 PortalCont96 record. The crossing time is not stored."""
    flags = {"so3_valid": 1, **flags}
    word = shift = 0
    for name, bits in CONT_FLAGS:
        value = flags.pop(name, 0)
        if not 0 <= value < 1 << bits:
            raise ValueError(name)
        word |= value << shift
        shift += bits
    if flags:
        raise ValueError("flag")
    return CONT.pack(*p0, *p1, 0, 0, 0, *p0, *plane, 7, *fine, body_slot, 1, 2, 3, word)


def resume(raw):
    values = iter(CONT.unpack(raw))
    row = {}
    for name, code in CONT_FIELDS:
        n = int(code[:-1] or 1)
        row[name] = tuple(next(values) for _ in range(n)) if n > 1 else next(values)
    word = row["body_and_d42_flags"]
    for name, bits in CONT_FLAGS:
        row[name] = word & ((1 << bits) - 1)
        word >>= bits
    if row["reserved"] or not row["so3_valid"] or any(abs(f) > 937 for f in row["rem_end_fine"]):
        raise ValueError("record")
    return row


def transit_time(row, start_fine):
    """Exact t = d(P0) / (d(P0) - d(E)). The start residuals stay in the projectile row."""
    *normal, offset = row["pinned_plane_q12"]

    def distance(point, fine):
        return (sum(n * (1875 * x + f) for n, x, f in zip(normal, point, fine))
                - 1875 * 4096 * offset)

    d0 = distance(row["rel_p0_q12"], start_fine)
    d1 = distance(row["rel_p1_q12"], row["rem_end_fine"])
    if d0 - d1 <= 0 or not 0 <= d0 <= d0 - d1:
        raise ValueError("no crossing")
    return Fraction(d0, d0 - d1)


def add(a, b):
    return tuple(x+y for x, y in zip(a, b))


def cross(a, b):
    x, y, z = a
    i, j, k = b
    return y*k-z*j, z*i-x*k, x*j-y*i


@dataclass(frozen=True)
class Exit:
    axes: tuple
    signs: tuple
    translation: tuple = (100, -30, 2)

    def vector(self, v):
        return tuple(s*v[i] for s, i in zip(self.signs, self.axes))

    def point(self, p):
        return add(self.translation, self.vector(p))

    def proper(self):
        return (tuple(sorted(self.axes)) == (0, 1, 2)
                and len(self.signs) == 3 and all(abs(s) == 1 for s in self.signs)
                and cross(self.vector((1, 0, 0)), self.vector((0, 1, 0)))
                == self.vector((0, 0, 1)))


def rotations():
    """All 24 proper signed axis permutations. Includes changes of up."""
    for axes in permutations(range(3)):
        for signs in product((-1, 1), repeat=3):
            r = Exit(axes, signs)
            if r.proper():
                yield r


@dataclass(frozen=True)
class Rider:
    actor: tuple
    seat: int
    link_birth: int
    recovery: int
    arm: tuple  # World offset at release, before the protected sweep.
    safe: tuple  # Separately reserved recovery endpoint.


@dataclass(frozen=True)
class Party:
    mount: tuple
    support: int
    center: tuple
    linear: tuple
    angular: tuple
    riders: tuple
    realm: int = 1
    held: bool = False
    keys: int = 1
    disarmed: tuple = ()


DRIVER = Rider((5, 1), 1, 13, 88, (2, 0, 0), (10, 9, 8))
PASSENGER = Rider((8, 3), 2, 17, 90, (0, 1, -1), (10, 7, 5))
SOURCE = Party((1, 2), 3, (7, 9, 8), (12, 0, 0), (0, 0, 3), (DRIVER, PASSENGER))


def commit(current, prepared, exit_frame, destinations):
    """One prepared root transaction. Each target lease certifies a full sweep."""
    if (current != prepared or current.held or current.realm != 1 or current.keys < 1
            or not exit_frame.proper()):
        return current
    staged = []
    for row in current.riders:
        lease = destinations.get((exit_frame, row.actor, row.seat, row.link_birth, row.recovery))
        if lease is None:
            return current
        staged.append(replace(row, arm=exit_frame.vector(row.arm),
                              safe=exit_frame.point(row.safe), recovery=lease))
    if len({r.recovery for r in staged}) != len(staged):
        return current
    return replace(current, realm=2, keys=current.keys-1, support=current.support+1,
                   center=exit_frame.point(current.center), linear=exit_frame.vector(current.linear),
                   angular=exit_frame.vector(current.angular), riders=tuple(staged),
                   disarmed=(current.mount, *(r.actor for r in staged)))


def detach(party, actor, link_birth):
    for row in party.riders:
        if row.actor == actor and row.link_birth == link_birth:
            launch = add(party.linear, cross(party.angular, row.arm))
            return (replace(party, riders=tuple(r for r in party.riders if r != row)),
                    (party.realm, row.safe, launch, actor in party.disarmed))
    return party, None


class MountedPortal(unittest.TestCase):
    def reservations(self, frame):
        return {(frame, r.actor, r.seat, r.link_birth, r.recovery): 500+i
                for i, r in enumerate(SOURCE.riders)}

    def setUp(self):
        self.turn = Exit((1, 0, 2), (-1, 1, 1))
        self.leases = self.reservations(self.turn)

    def test_cross_then_release_matches_rotated_source_point_velocity(self):
        # Integer fixture. Source releases at the seat, then moves to the safe
        # endpoint. A 3 m recovery offset cannot replace the 2 m seat arm.
        outputs = ((12, 6, 0), (9, 0, 0))
        self.assertEqual(len(list(rotations())), 24)
        for frame in rotations():
            leases = self.reservations(frame)
            destination = commit(SOURCE, SOURCE, frame, leases)
            self.assertEqual((destination.realm, destination.keys), (2, 0))
            self.assertEqual(commit(destination, SOURCE, frame, leases), destination)
            self.assertEqual(tuple(r.recovery for r in destination.riders), (500, 501))
            for row, expected in zip(SOURCE.riders, outputs):
                after, free = detach(destination, row.actor, row.link_birth)
                self.assertEqual(free, (2, frame.point(row.safe), frame.vector(expected), True))
                self.assertEqual(detach(after, row.actor, row.link_birth), (after, None))
        landed = commit(SOURCE, SOURCE, self.turn, self.leases)
        self.assertEqual(detach(landed, DRIVER.actor, 13)[1], (2, (91, -20, 10), (-6, 12, 0), True))

    def test_reseating_or_held_passenger_invalidates_preparation(self):
        for changed in (replace(PASSENGER, link_birth=18), replace(PASSENGER, recovery=91),
                        replace(PASSENGER, actor=(8, 4)), replace(PASSENGER, seat=3)):
            current = replace(SOURCE, riders=(DRIVER, changed))
            self.assertIs(commit(current, SOURCE, self.turn, self.leases), current)
            self.assertIs(commit(current, current, self.turn, self.leases), current)
        for current in (replace(SOURCE, riders=(DRIVER,)), replace(SOURCE, support=4),
                        replace(SOURCE, held=True), replace(SOURCE, keys=0)):
            self.assertIs(commit(current, SOURCE, self.turn, self.leases), current)
        held = replace(SOURCE, held=True)
        self.assertIs(commit(held, held, self.turn, self.leases), held)

    def test_mirror_reverses_spin_on_the_vector_path(self):
        mirror = Exit((0, 1, 2), (-1, 1, 1))
        wrong = add(mirror.vector(SOURCE.linear),
                    cross(mirror.vector(SOURCE.angular), mirror.vector(DRIVER.arm)))
        self.assertEqual(wrong, (-12, -6, 0))
        self.assertEqual(mirror.vector((12, 6, 0)), (-12, 6, 0))
        # Audit-xpillar-world P0-04: ALL 24 improper mirror permutations (det(R) == -1) are rejected.
        improper = [Exit(axes, signs) for axes in permutations(range(3))
                    for signs in product((-1, 1), repeat=3) if not Exit(axes, signs).proper()]
        self.assertEqual(len(improper), 24)
        for frame in improper:
            self.assertIs(commit(SOURCE, SOURCE, frame, self.reservations(frame)), SOURCE)

    def test_portal_cont96_layout_and_exact_transit_time(self):
        # An i16 Q12 offset overflows at 8 m. i32 Q12 covers +-524,288 m.
        self.assertLess(32767 / 4096, 8)
        self.assertGreater(((1 << 31) - 1) / 4096, 500_000)
        self.assertEqual((CONT.size, CONT.size % 8), (96, 0))
        offsets = {}
        cursor = 0
        for name, code in CONT_FIELDS:
            width = struct.calcsize("<" + code)
            self.assertEqual(cursor % (width // int(code[:-1] or 1)), 0)
            offsets[name] = cursor
            cursor += width
        self.assertEqual(offsets, {
            "rel_p0_q12": 0, "rel_p1_q12": 12, "vel_q12": 24, "safe_pt_q12": 36,
            "pinned_plane_q12": 48, "src_realm_plane_gen": 64, "rem_end_fine": 72,
            "body_slot": 78, "proj_gen": 80, "portal_pair_id": 84, "deadline_tick": 88,
            "body_and_d42_flags": 92})
        self.assertEqual(sum(bits for _, bits in CONT_FLAGS), 32)
        # Host bank pool of 32 mobile and 128 Desktop records.
        self.assertEqual((32 * CONT.size, 128 * CONT.size), (3072, 12288))

        start, end = (8 * 4096 + 5, -4096, 3), (-24 * 4096, 512, 99)
        plane = (4096, 0, 0, 2 * 4096)
        times = set()
        for fine in ((-937, 0, 937), (0, 937, -937), (937, -937, 0)):
            record = park(start, end, fine, plane, body_slot=1535)
            row = resume(record)
            self.assertEqual((row["rem_end_fine"], row["body_slot"]), (fine, 1535))
            t = transit_time(row, (0, 0, 0))
            # The same crossing in unreduced rational metres.
            unit = 4096 * 1875
            p0, p1 = Fraction(start[0], 4096), Fraction(1875 * end[0] + fine[0], unit)
            self.assertEqual(t, (p0 - 2) / (p0 - p1))
            self.assertEqual(p0 + t * (p1 - p0), 2)
            times.add(t)
        # Each residual changes the time, so the endpoint alone cannot give it.
        self.assertEqual(len(times), 3)
        # A crossing at 1/3 of the tick, continued behind the exit, ends where
        # the unsplit motion ends in the exit frame.
        a, b = (3 * 4096, 0, 0), (0, 3 * 4096, 9)
        t = transit_time(resume(park(a, b, (0, 0, 0), plane)), (0, 0, 0))
        self.assertEqual(t, Fraction(1, 3))
        motion = tuple(y - x for x, y in zip(a, b))
        hit = add(a, tuple(t * m for m in motion))
        rest = self.turn.vector(tuple((1 - t) * m for m in motion))
        self.assertEqual(add(self.turn.point(hit), rest), self.turn.point(b))
        # Largest inputs of the i128 comparison.
        top = 3 * 4096 * (1875 * (1 << 31) + 937) + 1875 * 4096 * (1 << 31)
        self.assertLess(top.bit_length(), 57)
        self.assertLess((top * 2 * top).bit_length(), 127)

        for bad in (dict(so3_valid=0), dict(reserved=1)):
            with self.assertRaises(ValueError):
                resume(park(start, end, (0, 0, 0), plane, **bad))
        for bad in ((938, 0, 0), (0, -938, 0)):
            with self.assertRaises(ValueError):
                resume(park(start, end, bad, plane))
        # Moving away from the plane or along it has no transit time.
        for stop in ((9 * 4096, 0, 0), start):
            with self.assertRaises(ValueError):
                transit_time(resume(park(start, stop, (0, 0, 0), plane)), (0, 0, 0))

    def test_failed_last_recovery_spends_nothing(self):
        moved = replace(self.turn, translation=(100, -30, 3))
        self.assertIs(commit(SOURCE, SOURCE, moved, self.leases), SOURCE)
        leases = dict(self.leases)
        key, _ = leases.popitem()
        self.assertIs(commit(SOURCE, SOURCE, self.turn, leases), SOURCE)
        leases[key] = 500  # Both writers selected the same exit reservation.
        self.assertIs(commit(SOURCE, SOURCE, self.turn, leases), SOURCE)
        self.assertEqual(detach(SOURCE, DRIVER.actor, 13)[1], (1, DRIVER.safe, (12, 6, 0), False))


if __name__ == "__main__":
    unittest.main()
