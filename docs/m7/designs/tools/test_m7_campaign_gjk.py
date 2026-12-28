"""Independently reconcile the cold-cache proof with the original Parry records."""
import ast
from collections import Counter
from pathlib import Path
import re
from statistics import median
import sys
import unittest

if __package__:
    from .jolt.support_y.gjk import verify
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from jolt.support_y.gjk import verify


def fields(line):
    return dict(token.split("=") for token in line.split())


class ColdEndpointCache(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.lines = verify.retained_cold().decode("ascii").splitlines()

    def test_counts_from_ordered_endpoint_groups(self):
        for name in ("first.txt", "second.txt"):
            self.assertEqual(self.lines[0], (verify.HERE / name).read_text().splitlines()[0])
        lengths, by_cost = Counter(), Counter()
        calls = transforms = no_gain = 0
        for line in self.lines:
            if not line.startswith("sequence="):
                continue
            group = fields(line)
            keys, n, rows = group["sequence"], int(group["transforms"]), int(group["rows"])
            self.assertRegex(keys, "^[ab]+$")
            self.assertEqual(n, len(set(keys)))
            self.assertGreater(rows, 0)
            by_cost[n] += rows
            lengths[len(keys)] += rows
            calls += len(keys) * rows
            transforms += n * rows
            if len(keys) == n:
                no_gain += rows
        self.assertEqual(lengths, {2: 6693, 3: 45835, 4: 3635, 5: 4, 10: 2})
        self.assertEqual(by_cost, {1: 7365, 2: 48804})
        self.assertEqual((calls, transforms, no_gain), (165471, 104973, 2818))
        summary = fields(self.lines[-1])
        self.assertEqual([int(summary[k]) for k in ("rows", "supports", "transforms", "hits")],
                         [sum(lengths.values()), calls, transforms, calls - transforms])
        self.assertEqual([int(summary[k]) for k in ("payload_bytes", "mask_bytes", "slots_bytes",
                                                   "mover_bytes", "memo_bytes")], [24, 1, 28, 32, 64])

    def test_stock_differences_cover_every_returned_field(self):
        changes = [0] * 4
        rows = []
        for line in self.lines:
            if not line.startswith("stock_diff "):
                continue
            match = re.fullmatch(r"stock_diff row=(\d+) split=Closest(\(.*\)) stock=Closest(\(.*\))", line)
            self.assertIsNotNone(match)
            rows.append(int(match[1]))
            split, stock = map(ast.literal_eval, match.groups()[1:])
            for result in (split, stock):
                self.assertEqual(len(result), 4)
                self.assertEqual([len(v) for v in result[:3]], [3, 3, 3])
            for i, (a, b) in enumerate(zip(split, stock)):
                changes[i] += a != b
        self.assertEqual(rows, [996, 5834, 41884, 50226, 52949, 53015, 53981, 54154, 54637])
        self.assertEqual(changes, [7, 8, 9, 3])

    def test_no_reuse_and_underflow_controls(self):
        controls = [fields(s[8:]) for s in self.lines if s.startswith("control ")]
        self.assertEqual([(c["h"], c["sequence"]) for c in controls],
                         [("1", ""), ("1", "a"), ("1", "bbb"), ("1", "ba"),
                          ("1", "abab"), ("0.001", "bab")])
        for case in controls:
            self.assertEqual(int(case["calls"]), len(case["sequence"]))
            self.assertEqual(int(case["transforms"]), len(set(case["sequence"])))

    def test_retained_native_pairs(self):
        sizes = Counter()
        for line in self.lines:
            if line.startswith("sequence="):
                row = fields(line)
                keys = row["sequence"]
                bucket = ("same" if len(set(keys)) == 1 else
                          "mixed4plus" if len(keys) >= 4 else f"mixed{len(keys)}")
                sizes[bucket] += int(row["rows"])
        sizes["all"] = sum(sizes.values())
        records = list(verify.retained_timings())
        self.assertEqual(len(records), 2)
        for run, log in enumerate(records):
            summary, header, *rows = log.splitlines()
            self.assertEqual(summary, self.lines[0])
            self.assertEqual(header, "group,pair,rows,reps,axis_ns,cold_ns")
            self.assertEqual(len(rows), len(sizes) * 16)
            for group, count in sizes.items():
                data = [tuple(map(int, row.split(",")[1:])) for row in rows
                        if row.startswith(group + ",")]
                reps = -(-(56169 * 8) // count)
                self.assertEqual([row[:3] for row in data], [(i, count, reps) for i in range(16)])
                self.assertTrue(all(0 < w < y for *_, y, w in data))
                if group == "all":
                    y, w, savings = zip(*[(a/count/reps, b/count/reps, 100*(1-b/a))
                                          for *_, a, b in data])
                    self.assertEqual((round(median(y), 3), round(median(w), 3),
                                      round(median(savings), 2), round(min(savings), 2),
                                      round(max(savings), 2)),
                                     [(77.143, 59.212, 23.43, 22.64, 24.27),
                                      (77.272, 59.058, 23.62, 22.85, 41.18)][run])


if __name__ == "__main__":
    unittest.main()
