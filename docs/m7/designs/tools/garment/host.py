"""Validate and summarize paired host samples. No subprocesses or timing here."""
import argparse
import csv
from collections import Counter, defaultdict
from itertools import permutations
from pathlib import Path
from statistics import median
import sys

HEADER = ("process", "task", "case", "sample", "iterations", "order",
          "a_ns", "b_ns", "c_ns", "d_ns")
CASES = ("cuff", "sleeves", "mobile", "primary", "street", "coat", "long", "shared", "steps", "twins")
TASKS = {"bind": CASES, "choose": CASES, "resolve": ("varied", "lift", "worn")}


def labels(task, case):
    if task == "resolve":
        return ("direct/run", "direct/carry", "table/run", "table/carry")
    if task == "choose":
        return ("exact", "single", "greedy", "dense")
    return ("peaks", "first", "adaptive") + (() if case == "twins" else ("product",))


def validated(rows):
    groups = defaultdict(list)
    counts = {}
    for row in rows:
        process, task, case, sample, iterations, order, *readings = row
        names = labels(task, case)
        arms = len(names)
        samples = groups[task, case, int(process)]
        n = int(iterations)
        if (int(sample) != len(samples)+1 or n <= 0 or counts.setdefault((task, case), n) != n
                or len(readings) != 4 or any(readings[arms:])):
            raise ValueError("bad batch " + str(row))
        measurements = tuple(int(value) for value in readings[:arms])
        if min(measurements) <= 0:
            raise ValueError("bad time " + str(row))
        samples.append((order, measurements))
    for task, cases in TASKS.items():
        for case in cases:
            arms = len(labels(task, case))
            orders = ["".join(o) for o in permutations("abcd"[:arms])]
            expected = Counter(orders * max(1, 12 // len(orders)))
            for process in range(1, 4):
                samples = groups[task, case, process]
                if Counter(k for k, _ in samples) != expected:
                    raise ValueError("missing or unbalanced " + str((task, case, process)))
    if len(groups) != 3 * sum(map(len, TASKS.values())):
        raise ValueError("extra series")
    return groups, counts


def summarize(rows):
    groups, counts = validated(rows)
    print("task case arm batches iterations median_us range_us faster_than_a slower_than_a "
          "paired_ratio_to_a paired_pct_saved_vs_a paired_pct_saved_by_a")
    for task, cases in TASKS.items():
        for case in cases:
            n = counts[task, case]
            batches = [values for i in range(1, 4) for _, values in groups[task, case, i]]
            for arm, name in enumerate(labels(task, case)):
                values = [row[arm]/(1000*n) for row in batches]
                wins = sum(row[arm] < row[0] for row in batches) if arm else "-"
                losses = sum(row[arm] > row[0] for row in batches) if arm else "-"
                ratios = [row[arm]/row[0] for row in batches]
                reduction = median(100*(1-r) for r in ratios)
                reverse = median(100*(1-1/r) for r in ratios)
                print(task, case, name, len(values), n, f"{median(values):.4f}",
                      f"{min(values):.4f}..{max(values):.4f}", wins, losses,
                      f"{median(ratios):.4f}", f"{reduction:.2f}", f"{reverse:.2f}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--combine", nargs=3, type=Path, metavar="RUN")
    mode.add_argument("--source", type=Path, default=Path(__file__).with_name("host.csv"))
    args = parser.parse_args()
    if args.combine:
        rows = []
        for process, path in enumerate(args.combine, 1):
            with path.open(encoding="ascii", newline="") as source:
                rows.extend(([str(process)] + row for row in csv.reader(source)))
        validated(rows)
        output = csv.writer(sys.stdout, lineterminator="\n")
        output.writerow(HEADER)
        output.writerows(rows)
    else:
        with args.source.open(encoding="ascii", newline="") as source:
            reader = csv.reader(source)
            if tuple(next(reader)) != HEADER:
                raise ValueError("wrong CSV header")
            summarize(reader)


if __name__ == "__main__":
    main()
