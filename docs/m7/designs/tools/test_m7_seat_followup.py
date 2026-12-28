"""Independent WS1 successor controls. One occurrence per actual gameplay step.

Tickets for the next visit are newly issued. Keep every prior split and all
unrelated reservations. These are booking projections for separate openings,
with explicit causal/hook retirement assumptions. No WU or device verdict.
"""
from collections import Counter
from pathlib import Path
import sys
import unittest

if __package__:
    from . import m7_headroom as headroom, test_m7_life_limits as limits
    from .experiments.world import _Appointments, _Occurrence, _Rider
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_headroom as headroom
    import test_m7_life_limits as limits
    from experiments.world import _Appointments, _Occurrence, _Rider


JOINT = limits.Load(16, 49, 14)
FIRST = 42


def reservation(step, operators):
    # At each successor assume all 14 old credits retire at publication,
    # and 34/49 causal slots retire strictly before service. Any older
    # survivors have retired before this cut. Keep the full staging reserve.
    cut = limits.FUNDED._replace(other=limits.Load(operators, 0, 0), commands=32)
    if step == FIRST:
        return cut
    return cut._replace(held=14, retiring=tuple(range(14)),
                        last_use=(step-1,) * 34 + (step,) * 15)


def admitted(step, cut):
    return limits.fits(("ML", "DH"), step, JOINT, cut, frozen=("MC", 48))


def reissue(served):
    """New visit for IDs 1..800 after their pool closed. No join or compaction."""
    old = _Occurrence.restore(served)
    if set(old.charges) != {1} or old.projection.individuals:
        raise ValueError("expected one settled pool without spill")
    queue = old.projection
    start = queue.cursor
    runs = [r._replace(ticket=start + r.first - 1) if r.venue == 1 else r
            for r in queue.runs]
    riders = [r._replace(ticket=start + r.cit - 1) if r.venue == 1 else r
              for r in queue.riders.values()]
    return _Appointments(runs, riders, start + 800, individual_limit=queue.individual_limit)


def separate_opening(offset, joined):
    """Three independent reservations at founding, 13 masked runs each.

    IDs 801..1216, 1217..1632 and 1633..2048 already own the corresponding
    disjoint ticket intervals, issued ahead of the next visit by IDs 1..800.
    No production queue or existing same-deadline booking is changed.
    """
    template = headroom.authored_wave(offset, joined)

    def venue(cit):
        return 1 if cit <= 800 else 2 + (cit-801) // 416

    return _Appointments([r._replace(venue=venue(r.first)) for r in template.runs],
                         [r._replace(venue=venue(r.cit)) for r in template.riders.values()],
                         template.cursor, individual_limit=template.individual_limit)


