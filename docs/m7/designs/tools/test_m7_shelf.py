"""D27/D44 FIFO inventory over all capacities, including individual recalls."""
from itertools import permutations, product
from math import comb, perm
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from .valley.baskets import perishable, shelf
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from valley.baskets import perishable, shelf


DEEP = False


class Direct:
    """Separate physical queues. No rank, suffix or expiry shortcuts."""
    def __init__(self, limit):
        self.stores = [[] for _ in range(limit + 1)]

    def apply(self, action, serial):
        changed = []
        for k, q in enumerate(self.stores):
            if action == "+" and len(q) < k:
                q.append(serial)
            elif action == "-" and q:
                q.pop(0)
            elif action == "x" and serial in q:
                q.remove(serial)
            else:
                continue
            changed.append(k)
        return changed


class Shelves(unittest.TestCase):
    def check_stream(self, limit, actions, period=1):
        direct, pilot = Direct(limit), shelf.Shelves(limit)
        last = 0
        for step, (kind, serial) in enumerate(actions):
            changed = direct.apply(kind, serial)
            if kind == "+":
                last = serial
                first = pilot.offer(serial)
            elif kind == "-":
                first = pilot.serve()
            else:
                first = pilot.retained(serial)
                self.assertEqual(first, pilot.recall(serial))
            self.assertEqual(changed, list(range(first, limit + 1)) if first else [])
            if step % period:
                continue
            frame = [None] * (1 + limit)
            for a, b, serial in pilot.heads():
                self.assertLessEqual(a, b)
                for k in range(a, b + 1):
                    self.assertIsNone(frame[k])
                    frame[k] = serial
            for k, store in enumerate(direct.stores):
                self.assertEqual(len(store), pilot.stock(k))
                self.assertEqual(frame[k], store[0] if store else None)
                self.assertEqual(store, [pilot.item(k, i) for i in range(len(store))])
                self.assertIsNone(pilot.item(k, len(store)))
            for key in set(direct.stores[-1]) | ({last} if last else set()):
                present = [k for k, store in enumerate(direct.stores) if key in store]
                self.assertEqual(pilot.retained(key), min(present) if present else None)

    def test_complete_small_words(self):
        # Have recalls target the first, middle and last arrivals, even
        # when one was already recalled, served or refused by every queue.
        for word in product("+-acb", repeat=7 if DEEP else 5):
            actions = [("+", 1)]
            total = 1
            for token in word:
                if token == "+":
                    total += 1
                actions.append((token, total) if token in "+-" else
                               ("x", {"a": 1, "c": (total + 1) // 2, "b": total}[token]))
            self.check_stream(3, actions, period=1 if not DEEP else 3)

    def test_variable_lifetimes_at_binary_boundaries(self):
        rng = Random(271144)
        for limit in (1, 2, 3, 7, 8, 9, 16, 31, 33):
            actions, keys = [], []
            for i in range(1, 1801 if DEEP else 241):
                op = rng.choice("++++--xx") if keys else "+"
                if op == "+":
                    # Include large gaps and carry into the top serial bit.
                    keys.append((i << 52) + rng.randrange(1 << 51) + (1 << 63) * (i > 119))
                pos = rng.choice(keys[-2*limit:]) if op == "x" else keys[-1]
                actions.append((op, pos))
            self.check_stream(limit, actions, period=53 if DEEP else 47)

    def test_sparse_bounds_and_rejection(self):
        for bad in (0, -1, 1 << 32, True, 8.0):
            self.assertRaises(ValueError, shelf.Shelves, bad)
        c = shelf.Shelves((1 << 32) - 1)
        self.assertEqual(c.offer(1), 1)
        self.assertEqual(c.offer(shelf.SERIAL_MAX), 2)
        for action, arg in ((c.offer, 2), (c.offer, 1 << 64), (c.recall, False),
                            (c.recall, 1 << 64), (c.retained, 0), (c.stock, 1 << 32),
                            (c.item, -1)):
            self.assertRaises(ValueError, action, arg)
        self.assertEqual(list(c.heads()), [(1, (1 << 32) - 1, 1)])
        self.assertEqual(c.item(c.limit, 1), shelf.SERIAL_MAX)
        self.assertEqual(c.serve(), 1)
        self.assertEqual(c.recall(shelf.SERIAL_MAX), 2)
        self.assertIsNone(c.recall(1))
        self.assertIsNone(c.serve())
        self.assertEqual((c._live, c._stock, c._ids), ({}, {}, {}))

    def test_changed_identity_is_not_an_admission_bit(self):
        c = shelf.Shelves(4)
        self.assertEqual((c.offer(1), c.offer(2), c.serve(), c.offer(3)), (1, 2, 1, 1))
        self.assertEqual(list(c.heads()), [(1, 1, 3), (2, 4, 2)])
        self.assertEqual(c.serve(), 1)
        self.assertEqual(c.retained(3), 2)
        self.assertEqual(c.recall(3), 2)
        self.assertIsNone(c.recall(3))

    def test_fixed_length_state_bounds(self):
        # Independent big-integer check of the two counts in retention.md.
        # G has exponential generating function exp(x) (1+x)^U.
        u = 1 << 64
        previous, current, lower_product = 1, 1 + u, u - 1
        for k in range(1, 4097 if DEEP else 51):
            length = k + 1
            previous, current = current, (u + 1 - k) * current + k * previous
            lower_product, rem = divmod(lower_product, u - k)
            self.assertEqual(rem, 0)
            lower_product *= (u - 2*k) * (u - 2*k - 1)
            high, rem = divmod(current - 1, length)
            self.assertEqual(rem, 0)
            low, rem = divmod(lower_product, length)
            self.assertEqual(rem, 0)
            if k <= 50:
                self.assertEqual(high, sum(comb(k, n) * (perm(u, n+1) // (n+1))
                                           for n in range(k+1)))
                self.assertEqual(low, perm(u - length, length) // length)
            if k == 1:
                low = u * (u + 1) // 2
            need = 64 * length - (length.bit_length() - 1 if k > 1 else 0)
            self.assertLessEqual(low, high)
            self.assertEqual((low - 1).bit_length(), need, k)
            self.assertEqual((high - 1).bit_length(), need, k)

    def test_many_head_switches_and_holes(self):
        limit = 12
        actions = []
        key = 0
        for n in range(limit, 0, -1):
            for _ in range(n):
                key += 1
                actions.append(("+", key))
            actions.extend([("-", None)] * (n-1))
        actions.extend([("x", key - i) for i in (3, 0, 6, 3)])
        actions.extend([("-", None)] * limit)
        self.check_stream(limit, actions)

    def test_rejected_offer_is_part_of_the_calendar(self):
        def run(policy):
            return perishable.Runner(policy, perishable.PAIR).advance(56)
        rows = run(perishable.Policy(rack=3))
        ordinary = run(perishable.Policy(rack=4))
        blocked = run(perishable.Policy(rack=4, blocked=39, vote="no"))
        self.assertEqual((ordinary[38].freight, blocked[38].freight), ("overflow", "blocked"))
        self.assertEqual([(h.opening, h.used, h.hooks) for h in ordinary],
                         [(h.opening, h.used, h.hooks) for h in blocked])
        with self.assertRaises(ValueError):
            perishable._trial(rows, False, blocked)

    def test_ordered_expiry_can_encode_every_rank_permutation(self):
        # Plan using literal queues alone. With all stores full, expiring
        # the oldest then offering preserves ranks in fixed circular slots.
        # Serving then offering at rank m moves m to the first lower rank
        # clockwise. Other lower ranks may move. All higher ranks stay put.
        for k in range(1, 7 if DEEP else 6):
            for target in permutations(range(1, k + 1)):
                direct = Direct(k)
                pilot = shelf.Shelves(k)
                for i in range(1, k + 1):
                    direct.apply("+", i)
                    pilot.offer(i)
                retired = 0
                for m in range(k, 1, -1):
                    # One lap finds m, at most one more places it. Pad
                    # with rotations so the surviving IDs are identical.
                    for step in range(2 * k):
                        retired += 1
                        at_m = (direct.stores[m][0] == retired
                                and direct.stores[m - 1][0] != retired)
                        serve = at_m and target[step % k] != m
                        changed = direct.apply("-" if serve else "x", retired)
                        first = pilot.serve() if serve else pilot.recall(retired)
                        self.assertEqual(first, changed[0])
                        direct.apply("+", retired + k)
                        self.assertEqual(pilot.offer(retired + k), first)
                self.assertEqual(retired, 2 * k * (k - 1))
                ids = range(retired + 1, retired + k + 1)
                for size, queue in enumerate(direct.stores):
                    self.assertEqual(queue, [i for i, r in zip(ids, target) if r <= size])
                self.assertEqual(tuple(pilot.retained(i) for i in ids), target)
                # One common ordered expiration distinguishes every pair.
                self.assertEqual(tuple(pilot.recall(i) for i in ids), target)

    def test_every_harvest_fixed_offers(self):
        rows = perishable.Runner(perishable.Policy(rack=3), perishable.PAIR).advance(56)
        panels = perishable.study()
        for broken, title in enumerate(("plain", "recall")):
            result = panels[title]
            self.assertEqual(len(result["frames"]), len(rows))
            for k in range(59):
                rack, given = [-1, 0][:k], 0
                for row, shot in zip(rows, result["frames"]):
                    day = row.turn
                    expired = any(day - n > 6 for n in rack)
                    rack = [n for n in rack if day - n <= 6]
                    recalled = bool(broken and day == 40 and 37 in rack)
                    if recalled:
                        rack.remove(37)
                    before = list(rack)
                    pick = rack.pop(0) if rack and row.demand == 2 else None
                    given += int(pick is not None)
                    offered = row.freight in ("overflow", "stored") and len(rack) < k
                    if offered:
                        rack.append(day)
                    for action, changed in (("expired", expired), ("recall", recalled),
                                            ("offer", offered)):
                        threshold = shot[action]
                        self.assertEqual(threshold is not None and threshold <= k, changed,
                                         (title, k, day, action))
                    if k in panels["sizes"]:
                        j = panels["sizes"].index(k)
                        self.assertEqual((before, pick, rack),
                                         (shot["before"][j], shot["used"][j], shot["after"][j]))
                    self.assertEqual(pick is not None, shot["first"] is not None and shot["first"] <= k)
                self.assertEqual(result["served"][k], given)
        self.assertEqual((panels["plain"]["minimum"], panels["recall"]["minimum"]), (4, 5))
        self.assertEqual(panels["plain"]["expired"], [[46, 39, 5]])
        self.assertEqual(panels["recall"]["expired"], [])
        self.assertEqual(panels["recall"]["frames"][39]["recall"], 2)
        self.assertEqual(panels["recall"]["frames"][43]["used"][2], 39)


if __name__ == "__main__":
    if "--deep" in sys.argv:
        DEEP = True
        sys.argv.remove("--deep")
    unittest.main()
