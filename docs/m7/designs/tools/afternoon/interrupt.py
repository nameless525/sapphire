#!/usr/bin/env python3
"""Audit an earlier release of the supply crossing. No engine or campaign writes."""
import argparse
import json
from pathlib import Path
import sys

if __package__:
    from . import holds as h, questions
else:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from afternoon import holds as h, questions

DATA = Path(__file__).with_name("crossings.js")


def report(request=0, duration=516, delay=400):
    actual = h.play(request, duration)
    batches = h.batches()
    batch, = [b for b in batches if b.first <= request <= b.last and
              b.end == max(b.clear, request) + duration]
    if actual != batch.row:
        raise ValueError("different launch histories")

    def policy(pick, at=h.day.SIGN):
        edited = delayed = ticks = peak = moved = 0
        counts = {}
        example = None
        rows = set()
        for b in batches:
            row = pick(b)
            rows.add(row)
            if b is batch:
                example = dict(launch=row.launch, stops=row.stop, flag_tick=at,
                               flag=row.launch[3] <= at,
                               missing=[name for i, name in enumerate(h.day.TOOLS)
                                        if not row.stock() >> i & 1])
            late, extra, changed = h.displacement(b.row, row)
            edited += b.weight * (changed > 0)
            delayed += b.weight * late
            moved += b.weight * changed
            ticks += b.weight * extra
            peak = max(peak, *(y-x for x, y in zip(b.row.launch, row.launch)))
            key = "+".join(name for i, name in enumerate(h.day.TOOLS)
                           if not row.stock() >> i & 1) or "none"
            counts[key] = counts.get(key, 0) + b.weight
        return dict(example=example, shortages=counts, changed_mornings=edited,
                    people_moved=moved, people_delayed=delayed, extra_ticks=ticks,
                    peak_individual_delay=peak, one_slot_windows=h.scan(rows))

    def post(advice):
        return dict(earliest=h.cutoff(delay, advice=advice),
                    critical_pair=h.bottleneck(delay, advice=advice))

    cost = None
    if h.cutoff(delay) is not None:
        queries, depth = questions.metrics(questions.tree(delay))
        cost = dict(fixed_comparisons=len(queries), retrospective_reads=depth)
    return dict(request=request, duration=duration, histories=sum(b.weight for b in batches),
                batches=len(batches), transcripts=len(h.histories()), link_delay=delay, exact_bulletin=cost,
                report=post(False), advice=post(True), original=policy(lambda b: b.row),
                redirect=policy(h.divert), retain_lap=policy(lambda b: h.retain(b, 1644)),
                peak=policy(h.retime, 792),
                fewest=policy(lambda b: h.retime(b, peak=False), 792))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    for mode in ("check", "write", "cases"):
        group.add_argument("--"+mode, action="store_true")
    parser.add_argument("--request", type=int)
    parser.add_argument("--duration", type=int)
    parser.add_argument("--delay", type=int)
    args = parser.parse_args()
    try:
        scene = {k: v for k, v in vars(args).items() if type(v) is int}
        if not (args.check or args.write or args.cases):
            print(json.dumps(report(**scene), indent=2))
        elif scene:
            parser.error("scene controls are for individual reports")
        elif args.cases:
            print(*h.clock_cases(), sep="\n")
        elif args.write:
            DATA.write_bytes(h.display().encode("utf-8"))
        elif DATA.read_bytes() != h.display().encode("utf-8"):
            parser.error("stale Studio data")
    except (ValueError, OSError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
