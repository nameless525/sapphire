"""Compare complete strict reports with two independent batching choices."""
import argparse
from contextlib import nullcontext
from itertools import permutations
import json
from pathlib import Path
from statistics import median
import sys
from tempfile import TemporaryDirectory
from time import perf_counter_ns
from unittest.mock import patch

if __package__ and "." in __package__:
    from .. import m7_api as api, m7_needs as needs
else:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    import m7_api as api
    import m7_needs as needs


FIRST = "sim stage witness scene quest surge atomic signal_hud consent receipts beacon whistle_input whistle saddle"


def cases(folder, diagnostics=False):
    def file(name, suffix="", transform=None):
        path = folder / f"{name}{suffix}.luau"
        source = api.starter(name)
        path.write_text(transform(source) if transform else source, encoding="utf-8")
        return name, path

    clean = [file(name) for name in FIRST.split()]
    remaining = [file(name) for name in api.RUNTIME_STARTERS if name not in FIRST.split()]

    def shift(source):
        strict, mode, body = source.split("\n", 2)
        return f"{strict}\n{mode}\n\n{body}"

    shifted = [file(name, "-shift", shift) for name, _ in clean + remaining]
    strict = file("sim", "-strict", lambda s: s.replace("ev.health", "ev.heath"))
    if diagnostics:
        changed = [file("sim", f"-{i}", lambda s: s.replace("ev.health", f"ev.heath{i}")) for i in range(14)]
        return {
            "clean": (clean, [None] * len(clean)),
            "one error": (clean[:-1] + [strict], [None] * 13 + ["strict"]),
            "mixed": (clean[:7] + changed[7:], [None] * 7 + ["strict"] * 7),
            "distinct": (changed, ["strict"] * len(changed)),
            "repeated": ([strict] * 14, ["strict"] * 14),
        }
    syntax = file("sim", "-syntax", lambda s: s + "\nlocal x = (")
    return {
        "two": (clean[:2], [None] * 2),
        "four": (clean[:4], [None] * 4),
        "original": (clean, [None] * len(clean)),
        "published": (clean + remaining, [None] * len(api.RUNTIME_STARTERS)),
        "shifted": (shifted, [None] * len(shifted)),
        "one error": (clean[:-1] + [strict], [None] * 13 + ["strict"]),
        "all errors": ([strict] * 14, ["strict"] * 14),
        "last syntax": (clean[:-1] + [syntax], [None] * 13 + ["pilot"]),
    }


def timed(jobs, analyzer, arm, workers=1):
    # A fresh session in every arm. Only the analyzer-only arm disables the parser fast path.
    control = patch.object(needs, "_group_trees", lambda *args, **kwargs: {}) if arm == 1 else nullcontext()
    with control:
        begin = perf_counter_ns()
        if arm == 0:
            session = needs.EditSession()
            results = [needs.check_example(name, path, analyzer, session=session) for name, path in jobs]
            report = dict(ok=all(row["ok"] for row in results), results=results)
        else:
            report = needs.batch(jobs, analyzer, jobs=workers)
        elapsed = perf_counter_ns() - begin
    return report, elapsed


def compare(samples, diagnostics=False):
    names = ["one", "four", "eight"] if diagnostics else ["individual", "analyzer", "both"]
    medians = {name: round(median(row[i] for row in samples) / 1e6, 3) for i, name in enumerate(names)}
    savings = {}
    for i in range(2):
        values = [100 * (1 - row[2] / row[i]) for row in samples]
        savings[names[i]] = dict(percent=round(median(values), 2), wins=sum(v > 0 for v in values))
    return dict(ms=medians, paired=savings, ns=samples)


def run(suite, analyzer, rounds, diagnostics=False):
    orders = list(permutations(range(3)))
    for label, (jobs, phases) in suite.items():
        reference, _ = timed(jobs, analyzer, 0)
        rows = reference["results"]
        if (len(rows) != len(jobs) or [row.get("phase") for row in rows] != phases or
                any((row["starter"], row["source"], row["ok"]) != (name, str(path), phase is None)
                    for row, (name, path), phase in zip(rows, jobs, phases))):
            raise ValueError(f"unexpected individual results for {label}: {rows}")
        samples = []
        for trial in range(-1, rounds):
            ns = [0] * 3
            for arm in orders[trial % len(orders)]:
                if diagnostics:
                    result, ns[arm] = timed(jobs, analyzer, 2, (1, 4, 8)[arm])
                else:
                    result, ns[arm] = timed(jobs, analyzer, arm)
                if result != reference:
                    raise ValueError(f"{label} arm {arm}, trial {trial} differed from individual checks")
            if trial >= 0:
                samples.append(ns)
        print(json.dumps(dict(case=label, files=len(rows), **compare(samples, diagnostics))), flush=True)


def dense(folder, analyzer):
    """Trace driver allocations on dense, still-valid files. Children are outside this counter."""
    import gc
    import tracemalloc
    src = api.starter("stage").rstrip("\n")
    for files in (2, 8, 16):
        values = (needs.m7_edit.LIMIT//files - len(src.encode()) - 15)//2
        path = folder / "dense.luau"
        path.write_text(src + "\nlocal _ = {" + "1,"*values + "}", encoding="utf-8")
        jobs = [("stage", path)] * files
        baseline, _ = timed(jobs, analyzer, 0)
        if not baseline["ok"]:
            raise ValueError("dense control must pass strict analysis")
        # Keep session cache and analyzer scheduling the same in the two arms.
        peaks = [[], []]
        for trial in range(4):
            for i in (trial % 2, 1 - trial % 2):
                gc.collect()
                tracemalloc.start()
                try:
                    result, _ = timed(jobs, analyzer, i + 1)
                    peaks[i].append(tracemalloc.get_traced_memory()[1])
                finally:
                    tracemalloc.stop()
                if result != baseline:
                    raise ValueError("dense results differ from single-file checks")
        print(json.dumps(dict(files=files, source_bytes=path.stat().st_size * files,
                              separate_peak_bytes=peaks[0], capped_peak_bytes=peaks[1])), flush=True)

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--analyzer", required=True, help="trusted Luau 0.740 luau-analyze")
    parser.add_argument("--rounds", type=int, default=12)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--memory", action="store_true", help="trace Python peak bytes for 4 dense pairs")
    mode.add_argument("--diagnostics", action="store_true",
                    help="compare complete strict batches allowing 1, 4 and 8 simultaneous rechecks")
    args = parser.parse_args()
    if args.rounds < 6 or args.rounds % 6:
        parser.error("use a positive multiple of six for balanced arm order")
    with TemporaryDirectory() as folder:
        if args.memory:
            dense(Path(folder), args.analyzer)
        else:
            run(cases(Path(folder), args.diagnostics), args.analyzer, args.rounds, args.diagnostics)
