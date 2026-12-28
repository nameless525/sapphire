"""Compare full Luau edit batches with and without published reference reuse."""
import argparse
from contextlib import nullcontext
import gc
import json
from pathlib import Path
from statistics import median
import sys
from tempfile import TemporaryDirectory
from time import perf_counter_ns
import tracemalloc
from unittest.mock import patch

if __package__ and "." in __package__:
    from .. import m7_api as api, m7_needs as needs
else:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    import m7_api as api
    import m7_needs as needs


def published(self, name):
    return api.starter(name).rstrip("\n")


def reference(self, name, source):
    return needs.parse(source, binary=self.binary, edit=True)


def cases(work):
    def edits(name, old, pattern, first, phase=None, reason=None, *, count=16):
        source = api.starter(name)
        if source.count(old) != 1:
            raise ValueError(f"expected one {old!r} in {name}")
        rows = []
        for n in range(first, first + count):
            new = pattern.format(n)
            if new == old:
                raise ValueError(f"unchanged {name} edit")
            path = work / f"{name}-{phase}-{n}.luau"
            path.write_text(source.replace(old, new), encoding="utf-8")
            rows.append((name, path, phase, reason and reason.format(n)))
        return rows

    clean, shifted = [], []
    for name in api.RUNTIME_STARTERS:
        source = api.starter(name)
        path = work / f"{name}.luau"
        path.write_text(source, encoding="utf-8")
        clean.append((name, path, None, None))
        # Move every call down one line, forcing a distinct reference for each file.
        directive, mode, body = source.split("\n", 2)
        path = work / f"shifted-{name}.luau"
        path.write_text(f"{directive}\n{mode}\n\n{body}", encoding="utf-8")
        shifted.append((name, path, None, None))
    surge = edits("surge", "max_hits = 8", "max_hits = {}", 9)
    knell = edits("sim", "ev.phase == 1", "ev.phase == {}", 2)
    quest = edits("quest", "max_instances = 1", "max_instances = {}", 2, count=4)
    receipts = edits("receipts", "max_dist_m = 20", "max_dist_m = {}", 21, count=4)
    scene = edits("scene", "sequence, 1.0)", "sequence, 1.{:02d})", 1, count=4)
    pilot = edits("surge", "max_hits = 8", "max_hits = {}", 65, "pilot", "max_hits")
    strict = edits("sim", "ev.health", "ev.heath{}", 1, "strict", "'heath{}'")

    def interleave(*groups):
        return [row for group in zip(*groups) for row in group][:16]

    return {
        "one Surge": surge[:1], "one Knell": knell[:1],
        "published": clean, "all shifted": shifted,
        "Surge": surge, "Knell": knell,
        "Sim + Stage": interleave(surge, quest, receipts, scene),
        "pilot errors": pilot, "strict errors": strict,
        "mixed results": interleave(surge, pilot, strict, knell),
    }


def run(rows, analyzer, cached):
    jobs = [(name, path) for name, path, _, _ in rows]
    control = patch.multiple(needs.EditSession, published=published, reference=reference,
                             prime=lambda *_: None)
    with nullcontext() if cached else control:
        start = perf_counter_ns()
        result = needs.batch(jobs, analyzer)
        elapsed = perf_counter_ns() - start
    if len(result["results"]) != len(rows) or result["ok"] != all(r[2] is None for r in rows):
        raise ValueError("unexpected batch size or success flag")
    for (name, path, phase, reason), row in zip(rows, result["results"]):
        if (row["starter"] != name or row["source"] != str(path) or row.get("phase") != phase
                or row["ok"] != (phase is None) or bool(row["diagnostics"]) != bool(phase)
                or reason and reason not in row["diagnostics"][0]["message"]):
            raise ValueError(f"unexpected result for {path.name}: {row}")
    return json.dumps(result, indent=2), elapsed / 1e6


def retention():
    # Exercise the complete set of published trees after parser verification.
    session = needs.EditSession()
    _ = session.binary
    tracemalloc.start()
    try:
        for name in api.RUNTIME_STARTERS:
            session.reference(name, session.published(name))
        gc.collect()
        live = tracemalloc.get_traced_memory()[0]
        del session
        gc.collect()
        released = live - tracemalloc.get_traced_memory()[0]
    finally:
        tracemalloc.stop()
    documents = {spec.source for spec in api.RUNTIME_STARTERS.values() if spec.select}
    print(f"{len(documents)} designs and {len(api.RUNTIME_STARTERS)} trees released "
          f"about {released / 1024:.1f} KiB of traced Python allocations")


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--analyzer", required=True, help="trusted Luau 0.740 luau-analyze")
    parser.add_argument("--pairs", type=int, default=8)
    parser.add_argument("--check-only", action="store_true")
    args = parser.parse_args()
    if args.pairs < 7:
        parser.error("use at least seven pairs")
    with TemporaryDirectory() as folder:
        batches = cases(Path(folder))
        expected = {}
        for label, rows in batches.items():
            expected[label], _ = run(rows, args.analyzer, False)
            if run(rows, args.analyzer, True)[0] != expected[label]:
                raise ValueError(f"{label} warm-up results differ")
        print(f"Full results match for {len(batches)} batches, {sum(map(len, batches.values()))} requests")
        if not args.check_only:
            print("batch          files  uncached ms   cached ms   paired saving   wins")
            for label, rows in batches.items():
                samples = ([], [])
                for trial in range(args.pairs):
                    for cached in (trial % 2, 1 - trial % 2):
                        result, ms = run(rows, args.analyzer, cached)
                        if result != expected[label]:
                            raise ValueError(f"{label} pair {trial + 1} results differ (cached={cached})")
                        samples[cached].append(ms)
                a, b = samples
                savings = [100 * (1 - y / x) for x, y in zip(a, b)]
                print(f"{label:<14} {len(rows):5} {median(a):12.3f} {median(b):11.3f} "
                      f"{median(savings):14.1f}%   {sum(s > 0 for s in savings)}/{args.pairs}", flush=True)
    retention()


if __name__ == "__main__":
    main()