class SuccessorTests(unittest.TestCase):
    def close(self, queue, seats, step, venue=1):
        staged, ordered, remaining, cost = queue.quote(seats, venue)
        self.assertTrue(admitted(step, reservation(step, cost)))
        live = _Occurrence(queue)
        self.assertEqual(live.publish(seats, venue), (ordered, remaining))
        saved = live.checkpoint()
        self.assertEqual(saved, (staged.checkpoint(), ((venue, cost),)))
        with self.assertRaisesRegex(ValueError, "already served"):
            _Occurrence.restore(saved).publish(seats, venue)
        return saved

    def sweep(self, queue, step, expected):
        before = queue.checkpoint()
        base = queue.cursor - 800
        observed = Counter()
        # Every eligible ID holds one ticket and has the same predicate.
        # Expand independently of the number of fragments and exceptions.
        scalar = [(base+i, i+1) for i in range(800)]
        for seats in range(801):
            _, ordered, remaining, cost = queue.quote(seats)
            actual = []
            for part, accepted in ordered:
                self.assertEqual(part.venue, 1)
                if isinstance(part, _Rider):
                    self.assertTrue(part.pending)
                    actual.append((part.ticket, part.cit, accepted))
                else:
                    actual.extend((part.ticket+i, part.first+i, accepted) for i in range(part.size)
                                  if not (part.holes >> i) & 1)
            self.assertEqual(actual, [(ticket, cit, i < seats)
                                      for i, (ticket, cit) in enumerate(scalar)])
            self.assertEqual(remaining, 0)
            self.assertEqual(admitted(step, reservation(step, cost)), cost + 16 <= 48)
            observed[cost + 16] += 1
        self.assertEqual(observed, expected)
        self.assertEqual(queue.checkpoint(), before)

    def test_carried_split_uses_fresh_tickets(self):
        for offset, joined in ((0, 10), (4, 11)):
            queue = headroom.authored_wave(offset, joined)
            with self.assertRaisesRegex(ValueError, "settled"):
                reissue(_Occurrence(queue).checkpoint())
            saved = self.close(queue, 2, FIRST)
            nxt = reissue(saved)
            self.assertEqual((queue.cursor, nxt.cursor), (2048, 2848))
            self.assertEqual([r for r in nxt.by_id if r.venue != 1], list(queue.runs[25-joined:]))
            self.sweep(nxt, FIRST+1, {48: 32, 49: 769})
            self.assertFalse(admitted(FIRST+1, reservation(FIRST+1, nxt.quote(3)[3])))

    def test_one_more_compatible_group_buys_exactly_two_extra_operators(self):
        for offset, joined in ((0, 11), (4, 12)):
            queue = headroom.authored_wave(offset, joined)
            self.assertEqual(queue.quote(2)[3] + JOINT.ws1, 46)
            # New two-, three-, and four-seat cuts in different occurrences.
            # Each admitted cut persists one additional ordinary fragment.
            for i, expected in enumerate(({46: 30, 47: 771}, {47: 31, 48: 770},
                                          {48: 32, 49: 769})):
                queue = reissue(self.close(queue, 2+i, FIRST+i))
                self.sweep(queue, FIRST+i+1, expected)
            tight = reservation(FIRST+3, 32)
            self.assertTrue(admitted(FIRST+3, tight))
            self.assertFalse(admitted(FIRST+3, tight._replace(retiring=tuple(range(13)))))
            self.assertFalse(admitted(FIRST+3, tight._replace(last_use=(FIRST+3,) + tight.last_use[1:])))

    def test_unrelated_masks_need_independent_original_deadlines(self):
        # The unsplit 39-run pool would already cost 1 + 39 + 39 = 79.
        # Exercise a separate founding calendar. All deadline and venue
        # bindings below exist before the first seat decision.
        for offset, joined in ((0, 11), (4, 12)):
            with self.assertRaisesRegex(ValueError, "MH service admission"):
                headroom.authored_wave(offset, joined).quote(1248, 2)
            calendar = ((FIRST+2, 2), (FIRST+3, 3), (FIRST+4, 4))
            opening = separate_opening(offset, joined)
            first = self.close(opening, 2, FIRST)
            second = self.close(reissue(first), 3, FIRST+1)
            queue = _Occurrence.restore(second).projection
            # Different venue keys alone give no new step allowance. Even
            # two full pools plus the campaign exceed MH. A third exceeds
            # the booking fixture's own cap without the campaign.
            same = _Occurrence(queue)
            same.publish(416, 2)
            same.publish(416, 3)
            snapshot = same.checkpoint()
            self.assertEqual(sum(n for _, n in snapshot[1]) + JOINT.ws1, 70)
            with self.assertRaisesRegex(ValueError, "occurrence admission"):
                same.publish(416, 4)
            self.assertEqual(same.checkpoint(), snapshot)
            combined = 0
            for step, venue in calendar:
                begin = 800 + 416*(venue-2)
                due = [r for r in queue.by_id if r.venue == venue]
                self.assertEqual([(r.first, r.ticket, r.size, r.holes) for r in due],
                                 [(i+1, i, 32, 1) for i in range(begin, begin+416, 32)])
                self.assertEqual(queue.quote(416, venue)[3], 27)
                combined += 27
                saved = self.close(queue, 2, step, venue)
                self.assertEqual(saved[1], ((venue, 28),))
                queue = _Occurrence.restore(saved).projection
            self.assertEqual(combined, 81)
            self.assertFalse(admitted(FIRST+2, reservation(FIRST+2, combined)))


if __name__ == "__main__":
    unittest.main()
