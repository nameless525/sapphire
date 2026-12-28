"""D24 incremental restore search cost against fresh unsigned-ID replay."""
from itertools import product
import unittest

if __package__:
    from .test_m7_resident_map import CAP, DA, MC, Denied, Meter, Projection, colliders
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_resident_map import CAP, DA, MC, Denied, Meter, Projection, colliders


def upper(n, run):
    q, r = divmod(n, run)
    return q * run * (run + 1) // 2 + r * (r + 1) // 2


class Tracked(Projection):
    """Only change the private ledger after a successful operation."""
    search = 0

    def adjust(self, delta):
        value = self.search + delta
        if not 0 <= value < 2**64:
            raise OverflowError("restore search")
        self.search = value

    def check_run(self, hole):
        self.gain = self.meter.used["probes"] - self.start
        super().check_run(hole)

    def insert(self, slot):
        self.start = self.meter.used["probes"]
        super().insert(slot)
        self.adjust(self.gain)

    def erase(self, key):
        start = self.meter.used["probes"]
        if not super().erase(key):
            return False
        # Ordered erase probes the lookup path, each shifted row and one stop.
        self.adjust(-(self.meter.used["probes"] - start - 1))
        return True


class LiabilityTests(unittest.TestCase):
    def test_all_small_homes_and_survivors(self):
        for homes in product(range(6), repeat=4):
            rows = range(5)
            t = Tracked(rows, 6, homes=homes)
            active = set()
            for slot in (4, 1, 3, 2, 1, 4, 2, 3):
                if slot in active:
                    self.assertTrue(t.erase(slot))
                    active.remove(slot)
                    self.assertFalse(t.erase(slot))
                else:
                    t.insert(slot)
                    active.add(slot)
                ref = Projection(rows, 6, homes=homes)
                self.assertEqual(t.buckets, ref.build(sorted(active)))
                self.assertEqual(t.search, ref.meter.used["probes"])
                image = "".join("x" if w else "." for w in t.buckets)
                longest = max(map(len, (image * 2).split(".")))
                self.assertLessEqual(t.search, upper(len(active), longest or 1))

    def test_private_batch_with_wrap_at_home_stop_and_slot_reuse(self):
        for size in (MC, DA):
            a, b, c, d, e = sorted(list(colliders(size, size - 1))[:5])
            stop = next(colliders(size, 2, 1))
            live = Tracked({CAP[size]: c, 2: b, 3: a, 4: stop}, size, run=4)
            live.build(live.owners)
            self.assertEqual(live.search, 7)
            opening = live.buckets.copy()

            def stage(meter, limit):
                t = Tracked(live.owners.copy(), size, run=4, buckets=live.buckets, meter=meter)
                t.search = live.search
                t.erase(b)  # Hit in two probes, shift c, stop at home.
                self.assertEqual((t.search, meter.used["probes"], meter.used["moves"]), (4, 4, 1))
                t.erase(stop)  # Stop at empty.
                self.assertEqual(t.search, 3)
                for slot, key in ((2, d), (4, e)):
                    t.owners[slot] = key
                    t.insert(slot)
                if t.search > limit:
                    raise Denied("restore")
                return t

            for meter, reason in ((Meter(probes=3), "probes"), (Meter(writes=2), "writes"),
                                  (Meter(), "restore")):
                with self.assertRaisesRegex(Denied, reason):
                    stage(meter, 9)
                self.assertGreater(meter.used["probes"], 0)
                self.assertEqual((live.buckets, live.search, live.owners[2]), (opening, 7, b))
            t = stage(Meter(), 10)
            ref = Projection(t.owners, size)
            self.assertEqual(t.buckets, ref.build(sorted(t.owners, key=t.owners.get)))
            self.assertEqual((t.search, ref.meter.used["probes"]), (10, 10))
            t.owners[5] = b
            with self.assertRaisesRegex(Denied, "run"):
                t.insert(5)
            self.assertEqual(t.search, 10)

    def test_tight_bound_remainder_and_checked_arithmetic(self):
        t = Tracked(range(8), 10, homes=(9, 9, 9, 3, 3, 3, 7), run=3)
        t.build(range(7, 0, -1))
        self.assertEqual(t.search, upper(7, 3))
        self.assertEqual(upper(CAP[DA], CAP[DA]), 5_000_050_000)
        for delta in (-t.search - 1, 2**64 - t.search):
            with self.assertRaises(OverflowError):
                t.adjust(delta)
            self.assertEqual(t.search, 13)


if __name__ == "__main__":
    unittest.main()
