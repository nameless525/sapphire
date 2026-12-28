#!/usr/bin/env python3
"""Replay one winter, compare outcomes, or explain a Valley decision in Studio."""
import argparse
import json
from pathlib import Path
import sys

if __package__:
    from . import valley
    from .valley import coverage, kettle, regulars, review
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import valley
    from valley import coverage, kettle, regulars, review


def index(raw):
    n = int(raw)
    if not 0 <= n < review.SIZE:
        raise argparse.ArgumentTypeError(f"case number must be in 0..{review.SIZE - 1}")
    return n


def parse(argv):
    ap = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    sub = ap.add_subparsers(dest="command", required=True)
    case = sub.add_parser("case", help="read the confirmed cut at the end of a date")
    case.add_argument("index", type=index)
    case.add_argument("--day", type=int, choices=range(1, 11), default=10)
    case.add_argument("--as", dest="reader", choices=("studio", *review.READERS), default="studio",
                      help="emit only this reader's projection, default is privileged Studio")
    scan = sub.add_parser("sweep", help="count matched pairs across one full experimental design")
    scan.add_argument("--expanded", action="store_true", help="all 8,192 cases instead of the first 1,024")
    cover = sub.add_parser("cover", help="find a minimum set of replays covering local winter inputs")
    cover.add_argument("--verify", action="store_true", help="compare every stage with all 8,192 dated replays")
    cover.add_argument("--proof", action="store_true", help="include each input, witness and disjoint bound")
    cover.add_argument("--contrasts", action="store_true",
                       help="extend these cases to show every completion effect and every joint ending")
    cover.add_argument("--joint", action="store_true",
                       help="also minimize all three objectives together, free to replace the local cases")
    why = sub.add_parser("why", help="project minimal reasons and reversals across all 8,192 cases")
    why.add_argument("index", type=index)
    why.add_argument("--evidence", action="store_true",
                     help="also replay this case and show Studio evidence for all four freight dates")
    why.add_argument("--fixed", action="append", choices=review.NAMES, default=[],
                     help="do not change this input when seeking reversals, repeatable")
    for q in (scan, why):
        q.add_argument("--verify", action="store_true", help="also check each final cut by reference replay")
        q.add_argument("--goal", choices=review.GOALS, default="complete")
    sub.add_parser("reply", help="one resend, with and without a timely authorized answer")
    sub.add_parser("stock", help="follow the displaced baskets and test every installation date")
    sub.add_parser("recall", help="trace expiry and a targeted recall across all rack sizes")
    tea = sub.add_parser("kettle", help="replay a week at the quay through day seven at noon")
    tea.add_argument("--change", action="append", choices=kettle.NAMES, default=[],
                     help="change one fact or decision from the ordinary opening, repeatable")
    tea.add_argument("--as", dest="reader", choices=("Studio", "Lise", "Kit", "Yuni", "Nell", "Player"),
                     default="Studio", help="limit to one reader, default is the private experiment")
    lab = sub.add_parser("lab", help="replay all ten dates of every case and verify the offline lab")
    lab.add_argument("--write", action="store_true", help="replace winter.js after verification")
    return ap.parse_args(argv)


def run(args):
    if args.command == "kettle":
        mask = sum(1 << kettle.NAMES.index(name) for name in set(args.change))
        if args.reader == "Studio":
            return kettle.observe(mask)
        cut = regulars.advance(regulars.start(kettle.opening(mask)), kettle.CLOSE, confirmed=kettle.CLOSE)
        return cut.view(args.reader)
    if args.command == "recall":
        if __package__:
            from .valley.baskets.perishable import study
        else:
            from valley.baskets.perishable import study
        return study()
    if args.command == "lab":
        if __package__:
            from .valley import studio
        else:
            from valley import studio
        return studio.publish(args.write)
    if args.command == "stock":
        if __package__:
            from .valley.baskets.projection import stock
        else:
            from valley.baskets.projection import stock
        return stock()
    if args.command == "case":
        cut = valley.start(review.case(args.index)).advance(args.day)
        if args.reader != "studio":
            return cut.view(review.READERS[args.reader])
        report = cut.summary()
        if args.day == 10:
            report["visits"] = [cut.visit(a).summary() for a in review.VISITS]
        report["case"] = args.index
        report["high_inputs"] = [f for i, f in enumerate(review.NAMES) if args.index & (1 << i)]
        return report
    if args.command == "reply":
        return dict(blind=review.replacement(readable=False), timely=review.replacement(),
                    late=review.replacement(in_time=False), one_route=review.replacement(offers=(0,)))
    if args.command == "cover":
        projection = coverage.project(verify=args.verify)
        report = projection.report(proof=args.proof)
        if args.contrasts:
            report["contrasts"] = coverage.contrasts(projection.survey, report["cases"])
        if args.joint:
            report["joint"] = coverage.joint(projection)
        return report
    if args.command == "why":
        try:
            survey = coverage.project(verify=args.verify).survey
        except coverage.ProjectionLimit:
            survey = review.sweep(expanded=True, verify=args.verify)
        report = survey.why(args.index, args.goal, fixed=args.fixed)
        if args.evidence:
            report["evidence"] = coverage.freight_evidence(args.index, survey)
        return report
    return review.sweep(expanded=args.expanded, verify=args.verify).summary(args.goal)


def main(argv=None):
    result = run(parse(argv))
    print(json.dumps(result, indent=2, ensure_ascii=False, allow_nan=False))


if __name__ == "__main__":
    main()
