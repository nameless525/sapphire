"""D44. Retain real choices through a hidden order and a changing landing."""
from collections import defaultdict
from itertools import product
from pathlib import Path
import subprocess
import sys
import unittest

if __package__:
    from .afternoon import day as d, signals as s, visit as v
    from .valley import kettle
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from afternoon import day as d, signals as s, visit as v
    from valley import kettle


def arrivals(t):
    """Solve the four published launch segments by hand, independent of policy()."""
    if t <= 180:
        return 1116 + t, 528 + t, 1200 + t, 612 + t
    if t <= 264:
        return 1212, 180, 1296, 1800
    if t <= 768:
        return 1296, 180, 1380, 264
    return 768, 180, 1800 if t <= 852 else 852, 264


def brute(slots, readable, order, grace=0, omit=0):
    """Test every desired set and every bag against every original intervention.

    Store only distinct later stock masks once the authorized view is fixed.
    The five activities have independent tested paths and share the same
    start. No second activity has to be payable after some other second one.
    """
    cells = defaultdict(set)
    for i in range(854):
        a, _, b, c = arrivals(i)
        view = int(c <= 264) if readable else 0
        cells[view].add(int(a <= 1212 + grace) + 2 * (b <= 1380) + 4 * (c <= 792))
    values = []
    for m in range(32):
        def supports(stocks, receipt):
            for bag in range(8):
                if bin(bag).count("1") <= slots and all(
                        (m & ~((bag | x | receipt) & ~omit)) == 0 for x in stocks):
                    return True
            return False

        if all(supports(stock, 8 if order and not other else 16)
               for stock in cells.values() for other in (False, True)):
            values.append(m)
    return sum(1 << v for v in values)


