"""S2 seam/route interleavings. Logical work only, no worker timing model."""
from copy import deepcopy
from itertools import permutations
import unittest

if __package__:
    from .test_m7_governor import RouteWindow
    from .test_m7_runtime import Row, State
    from .test_m7_wcs import reserve, stage
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_governor import RouteWindow
    from test_m7_runtime import Row, State
    from test_m7_wcs import reserve, stage


GOAL = 1801
CHAIN = [(u, u + 1, 1) for u in range(GOAL)]
SHORTCUT = len(CHAIN)
SERIAL = (0, 1, "caller")
ROUTE_FIELDS = ("tick", "deadline", "retries", "blocked", "current", "labels", "settled", "result")


class Crossing:
    """One optional request and two due tile builds per reserved step."""

    def __init__(self, steps=1, *, disjoint=False):
        edge = (1802, 1803, 1) if disjoint else (0, 3, 1)
        self.route = RouteWindow(CHAIN + [edge], GOAL, deadline=12, retries=1)
        self.route.blocked.add(SHORTCUT)
        self.group = reserve({(i, 0): 128 for i in range(2 * steps)},
                             range(2 * steps), {}, 71, steps, start=1)
        self.clock = State()
        self.revision = self.checked = 100
        self.public = "Pending"

    def image(self):
        r = self.route
        return (self.clock, self.group, self.revision, self.checked, self.public,
                r.arcs[SHORTCUT], {key: getattr(r, key) for key in ROUTE_FIELDS})

    @classmethod
    def restore(cls, image):
        # Recreate adjacency and component membership from the pinned topology.
        clock, group, revision, checked, public, edge, fields = deepcopy(image)
        world = cls(disjoint=edge[0] == 1802)
        if edge != world.route.arcs[SHORTCUT] or revision != checked:
            raise ValueError("graph")
        world.clock, world.group = clock, group
        world.revision, world.checked, world.public = revision, checked, public
        for key in ROUTE_FIELDS:
            setattr(world.route, key, fields[key])
        return world

    def control(self, events=SERIAL, *, vote=None, run=1, worker_run=1, close=False):
        clock = self.clock.apply(Row(vote=vote))
        if clock.steps == self.clock.steps:
            self.clock = clock
            return
        r = self.route
        # A later physical withdrawal precedes all reads, even at publication.
        edits = [SHORTCUT] if close else []
        proposal = None
        if self.group["blocked"]:
            independent = r.arcs[SHORTCUT][0] not in r.component
            ready = []
            for event in events:
                if event == "caller":
                    if independent and len(ready) < 2:
                        # Private equivalent work. No publication before the join.
                        proposal = deepcopy(r)
                        pending = proposal.advance(edits)
                    continue
                ready.append(event)
            if sorted(ready) != [0, 1]:
                raise ValueError("missing owner")
            stage(self.group, clock.steps, 71, reverse=ready[0] == 1,
                  run=run, worker_run=worker_run)
            if not self.group["blocked"]:
                edits.append(SHORTCUT)
        self.clock = clock
        self.revision += len(edits)
        if proposal is None:
            self.public = r.advance(edits)
        else:
            if not self.group["blocked"]:
                proposal.blocked.remove(SHORTCUT)
            self.route, self.public = proposal, pending
        if self.public == "Expired":
            self.route.restart()  # retire the stale result and frontier
        self.checked = self.revision


class SeamPhaseTests(unittest.TestCase):
    def test_reopening_before_first_charge_and_after_restore(self):
        ref = Crossing()
        ref.control()
        r = ref.route
        # Two probes at 0 plus one at each of 1..1798 exhaust the arc quota.
        self.assertEqual((r.current, len(r.settled)), ((1798, 1), 1799))
        self.assertEqual(r.labels[1799], (1797, 1797, SHORTCUT))
        self.assertEqual((ref.checked, r.retries, r.result), (101, 1, None))

        # Negative control. Spending the slice before the seam, then dropping
        # stale work, loses the full frontier and a step of useful progress.
        early = Crossing().route
        early.advance()
        self.assertEqual(early.current, r.current)
        self.assertEqual(early.labels[1799], (1799, 1799, 0))
        early.blocked.clear()
        early.restart()
        early.advance()
        self.assertIsNone(early.result)

        second = deepcopy(ref)
        second.control()
        self.assertEqual(second.route.result, (1799, 1799, SHORTCUT))
        self.assertEqual(second.public, "Pending")
        for events in permutations(SERIAL):
            live = Crossing()
            live.control(events)
            self.assertEqual(live.image(), ref.image())
            for branch in (live, Crossing.restore(live.image())):
                branch.control()
                self.assertEqual(branch.image(), second.image())

    def test_private_tiles_clocks_and_epoch_ownership(self):
        world = Crossing(steps=2)
        world.control(vote=1)
        self.assertTrue(world.group["blocked"])
        self.assertIn(SHORTCUT, world.route.blocked)
        saved = deepcopy(world)
        for _ in range(19):
            world.control()
            self.assertEqual(world.image()[1:], saved.image()[1:])
        before = Crossing.restore(world.image())
        for events, worker, failure in (((0, "caller"), 2, "missing owner"),
                                        ((0, "caller", 0), 2, "missing owner"),
                                        (SERIAL, 1, "stale")):
            with self.assertRaisesRegex(ValueError, failure):
                world.control(events, run=2, worker_run=worker)
            self.assertEqual(world.image(), before.image())
        world.control(("caller", 1, 0), vote=20, run=2, worker_run=2)
        self.assertEqual((world.route.tick, world.checked, world.route.retries), (2, 101, 0))
        self.assertEqual(world.route.labels[1799], (1797, 1797, SHORTCUT))
        for _ in range(9):
            world.control()
            self.assertEqual(world.public, "Pending")
        withdrawn = deepcopy(world)
        world.control()
        self.assertEqual(world.public, (1799, 1799, SHORTCUT))
        withdrawn.control(close=True)
        self.assertEqual(withdrawn.public, "Expired")
        self.assertIn(SHORTCUT, withdrawn.route.blocked)
        self.assertIsNone(withdrawn.route.result)

    def test_disjoint_overlap_checks_through_same_revision(self):
        serial = Crossing(disjoint=True)
        serial.control()
        for events in permutations(SERIAL):
            world = Crossing(disjoint=True)
            world.control(events)
            self.assertEqual(world.image(), serial.image())


if __name__ == "__main__":
    unittest.main()
