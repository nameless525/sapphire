#!/usr/bin/env python3
"""Lost launch reports. Print a Studio witness, or emit a complete Rust sweep."""
import argparse
import json
from pathlib import Path
import sys

if __package__:
    from . import silence as s
else:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from afternoon import silence as s


def inspect(lag, lost, fixed):
    keys = s.bottleneck(lag, lost, fixed=fixed)
    rows = tuple(s.holds.play(*k) for k in keys)
    earliest, common = s.conflict(rows, lag, lost)
    if earliest != s.deadline(lag, lost, fixed=fixed):
        raise ValueError("unexpected deadline")
    return dict(lag=lag, lost=lost, reports=common,
                earliest=earliest, same_through=None if earliest is None else earliest-1,
                examples=[dict(request=q, duration=d, launch=h.launch,
                               missing=[tool for k, tool in enumerate(s.day.TOOLS)
                                        if not h.stock() >> k & 1])
                          for h, (q, d) in zip(rows, keys)])


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--fixed", action="store_true", help="only 528-tick holds or no hold")
    p.add_argument("--cases", action="store_true", help="all queries for silence.rs")
    p.add_argument("--lag", type=int)
    p.add_argument("--lost", type=int)
    args = p.parse_args()
    try:
        if args.cases:
            if args.lag is not None or args.lost is not None:
                p.error("choose --cases or an individual scene")
            print(*s.cases(s.sweep(), fixed=args.fixed), sep="\n")
        else:
            print(json.dumps(inspect(84 if args.lag is None else args.lag,
                                     2 if args.lost is None else args.lost,
                                     args.fixed), indent=2))
    except ValueError as error:
        p.error(str(error))


if __name__ == "__main__":
    main()
