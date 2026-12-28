"""D24 inverse map work on verified WS5 edges. Copies and rebuilds are oracle-only."""
from itertools import islice, product
import unittest

if __package__:
    from .test_m7_promotions import CAP, OP, reserve, step
    from .test_m7_resident_map import MC, DA, Meter, Projection, colliders, pack
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_promotions import CAP, OP, reserve, step
    from test_m7_resident_map import MC, DA, Meter, Projection, colliders, pack


def owners(rows):
    return {i: key for i, key in enumerate(rows, 1) if key}


def rebuilt(rows, size):
    t = Projection(owners(rows), size)
    t.build(sorted(t.owners, key=t.owners.get))
    return t


def apply_edge(table, game, opening, closing, *, carry=True, undo=False):
    """Inputs are already decoded private cuts. The closing queue belongs to S3."""
    rows, pending, pins = opening
    after, held, rebound = step(game, rows, pending, pins, carry=carry)
    if (after, rebound) != (closing[0], closing[2]) or (not carry and held != closing[1]):
        raise ValueError("edge")
    if carry:
        # S3 can seal another plan. Check its target and binding against
        # the resulting owners without applying it to this edge's map.
        step(game, *closing, carry=False)
    source, target = (after, rows) if undo else (rows, after)
    if table.owners != owners(source):
        raise ValueError("source")
    # Only the install batch touches the map. Deferred rows wait for a later edge.
    ops = list(OP.iter_unpack(pending[1]))[:CAP] if carry and pending else []
    if undo:
        ops = [(old, new, slot) for new, old, slot in reversed(ops)]
    # Default run cap equals capacity. Count only successful map operations.
    table.meter = Meter()
    for _, old, _ in ops:
        if old and not table.erase(old):
            raise ValueError("missing")
    table.owners = owners(target)  # Authoritative preimages switch here.
    for new, _, slot in ops:
        if new:
            table.insert(slot)
    return table.meter.used


class ResidentDeltaTests(unittest.TestCase):
    def test_pause_must_keep_the_exact_next_install_on_both_paths(self):
        rows = (1,)
        pins = {1: (2**32, 7, 11, 13)}
        table = rebuilt(rows, MC)
        original = tuple(table.buckets)

        def cut(target, incoming):
            ops, bound = reserve([[(incoming, 1, 1, pins[1])]], rows, pins)
            return rows, (target, ops, bound), pins

        opening = cut(44, 2)
        empty = rows, None, pins
        for undo in (False, True):
            for closing in (empty, cut(44, 3), cut(45, 2)):
                with self.assertRaisesRegex(ValueError, "edge"):
                    apply_edge(table, 43, opening, closing, carry=False, undo=undo)
            for bad in (cut(43, 2), cut(45, 2)):
                with self.assertRaisesRegex(ValueError, "cut"):
                    apply_edge(table, 43, bad, bad, carry=False, undo=undo)
                with self.assertRaisesRegex(ValueError, "cut"):
                    apply_edge(table, 43, empty, bad, undo=undo)
            self.assertFalse(any(apply_edge(table, 43, empty, opening, undo=undo).values()))
            self.assertEqual(tuple(table.buckets), original)

    def check_counts(self, forward, inverse, net):
        self.assertEqual(inverse["probes"], forward["probes"] + net)
        self.assertLessEqual(inverse["reads"], inverse["probes"])
        for field in ("moves", "writes"):
            self.assertEqual(inverse[field], forward[field])

    def test_every_small_home_assignment_and_erased_slot(self):
        # Every possible last insert on a four-key run, including wrap and home stops.
        for homes in product(range(5), repeat=4):
            rows = range(5)
            original = Projection(rows, 5, homes=homes).build((1, 2, 3, 4))
            for slot in range(1, 5):
                t = Projection(rows, 5, homes=homes, buckets=original)
                self.assertTrue(t.erase(slot))
                erased = t.meter.used
                t.meter = Meter()
                t.insert(slot)
                self.assertEqual(t.buckets, original)
                self.check_counts(erased, t.meter.used, -1)
                self.check_counts(t.meter.used, erased, 1)

    def test_newest_first_with_reuse_and_a_paused_control(self):
        for size in (MC, DA):
            a, b, c, d, e, f = sorted(islice(colliders(size, size - 1, 1), 6))
            rows = (b, c, 0, *([0] * 60), e, 0)
            pins = {s: (2**32 + s, 17, 23, 41) for s in range(1, 66)}
            first = [(a, b, 1), (d, 0, 3), (0, e, 64), (f, 0, 65)]
            second = [(b, a, 1), (0, d, 3), (0, f, 65)]

            def seal(game, rows, pins, ops):
                requests = [(*op, pins[op[2]]) for op in ops]
                return rows, (game, *reserve([requests], rows, pins)), pins

            start = seal(7, rows, pins, first)
            after, _, rebound = step(7, *start, carry=True)
            self.assertEqual(rebound[2][1], 18)  # Survivor, one increment per block.
            mid = seal(8, after, rebound, second)
            end = step(8, *mid, carry=True)
            self.assertEqual(end[2][2][1], 19)
            t = rebuilt(rows, size)
            edges = [(7, start, mid, True), (7, mid, mid, False), (8, mid, end, True)]
            costs = []
            for game, before, later, carry in edges:
                costs.append(apply_edge(t, game, before, later, carry=carry))
                self.assertEqual(t.buckets, rebuilt(later[0], size).buckets)
            self.assertFalse(any(costs[1].values()))
            stale = dict(end[2])
            stale[2] = rebound[2]
            with self.assertRaisesRegex(ValueError, "edge"):
                apply_edge(t, 8, mid, (end[0], None, stale), undo=True)
            self.assertEqual(t.buckets, rebuilt(end[0], size).buckets)

            reverse = []
            for (game, before, later, carry), cost in zip(reversed(edges), reversed(costs)):
                inv = apply_edge(t, game, before, later, carry=carry, undo=True)
                self.check_counts(cost, inv, len(owners(later[0])) - len(owners(before[0])))
                reverse.append(inv)
                self.assertEqual(pack(t.buckets, t.bits + 1),
                                 pack(rebuilt(before[0], size).buckets, t.bits + 1))

            def total(work):
                return {k: sum(c[k] for c in work) for k in costs[0]}

            self.assertEqual(total(costs), dict(probes=30, reads=25, moves=8, writes=17))
            self.assertEqual(total(reverse), dict(probes=29, reads=25, moves=8, writes=17))
            self.check_counts(total(costs), total(reverse), -1)

    def test_wrong_order_breaks_the_move_reservation(self):
        t = Projection(range(3), 3, homes=(2, 2))
        t.build((1, 2))
        self.assertEqual(t.meter.used["moves"], 0)
        backwards = Projection(range(3), 3, homes=(2, 2))
        backwards.build((2, 1))
        self.assertEqual(backwards.buckets, t.buckets)
        self.assertEqual(backwards.meter.used["moves"], 1)
        # Insertion order erases both keys too, but would also shift slot 2.
        t.meter = Meter(moves=0)
        self.assertTrue(t.erase(2))
        self.assertTrue(t.erase(1))
        t.build((1, 2))
        t.meter = Meter()
        self.assertTrue(t.erase(1))
        self.assertTrue(t.erase(2))
        self.assertEqual(t.meter.used["moves"], 1)


if __name__ == "__main__":
    unittest.main()
