"""A 703.5-day witness across positive interface prices. Run with python3 -B designs/tools/test_m7_positive_split.py."""
from pathlib import Path
import sys
import unittest

if __package__:
    from . import m7, m7_staffing as staffing
    from .m7_positive_split import witness
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7
    import m7_staffing as staffing
    from m7_positive_split import witness


class PositiveSplitTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.packages, gates, scenarios, _, _ = m7.parse()
        edges, cls.phase, _, _ = m7.graph(cls.packages, gates, scenarios)
        cls.joined = m7.release_barriers(edges, cls.phase)

    def test_lower_bound_for_every_positive_split(self):
        # Moving effort between A and B1–S cannot change their combined work.
        # D0 and I11 each occupy just one owner. After D0 at most four jobs
        # can start in the first tick, even with the earliest interfaces.
        a = self.joined["A.receipt"]
        prefix = self.joined["H.ready"]
        self.assertEqual({k for k in a if not self.joined[k]}, {"D0"})
        self.assertEqual(m7.reachable(["I11"], self.joined), a)
        self.assertEqual({k for k in a if self.joined[k] == {"D0"}}, {"I0", "ED12", "ED13", "ED14"})
        for key in m7.PARTS:
            parent = key.split(".")[0]
            self.assertEqual(key in prefix, parent in prefix)
            self.assertNotIn(parent, a | {"L32", "L34", "L35", "L36"})
        budget = staffing.durations(self.packages, self.joined)
        work = sum(budget[k] for k in prefix)
        idle = 4 * (budget["D0"] + budget["I11"]) + 1
        self.assertEqual((work, idle), (6544, 77))
        self.assertEqual((work + idle + 4) // 5, 1325)

        # The capacity bound alone misses the new A bottleneck. Only
        # R3.mobile, I20.capture and Q7.first_pair move effort from the middle into A.
        # The first two cost x together, on a path parallel to I10. The third, q, lies beside both.
        transfers = {"R3.mobile", "I20.capture", "Q7.first_pair"}
        self.assertEqual(a & m7.PARTS.keys(), transfers)
        middle_work = sum(budget[k] for k in prefix - a)
        self.assertEqual(middle_work, 6235)
        common = ["D0", "I0", "D1", "D3", "I9"]
        for branch in (["I10"], ["R2", "R3.mobile", "I20.capture"]):
            path = common + branch + ["I11"]
            for prev, key in zip(path, path[1:]):
                self.assertIn(prev, self.joined[key])
        fixed = sum(budget[k] for k in common + ["I11"])
        # Q7 keeps a tick of its own, so the first pair takes the rest at most.
        pair = budget["Q7"] - 1
        self.assertEqual((fixed, budget["I10"], budget["R2"], pair), (82, 11, 1, 4))
        # With elapsed ticks T for A and M for the middle, 5(T+M) is
        # at least 4T + (T-x) - q + 6235. The two paths above bound T and T-x.
        prefix_floor = (4 * (fixed + budget["I10"]) + fixed + budget["R2"] - pair + middle_work + 4) // 5
        self.assertEqual(prefix_floor, 1338)

        chain = ["H.ready", "L32", "L33.stet_schema", "L34", "L35", "L36"]
        for prev, key in zip(chain, chain[1:]):
            self.assertIn(prev, self.joined[key])
        # L33.stet_schema needs at least one tick at every positive price.
        h = sum(budget[k] for k in chain) + 1
        self.assertEqual(h, 68)
        self.assertEqual(prefix_floor + h, 1406)

    def test_each_charged_interface_must_leave_a_positive_residual(self):
        for key, days in (("R3", 4.0), ("I20", 0.5), ("Q7", 1.5), ("L22", 1.0)):
            packages = dict(self.packages)
            packages[key] = dict(packages[key], baseline_days=days)
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, f"{key} needs a positive residual"):
                witness(packages, self.joined, self.phase)

    def test_original_prices_reproduce_the_pre_integration_minimum(self):
        # Keep the earlier proof reproducible against the frozen estimates.
        original = {k: dict(row, baseline_days=row["original_days"]) for k, row in self.packages.items()}
        ticks = staffing.durations(original, self.joined)
        prefix = self.joined["H.ready"]
        work = sum(ticks[k] for k in prefix)
        idle = 4 * (ticks["D0"] + ticks["I11"]) + 1
        tail = sum(ticks[k] for k in ("L32", "L34", "L35", "L36")) + 1
        self.assertEqual((work, idle, tail), (3971, 29, 33))
        # A's longest path bounds more than capacity. I20.capture is on it. R3.mobile and Q7.first_pair aren't, and
        # each can take all but a tick of its package.
        path = ["D0", "I0", "I1", "I4", "I5", "D5", "D6", "I20.capture", "I11"]
        for prev, key in zip(path, path[1:]):
            self.assertIn(prev, self.joined[key])
        fixed = sum(ticks[k] for k in path if k != "I20.capture")
        middle_work = sum(ticks[k] for k in prefix - self.joined["A.receipt"])
        moved = ticks["R3"] - 1 + ticks["Q7"] - 1
        self.assertEqual((fixed, middle_work, moved), (40, 3813, 9))
        # With i ticks of I20.capture, 5(T+M) is at least 5(40+i) + 3813 - i - 9, least for i = 1.
        self.assertEqual((5 * (fixed + 1) + middle_work - 1 - moved + 4) // 5, 802)
        self.assertLess((work + idle + 4) // 5, 802)
        for k in m7.PARTS:
            ticks[k] = {"R3.mobile": 5, "Q7.first_pair": 2}.get(k, 1)
            ticks[k.split(".")[0]] -= ticks[k]
        self.assertEqual(sum(ticks.values()), 4016)
        self.assertTrue(all(ticks[k] > 0 for k in self.phase))

        def interval(keys):
            return {k: self.joined[k] & keys for k in keys}

        a = interval(self.joined["A.receipt"] | {"A.receipt"})
        # ED13 waits a tick for I0, or the foundation's own first jobs would wait for somebody free.
        a["ED13"] = a["ED13"] | {"I0"}
        children = staffing.successors(a)
        paths = m7.depths(children, set(a), ticks)
        rank = {k: (-paths[k][0], -ticks[k], k) for k in a}
        jobs = staffing.dispatch(a, ticks, 0, None, priority=rank)
        self.assertEqual(jobs["A.receipt"].end, 41)
        middle = interval((prefix - a.keys()) | {"H.ready"})
        seed, _ = staffing.receipt_schedule(middle, ticks, 41, self.phase)
        rank = {k: (j.start, j.owner) for k, j in seed.items() if j.owner}
        rank["BT3"], rank["SC9"] = rank["SC9"], rank["BT3"]
        jobs.update(staffing.dispatch(middle, ticks, 41, None, priority=rank))
        self.assertEqual(jobs["H.ready"].end, 802)
        jobs.update(staffing.dispatch(interval(self.phase.keys() - prefix), ticks, 802, None))
        self.assertEqual(staffing.verify(jobs, self.joined, ticks), 835)
        rows = staffing.phase_receipts(jobs, self.phase)
        self.assertEqual([rows[p]["receipt_ready_day"] for p in ("F", "L", "P", "Q", "R", "S", "H")],
                         [107.5, 145.5, 160.5, 212.0, 387.5, 401.0, 417.5])

    def test_witness_ends_one_tick_above_the_bound_and_preserves_each_parent_budget(self):
        ticks, jobs = witness(self.packages, self.joined, self.phase)
        # No schedule was found at the bound of 1406, and none was shown to be impossible.
        self.assertEqual(staffing.verify(jobs, self.joined, ticks), 1406 + 1)
        billed = dict.fromkeys(self.packages, 0)
        for key in self.phase:
            length = jobs[key].end - jobs[key].start
            self.assertGreaterEqual(length, 1, key)
            billed[key.split(".")[0]] += length
        self.assertEqual(billed, {k: 2 * v["baseline_days"] for k, v in self.packages.items()})
        self.assertEqual((ticks["R3.mobile"], ticks["I20.capture"], ticks["Q7.first_pair"]), (8, 1, 3))
        self.assertEqual((len(m7.PARTS), sum(ticks[k] for k in m7.PARTS), sum(billed.values())), (75, 84, 6628))
        self.assertEqual((jobs["A.receipt"].end, jobs["H.ready"].end), (94, 1339))
        # All but two of the middle's half-days are filled.
        self.assertEqual(sum(ticks[k] for k, p in self.phase.items() if p not in ("A", "H")), 5 * (1339 - 94) - 2)
        self.assertLessEqual(max(jobs[k].end for k in ("LC0", "ED7", "GK0")),
                             min(jobs[f"LC{i}"].start for i in range(1, 18)))
        self.assertIn("AK15", self.joined["AK14"])
        self.assertLessEqual(jobs["AK15"].end, jobs["AK14"].start)
        rows = staffing.phase_receipts(jobs, self.phase)
        self.assertEqual([rows[p]["receipt_ready_day"] for p in ("F", "L", "P", "Q", "R", "S", "H")],
                         [205.5, 274.0, 323.5, 385.0, 663.5, 669.5, 703.5])
        self.assertIn("V1–V4 are ready on days 205.5, 274.0, 323.5 and 669.5.",
                      (m7.D / "m7-schedule.md").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
