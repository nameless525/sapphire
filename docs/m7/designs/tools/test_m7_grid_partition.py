"""Lower bounds on the fixed WG01 grid. No new grants or runtime choices.

Hold every original slot and destination through the final switch. A draw
has one immutable G2 binding. A buffer can own multiple whole logical slabs.
Every buffer stores one surface and all its members' directories and tails.
"""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from . import test_m7_grid_coalesced as grid
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import test_m7_grid_coalesced as grid


def groupings(items):
    """Make the first item a singleton or add it to exactly one prior block."""
    if not items:
        yield ()
        return
    first, rest = items[0], items[1:]
    for groups in groupings(rest):
        yield ((first,),) + groups
        for i, group in enumerate(groups):
            yield groups[:i] + ((first, *group),) + groups[i+1:]


def frontiers(retire, switches, alignment):
    """Only the last write before first use and destination bytes.

    Ignore additional proof costs for an optimistic lower bound. A choice
    returned by this enumeration grants no allocation or switching rights.
    """
    slots = (7, 6, 1, 18, 24, 24)
    for groups in groupings(tuple(range(6))):
        slack = min(min(switches[x] for x in g) - max(retire[x] for x in g)
                    for g in groups)
        sizes = [262144 + sum(16384 + 32768 * slots[x] for x in g) for g in groups]
        total = sum((n+alignment-1)//alignment*alignment for n in [*sizes, 638976])
        yield groups, total, slack


class PlacementFloor(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with TemporaryDirectory() as folder:
            recipe = grid.wd.permit(grid.wd._cook(folder))
            cls.ticket = grid.wd.plan(recipe)[0]
        cls.switches = cls.ticket.trace.switches
        # Rebuild membership without using the trial's owner directory.
        limits = (0, 7, 13, 14, 32, 56, 80)
        end = [None] * 80
        for display in cls.ticket.trace.displays:
            a = display.asset
            if a is None:
                continue
            for slot in range(a.first, a.first + a.count):
                if end[slot] is not None:
                    raise AssertionError("duplicate destination")
                end[slot] = a.remapped
        if None in end:
            raise AssertionError("missing destination")
        cls.retire = tuple(max(end[a:b]) for a, b in zip(limits, limits[1:]))

    def test_every_unordered_assignment_and_the_single_buffer_obstruction(self):
        self.assertEqual(self.retire, (195000, 332400, 365734, 832400, 1432400, 1899067))
        self.assertEqual(self.switches, (1765734, 1932400, 1965734, 2432400, 3032400, 3499067))
        entries = list(frontiers(self.retire, self.switches, 16384))
        normalized = {frozenset(map(frozenset, g)) for g, _, _ in entries}
        self.assertEqual(len(entries), 203)
        self.assertEqual(len(normalized), 203)
        for g, size, slack in entries:
            self.assertEqual(sorted(i for group in g for i in group), list(range(6)))
            self.assertEqual(size, 3883008 + (len(g)-2)*262144)
            same = any(0 in group and 5 in group for group in g)
            self.assertEqual(slack <= 0, same)
        self.assertEqual(sum(s > 0 for _, _, s in entries), 151)
        self.assertEqual([s for g, _, s in entries if len(g) == 1], [-133333])

    def test_resident_route_external_ledger_pressure(self):
        """Serialize an extra ledger pair on each actual checkpoint date.

        These are service sensitivities, not authority to move an appointment.
        Use the complete WC02 scrub and mapped screen checks at the end.
        """
        with TemporaryDirectory() as folder:
            grant = grid.permit(grid.wd._cook(folder), 3, resident=True)
            q, out = grid.plan(grant)
            sources = grid.wd.permit(grant.package).sources
        pair = grid.wc.cold.RECORD
        self.assertEqual((pair, grid.lead.BOOK), (196, 32768))
        rows = q.trace.displays
        controls = grid.wc.EVENT.unpack(grid.wc.receipts()[3])
        self.assertEqual(controls[1:3], (71, 4))
        self.assertEqual(controls[5], 2383801)
        cold = grid.wc.cold
        screen = grid.wc.ui._window(cold.plan(cold.permit()))
        mapped = screen.mapped + grid.s._us(grid.PAGE, grid.wd.cap.source)
        self.assertEqual(mapped, 2415692)
        # Include date 24's tighter worker pin ahead of submission. On 71
        # finish before the poll deadline, on 72 before the first reader.
        budget = {}
        for f in (0, 24, *range(48, 57)):
            a = rows[f].asset
            deadline = min(a.submitted, a.proof.pinned) if a.proof else a.submitted
            budget[f] = deadline - a.ready - pair
        budget[71] = q.polls[71].submit - controls[5] - pair
        budget[72] = q.screen[0].started - mapped - pair
        self.assertEqual(list(budget.values()), [1059, 2168, *([8982]*9), 4670, 200])
        self.assertFalse(any(f in budget for _, f, _, _ in grid.DATES))
        loads = [row.charged + other + (65536 if row.frame in budget else 0)
                 for row, other in zip(rows, sources.route.lead.other)]
        self.assertEqual(len(loads), 105)
        self.assertEqual((max(loads), loads[0]), (out["stress"], 59986702))
        self.assertEqual([loads[d] for d in (3, 45, 57)], [55025902, 55843054, 56140640])
        self.assertEqual(sum(loads)-sum(sources.route.lead.other), 1008096288)
        self.assertEqual(loads[0]+16384-60000000, 3086)
        self.assertEqual(out["calendar"]["first"]+770048, 60691214)

    def test_rounding_changes_outside_the_three_object_bound(self):
        # At 256 KiB the table holds the independent screen at its original
        # size. Rounding it too still fits with two hot banks, not with three.
        sizes, _ = grid._layout(3)
        rounded_screen = (grid.wd.N + 262143)//262144*262144
        cost = grid._price(self.ticket, 3, alignment=262144, extra=rounded_screen)
        self.assertEqual((rounded_screen-grid.wd.N, cost["loading"]["margin"]),
                         (229376, 5920486))
        third = grid._price(self.ticket, 3, alignment=262144, extra=rounded_screen, banks=3)
        self.assertEqual((third["loading"]["margin"], third["loading"]["fit"]), (-1141018, 66))
        # Outside WG01, a heap with internal 16 KiB alignment could host
        # two different logical buffers. Never overlap their ranges. Price
        # the entire first heap early and keep it until both readers retire.
        g2, other, index = sizes
        self.assertEqual((g2 % 16384, index % 16384), (0, 0))
        pages = tuple((n+524287)//524288 for n in (g2+index, other))
        self.assertEqual(pages, (3, 5))
        padding = sum(pages)*524288-sum(sizes)
        # Charge all padding from the first cut. No timing or routing credit.
        trial = grid._price(self.ticket, 3, extra=grid.wd.N+padding)
        self.assertEqual((padding, trial["loading"]["margin"]), (311296, 6149862))
        self.assertGreater(trial["first"]["margin"], 6149862)
        self.assertEqual(trial["loading"]["fit"], 72)
        third = grid._price(self.ticket, 3, extra=grid.wd.N+padding, banks=3)
        self.assertEqual((third["loading"]["margin"], third["loading"]["fit"]), (-911642, 68))

    def test_three_independent_granules_and_held_screen(self):
        self.assertEqual((grid.p.BATCHES, grid.p.SURFACE, grid.p.TAIL,
                          grid.p.DIRECTORY, grid.p.NARROW, grid.wd.N),
                         ((7, 6, 1, 18, 24, 24), 262144, 32768, 16384, 638976, 819200))
        # The price of all other users stays fixed. Only these three destination
        # allocations are rounded here. The held screen has its own full charge.
        limit = 3883008 + 6461158
        refused = 3883008 - 600346  # a third hot bank
        for kib, floor, left_ae, left_ac in (
                (16, 3883008, 6461158, 6461158),
                (64, 3932160, 6346470, 6412006),
                (128, 3932160, 6280934, 6412006),
                (256, 4194304, 5887718, 6149862),
                (512, 4718592, 5101286, 5625574)):
            states = [(g, t, s) for g, t, s in frontiers(self.retire, self.switches, kib*1024) if s > 0]
            # One separately rounded index and at least two G2 surfaces.
            granule = kib*1024
            lower = sum((n+granule-1)//granule*granule for n in (638976, 3244032))
            self.assertEqual(min(t for _, t, _ in states), floor)
            self.assertEqual(lower, floor)
            two = [(g, t, s) for g, t, s in states if len(g) == 2]
            self.assertEqual(len(two), 16)
            self.assertEqual(sum(t <= limit for _, t, _ in states), 151)
            self.assertFalse(any(t <= refused for _, t, _ in states))
            self.assertEqual(max(s for _, _, s in two), 933334)
            for cut, margin in ((3, left_ac), (5, left_ae)):
                groups = (tuple(range(cut)), tuple(range(cut, 6)))
                total, = (t for g, t, _ in two if g == groups)
                if cut == 3:
                    self.assertEqual(total, floor)
                result = grid._price(self.ticket, cut, alignment=kib*1024, extra=819200)
                self.assertEqual(total, sum(result["rounded"]))
                self.assertEqual((limit-total, result["loading"]["margin"]), (margin, margin))
                self.assertEqual(result["loading"]["fit"], 72)
                third = grid._price(self.ticket, cut, alignment=kib*1024, extra=819200, banks=3)
                self.assertEqual(refused-total, third["loading"]["margin"])
                self.assertLess(third["loading"]["fit"], 72)


if __name__ == "__main__":
    unittest.main()
