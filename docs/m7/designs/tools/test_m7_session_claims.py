"""D30/31/33/34 control. Two optional single-seat sessions at one site.

All tickets name current citizen lifetimes. One world shift ends at a world
second. Two rooms open for NPC standby offers at a realm second. An optional
GP3 restriction affects entry to room 3 only. No travel, scripts, live player
decisions or work-unit prices.
"""
from dataclasses import dataclass, replace
from fractions import Fraction
from itertools import permutations, product
from pathlib import Path
import sys
import unittest

if __package__:
    from .test_m7_peer_cut import OLD, TARGET, Transfer
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_peer_cut import OLD, TARGET, Transfer


Q = 1 << 16
SECOND = 60 * Q * Q
A, B, C = TARGET, (13, 1), (14, 1)
# Stable venue order precedes ticket order within each venue. The two rooms
# share an applicant, and the waiting list crosses the low ticket wrap.
T = 2**32
ROOMS = ((7, ((T + 1, C), (T - 2, A))), (3, ((T, B), (T - 1, A))))


def select(rooms, busy, restricted):
    """Pure offers on the same frozen prefix. A prior win only removes options."""
    winners = []
    for room, queue in sorted(rooms):
        if room == 3 and restricted:
            winners.append((room, None))
            continue
        pick = next((entry for entry in sorted(queue) if entry[1] not in busy), None)
        if pick:
            busy = busy | {pick[1]}
        winners.append((room, pick))
    return tuple(winners)


@dataclass(frozen=True)
class Opening:
    # Absolute numerator positions relative to a common cut. The two
    # deadlines are each at SECOND on their own clock. No gameplay carry.
    world: int = SECOND - 4 * Q
    realm: int = SECOND - 8 * Q
    door_order: bool = True
    shift: bool = True
    restricted: bool = False
    wages: tuple = ()
    seats: tuple = ()

    def jump(self, units, rate, rooms=ROOMS, *, controller=OLD):
        if (type(units) is not int or units < 0
                or type(rate) is not int or not 0 <= rate <= 365 * Q):
            raise ValueError("clock span or realm rate")
        # Only the next instant in each domain is relevant in this fixture.
        # A tied release and access change precede the two dependent starts.
        due = []
        if self.world < SECOND <= self.world + units * Q:
            due.append((Fraction(SECOND - self.world, Q), 0))
        if self.realm < SECOND <= self.realm + units * rate:
            due.append((Fraction(SECOND - self.realm, rate), 1))
        state = self
        for _, kind in sorted(due):
            if not kind:
                state = replace(state, shift=False, restricted=self.door_order,
                                wages=state.wages + ((A, 41),))
            else:
                # These autonomous offers can never authorize a player command.
                busy = {controller, A} if state.shift else {controller}
                seats = select(rooms, busy, state.restricted)
                state = replace(state, seats=seats)
        return replace(state, world=self.world + units * Q, realm=self.realm + units * rate)


class SessionClaims(unittest.TestCase):
    def test_short_early_tie_late_and_all_integral_cuts(self):
        for offset, order, cut in product((-1, 0, 1), (False, True), range(7)):
            start = Opening(realm=SECOND - (8 + offset)*Q, door_order=order)
            full = start.jump(6, 2*Q)
            saved = start.jump(cut, 2*Q)
            resumed = Opening(**vars(saved)).jump(6-cut, 2*Q, tuple(reversed(ROOMS)))
            self.assertEqual(full, resumed)
            # Early at 3.5 U and tied at 4 U share funding boundary 4.
            if offset < 0:
                expected = ((3, (T, B)), (7, (T + 1, C)))
            elif order:
                expected = ((3, None), (7, (T - 2, A)))
            else:
                expected = ((3, (T - 1, A)), (7, (T + 1, C)))
            self.assertEqual(full.seats, expected)
            self.assertEqual(full.wages, ((A, 41),))
            self.assertEqual(full.jump(0, 0), full)

    def test_two_queues_match_an_independent_flat_ticket_walk(self):
        people = A, B, C
        for first, second, mask, closed in product(permutations(people), permutations(people),
                                                    range(8), (False, True)):
            busy = {p for i, p in enumerate(people) if mask >> i & 1}
            queues = ((7, tuple(zip((T+2, T-3, T+1), second))),
                      (3, tuple(zip((T, T-2, T-1), first))))
            taken = {}
            for room, ticket, actor in sorted((r, t, a) for r, q in queues for t, a in q):
                if (room == 3 and closed) or room in taken or actor in busy:
                    continue
                if all(actor != prior for _, prior in taken.values()):
                    taken[room] = ticket, actor
            self.assertEqual(select(queues, busy, closed), tuple((r, taken.get(r)) for r in (3, 7)))

    def test_stasis_retimes_only_unserved_bookings(self):
        paused = Opening().jump(4, 0)
        self.assertEqual((paused.wages, paused.seats), (((A, 41),), ()))
        self.assertEqual(paused.jump(1, 8*Q).seats, ((3, None), (7, (T - 2, A))))
        fast = Opening().jump(1, 9*Q)
        self.assertEqual(fast.seats, ((3, (T, B)), (7, (T + 1, C))))
        self.assertEqual(fast.jump(3, 0).seats, fast.seats)

    def test_paused_transfer_does_not_reassign_citizen_commitments(self):
        for expiry in (20, 21):
            control = Transfer(17, 20, expires=expiry)
            opening = Opening()
            for row in range(17, 21):
                control.execute(row, OLD, carry=False)
            control.decide((9, 3, 17), 20)
            self.assertEqual(control.recipient, OLD if expiry == 20 else A)
            self.assertEqual(len(control.queued), 4 if expiry == 20 else 0)
            # Recheck autonomous offers under the confirmed controller.
            # Already-earned wages still belong to the original worker.
            committed = opening.jump(4, 2*Q, controller=control.recipient)
            self.assertEqual(committed.wages, ((A, 41),))
            winner = (T - 2, A) if expiry == 20 else (T + 1, C)
            self.assertEqual(committed.seats, ((3, None), (7, winner)))
            self.assertFalse(control.effects)


if __name__ == "__main__":
    unittest.main()