class Afternoon(unittest.TestCase):
    def test_appointment_and_supply_owners(self):
        self.assertEqual(d.DATA.read_bytes(), d.script())
        self.assertEqual(len(d.supply()), 854)
        self.assertEqual(len(s.landings()), 185)
        counts = defaultdict(int)
        for request, row in enumerate(d.supply()):
            times = arrivals(request)
            self.assertEqual(row.launch, times)
            self.assertEqual(row.stop, tuple(t + c for t, c in zip(times, (540, 540, 504, 504))))
            counts[row.stock()] += 1
            self.assertEqual(row.light(), request >= 265)
        self.assertEqual(dict(counts), {7: 98, 6: 588, 5: 84, 3: 84})
        for i, receipt in enumerate(d.market()):
            index = (0 if i & 1 else 1 << kettle.NAMES.index("player_order"))
            index |= (0 if i & 2 else 1 << kettle.NAMES.index("buy"))
            p = kettle.observe(index)["player"]
            self.assertEqual((receipt.coins, receipt.ochre, receipt.stock),
                             (p["coins"], p["ochre"], p["stock"]))
        self.assertEqual(d.market()[2], d.market()[3])

    def test_packing_under_every_stock_observation(self):
        for slots, signed, order, grace, ramp in product(range(4), (False, True), (False, True),
                                                          (0, 83, 84), (False, True)):
            result = v.evaluate(slots=slots, what="early" if signed else "none",
                                order=order, grace=grace, step_free=ramp)
            self.assertEqual(result.accepted, brute(slots, signed, order, grace, 2 if ramp else 0))
        plain = v.evaluate()
        self.assertEqual(plain.maxima(), (19, 21, 22))
        self.assertEqual(v.evaluate(what="late"), plain)
        self.assertEqual(v.evaluate(grace=83), plain)
        self.assertEqual(v.evaluate(grace=84), v.evaluate(what="early"))
        self.assertEqual(v.evaluate(what="early").maxima(), (23,))
        self.assertIsNone(v.lost(plain, v.evaluate(what="early")))
        ordered = v.evaluate(order=True)
        self.assertEqual(ordered.width, 3)
        self.assertEqual(ordered.maxima(), (3, 5, 6))


    def test_mood_waits_until_after_a_single_prefix(self):
        # Any pair of worlds passes. Any pair of requests passes.
        # No common prefix preserves all three activities.
        masks = {d.supply()[i].stock() for i in (264, 265, 769)}
        self.assertEqual(masks, {3, 5, 6})
        for a, b in product(masks, repeat=2):
            self.assertTrue(any(a | pack == b | pack == 7 for pack in s.packs(2)))
        self.assertFalse(any(all(pack | row.stock() == 7 for row in d.supply()) for pack in s.packs(2)))
        for wanted in (3, 5, 6):
            self.assertTrue(any(all((pack | x) & wanted == wanted for x in masks) for pack in s.packs(2)))

    def test_real_costs_and_step_free_return(self):
        for i, r in enumerate(d.market()):
            for name in d.NAMES:
                legal = name in ("sail", "lens", "stars") or (name == "tile") == (i == 1)
                if legal:
                    end = d.play(r, 0, 7, name)
                    self.assertEqual(end.left, r.coins - 2 * (name == "boat"))
                    self.assertEqual(end.pigment, r.ochre and name != "tile")
                    self.assertEqual(end.rested, dict(sail=63, lens=71, stars=62, tile=61, boat=69)[name])
                else:
                    with self.assertRaisesRegex(ValueError, "supplies"):
                        d.play(r, 0, 7, name)
        r = d.market()[0]
        with self.assertRaisesRegex(ValueError, "walk"):
            d.play(r, 0, 7, "lens", step_free=True)
        self.assertEqual(d.play(r, 0, 7, "boat", step_free=True).rested, 75)
        self.assertEqual(d.play(r, 0, 7, "lens", step_free=True, close=77).rested, 77)
        self.assertEqual(v.lost(v.evaluate(), v.evaluate(step_free=True)), 2)
        self.assertEqual(v.evaluate(step_free=True, close=77), v.evaluate())
        self.assertEqual(v.evaluate(close=33), v.Value(0, -1))
        self.assertEqual(v.evaluate(close=34), v.Value(1, 0))


    def test_distinct_activity_not_venue(self):
        # The glasshouse misses the accessible circuit. The west-hand cart
        # has the same semantic key, opens late and restores the family once.
        west = d.Stop("lens", "west", 10, 52, 62)
        self.assertEqual(d.choices(d.routes(True)), 29)
        for offers in ((west,) + d.VENUES, d.VENUES + (west, west)):
            new = d.plan(d.PATHS, offers, 75)
            self.assertEqual((len(new), d.choices(new)), (5, 31))
            self.assertEqual((new[1].site, new[1].finish, new[1].wait), ("west", 75, 30))
        self.assertEqual(d.choices(d.plan(d.PATHS, (west,), 74)), 0)
        self.assertEqual(d.choices(d.plan(d.PATHS, (d.Stop("lens", "west", 10, 52, 61),), 75)), 0)
        self.assertFalse(d.plan(d.PATHS[1:], d.VENUES, 75))
        self.assertFalse(d.plan(tuple(p for p in d.PATHS if "garden" not in p[:2]), d.VENUES, 75))

    def test_inverse_signal_and_first_difference(self):
        self.assertEqual(s.signs(), {"launch": [(768, 1213), None, (1296, 1800), (264, 1800)],
                                     "stop": [(1308, 1753), None, (1800, 2304), (768, 2304)]})
        self.assertEqual(s.schedule(d.Landing.light, 2, s.ZERO), {False: 5, True: 3})
        self.assertEqual(s.repairs(lambda row: None, 2), ((0, 0, 1008), (0, 420, 0), (84, 0, 0)))
        for request in (264, 265, 769):
            self.assertEqual([(t, j) for j, t in enumerate(arrivals(request), 1) if t < 264], [(180, 2)])
        with self.assertRaisesRegex(ValueError, "no pack"):
            s.schedule(lambda row: row.launch[3] < 264, 2, s.ZERO)


    def test_single_glance_including_stale_lights(self):
        groups = s.lamp_profile()
        self.assertEqual((groups[0][0], groups[-1][1]), (0, 2401))
        self.assertTrue(all(a[1] == b[0] for a, b in zip(groups, groups[1:])))
        times = {tuple(x + y for x, y in zip(arrivals(q), (540, 540, 504, 504))) for q in range(854)}
        for t in sorted({0} | {x for ts in times for x in ts}):
            cells = defaultdict(lambda: [0, 0, 0])
            for first, second, third, fourth in times:
                delta = cells[first <= t, second <= t, third <= t, fourth <= t]
                delta[0] = max(delta[0], first - 1752)
                delta[1] = max(delta[1], third - 1884)
                delta[2] = max(delta[2], fourth - 1296)
            self.assertEqual(next(set(g) for a, b, g in groups if a <= t < b), set(map(tuple, cells.values())))

        rows = s.lamp_edits(1)
        self.assertEqual([(a, b) for a, b, r in rows if s.ZERO in r], [(1308, 1753), (1884, 2304)])
        for a, b, fixes in rows:
            for t in range(a, b):
                correct = (504 if t < 768 or t >= 2304 else 84 if t < 1308
                           else 0 if t <= 1752 or t >= 1884 else min(84, t - 1752))
                self.assertEqual(min(map(sum, fixes)), correct)
        early, late = d.supply()[97], d.supply()[769]
        self.assertNotEqual(early.lamps(1752), late.lamps(1752))
        self.assertEqual(early.lamps(1753), late.lamps(1753))
        self.assertEqual(early.stock() | late.stock(), 7)

    def test_a_larger_offer_can_remove_a_whole_pair(self):
        p = v.Program()

        def front(*masks):
            return p.values[p.add("P", *(p.add("E", m) for m in masks))]

        prior, edited = front(3, 5, 6, 8), front(11, 13)
        self.assertEqual((prior.width, edited.width), (2, 3))
        self.assertEqual(v.lost(prior, edited), 6)
        self.assertEqual(v.lost(edited, prior), 9)

    def test_refusals_and_empty_choice(self):
        p = v.Program()
        for args in [("E", 32), ("E", True), ("X", 0), ("P",), ("A", 1), ("Z",)]:
            with self.assertRaises(ValueError):
                p.add(*args)
        self.assertNotEqual(p.add("X"), p.add("E", 0))
        for options in [dict(slots=True), dict(order=1), dict(what=False), dict(what="private"),
                        dict(close=-1), dict(step_free=1), dict(grace=0.0)]:
            with self.assertRaises(ValueError):
                v.evaluate(**options)
        for bag in (-1, True, 7, 8):
            with self.assertRaises(ValueError):
                d.play(d.market()[0], bag, 0, "sail")


    def test_answers_do_not_use_private_orders(self):
        for slots, combined, wanted in ((1, False, [(1120, 171696), (1624, 122304)]),
                                        (1, True, [(1022, 122304)]), (2, False, [(854, 64680)])):
            policy = s.postings(slots, combined)
            self.assertEqual([(r, p) for r, p, _ in policy], wanted)
            for reads, pairs, tree in policy:
                leaves = defaultdict(int)
                for row in d.supply():
                    transcript, node = "", tree
                    while node[0] == "missing":
                        if not combined:
                            self.assertIn(node[1], (1, 2, 4))
                        yes = (row.stock() & node[1]) != node[1]
                        transcript += "Y" if yes else "N"
                        node = node[2 if yes else 3]
                    self.assertEqual(node[0], "carry")
                    self.assertIn(node[1], s.packs(slots))
                    self.assertEqual(node[1] | row.stock(), 7)
                    leaves[transcript] += 1
                self.assertEqual(reads, sum(len(route) * n for route, n in leaves.items()))
                self.assertEqual(2 * pairs, sum(n * (854 - n) for n in leaves.values()))
        self.assertFalse(s.postings(0))
        self.assertEqual(s.postings(3), ((0, 0, ("carry", 7)),))

    def test_menu_readback(self):
        program = v.corpus()
        payload = program.cases()
        self.assertEqual(len(program.expected().splitlines()), len(program.nodes))
        if NATIVE is not None:
            result = subprocess.run([NATIVE, "--cases"], input=payload, capture_output=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stderr[-600:])
            self.assertEqual(program.expected(), result.stdout)
            for invalid in (b"", b"m7-menu 1 2 2\nE 0\nP 2\n", payload + b"X\n"):
                r = subprocess.run([NATIVE, "--cases"], input=invalid, capture_output=True, timeout=10)
                self.assertNotEqual(r.returncode, 0)
                self.assertEqual(r.stdout, b"")


NATIVE = None
if __name__ == "__main__":
    if "--native" in sys.argv:
        i = sys.argv.index("--native")
        NATIVE = Path(sys.argv[i + 1]).resolve(strict=True)
        del sys.argv[i:i+2]
    unittest.main()
