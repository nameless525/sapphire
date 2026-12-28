#!/usr/bin/env python3
"""Offline S120 numerical preflight for Q, Q+S or Q+S+H (final).

python3 -ISB designs/tools/m7_acting.py --example setup
python3 -ISB designs/tools/m7_acting.py --example marks
python3 -ISB designs/tools/m7_acting.py --seal setup.json
python3 -ISB designs/tools/m7_acting.py setup.json marks.json
python3 -ISB designs/tools/m7_acting.py --digests setup.json marks.json

By default scoring requires all three stages. Use --through Q for Q alone
or --through S for Q and S. Seal each stage as it becomes available.
Before each panel archive the stage digest independently. Bind the build,
external prior-viewer registry and immutable rubric references to the cuts.
Use inclusive windows and marks in 48 kHz samples from the start of the cut.
Keep both within [0, duration_samples) for the positive u64 duration. Each
audible and muted pair shares its duration and window, even if rubrics differ.
Use stable nonzero 16-digit lowercase hex pseudonyms for all viewers, including
the prior registry and S125 reviewers. Record adjudicated reactions and subsequent
reference matches as booleans. Keep free answers and identities private.

Exit 1 for missed thresholds, 2 for invalid evidence, otherwise 0. A digest
cannot establish when the setup was frozen, verify the panel or qualify M7.
"""
import argparse
from functools import lru_cache
from hashlib import sha256
from itertools import product
import json
from pathlib import Path
import re
import sys

if __package__:
    from . import m7_campaign
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_campaign


STAGES = ("Q", "S", "H")
ROLES = ("listener", "speaker1", "speaker2")
CUTS = tuple("/".join(parts) for parts in product(
    ("original", "revised"), ("p1", "p2"), ("lang1", "lang2"), ("full52", "vrm5")))
CELLS = tuple(f"{cut}/{mix}" for cut in CUTS for mix in ("audible", "muted"))
VIEWER_ID = re.compile("[a-f0-9]{16}")


def unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate JSON key")
        result[key] = value
    return result


def exact(row, keys, where):
    if not isinstance(row, dict) or row.keys() != set(keys):
        raise ValueError(f"{where} missing or unexpected fields")


_ZERO_VIEWER = "0" * 16
_VIEWER_FULLMATCH = VIEWER_ID.fullmatch


@lru_cache(maxsize=4096)
def _valid_viewer_str(viewer):
    return len(viewer) == 16 and viewer != _ZERO_VIEWER and _VIEWER_FULLMATCH(viewer) is not None


def valid_viewer(viewer):
    return type(viewer) is str and _valid_viewer_str(viewer)


def register(seen, viewer, where):
    if not valid_viewer(viewer):
        raise ValueError(f"{where} invalid viewer ID")
    if viewer in seen:
        raise ValueError(f"{where} repeated viewer")
    seen.add(viewer)


def require_label(value, where, field):
    if type(value) is not str or not value.strip():
        raise ValueError(f"{where} missing {field}")
    # JSON's ASCII escapes can otherwise give two distinct Python strings
    # (a surrogate pair and one Unicode scalar) the same setup digest.
    value.encode("utf8")


def _stage_digest(stage, form):
    payload = json.dumps({stage: form}, sort_keys=True, separators=(",", ":"), allow_nan=False)
    return sha256(payload.encode("utf8")).hexdigest()


def seal(setup):
    if not isinstance(setup, dict) or not setup:
        raise ValueError("expected at least stage Q")
    stages = STAGES[:len(setup)]
    exact(setup, stages, "setup stages")
    digests = {}
    for stage in stages:
        plan = setup[stage]
        exact(plan, ("build", "prior_viewers", "cells"), stage)
        require_label(plan["build"], stage, "build ID")
        if not isinstance(plan["prior_viewers"], list):
            raise ValueError(f"{stage} expected a prior viewer list")
        prior = set()
        for viewer in plan["prior_viewers"]:
            register(prior, viewer, stage)
        cells = plan["cells"]
        exact(cells, CELLS, stage)
        for cell, cut in cells.items():
            where = f"{stage} {cell}"
            exact(cut, ("rubric", "duration_samples", "window"), where)
            require_label(cut["rubric"], where, "rubric")
            duration = cut["duration_samples"]
            if type(duration) is not int or not 0 < duration < 2**64:
                raise ValueError(f"{where} invalid duration")
            window = cut["window"]
            if (not isinstance(window, list) or len(window) != 2 or
                    any(type(t) is not int for t in window) or not 0 <= window[0] <= window[1] < duration):
                raise ValueError(f"{where} invalid window")
        for name in CUTS:
            audible, muted = cells[name + "/audible"], cells[name + "/muted"]
            if any(audible[key] != muted[key] for key in ("duration_samples", "window")):
                raise ValueError(f"{stage} {name} audible and muted timing differs")
        digests[stage] = _stage_digest(stage, plan)
    return digests


def score(rows, cut, seen, stage, cell):
    where = f"{stage} {cell}"
    if not isinstance(rows, list) or len(rows) != 5:
        raise ValueError(f"{where} expected five ballots")
    counts = dict.fromkeys(("joint", *ROLES), 0)
    start, end = cut["window"]
    for index, row in enumerate(rows, 1):
        label = f"{where} ballot {index}"
        exact(row, ("viewer", "fluent", "reaction", "sample", "post_ballot"), label)
        register(seen, row["viewer"], label)
        matches = row["post_ballot"]
        exact(matches, ROLES, label)
        if any(type(v) is not bool for v in (row["fluent"], row["reaction"], *matches.values())):
            raise ValueError(f"{label} expected boolean marks")
        if cell.endswith("/audible") and not row["fluent"]:
            raise ValueError(f"{label} audible review requires fluency")
        sample = row["sample"]
        if type(sample) is not int or not 0 <= sample < cut["duration_samples"]:
            raise ValueError(f"{label} invalid sample")
        counts["joint"] += row["reaction"] and start <= sample <= end
        for role in ROLES:
            counts[role] += matches[role]
    return counts


def check(setup, marks, through="H"):
    exact(setup, STAGES[:STAGES.index(through) + 1], "setup stages")
    digests = seal(setup)
    exact(marks, digests, "marks stages")
    seen, lines, failed = set(), [], False
    for stage, digest in digests.items():
        plan, report = setup[stage], marks[stage]
        exact(report, ("build", "setup_sha256", "cells"), stage)
        if report["build"] != plan["build"] or report["setup_sha256"] != digest:
            raise ValueError(f"{stage} mismatched build or setup seal")
        exact(report["cells"], CELLS, stage)
        seen.update(plan["prior_viewers"])
        for cell in CELLS:
            counts = score(report["cells"][cell], plan["cells"][cell], seen, stage, cell)
            missed = min(counts.values()) < 4
            failed |= missed
            totals = " ".join(f"{key}={n}/5" for key, n in counts.items())
            lines.append(f"{stage} {cell} {totals} " + ("FAIL" if missed else "OK"))
    return lines, failed


def panel_digests(marks):
    """Bind the setup seals verified by check() and each stage's exact scored ballots."""
    return {stage: dict(setup_sha256=report["setup_sha256"], marks_sha256=_stage_digest(stage, report))
            for stage, report in marks.items()}


def example():
    setup, marks = {}, {}
    for stage in STAGES:
        setup[stage] = dict(build=f"synthetic-{stage}", prior_viewers=["ffffffffffffffff"], cells={
            cell: dict(rubric="synthetic-decision", duration_samples=96000, window=[48000, 54000])
            for cell in CELLS})
    for group, (stage, digest) in enumerate(seal(setup).items(), 1):
        cells = {}
        for i, cell in enumerate(CELLS):
            cells[cell] = [
                dict(viewer=f"{group:04x}{i:08x}{j:04x}", fluent=cell.endswith("/audible"),
                     reaction=j != 0, sample=48000, post_ballot=dict.fromkeys(ROLES, True))
                for j in range(5)]
        marks[stage] = dict(build=setup[stage]["build"], setup_sha256=digest, cells=cells)
    return setup, marks


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--example", choices=("setup", "marks"))
    modes.add_argument("--seal", type=Path)
    modes.add_argument("--digests", action="store_true",
                       help="score the panel and print only its S125 setup and marks hashes")
    parser.add_argument("--through", choices=STAGES)
    parser.add_argument("files", nargs="*", type=Path)
    args = parser.parse_args(argv)
    if args.through and (args.example or args.seal):
        parser.error("--through requires setup and marks")
    if len(args.files) != (0 if args.example or args.seal else 2):
        parser.error("use setup.json marks.json or one of --seal and --example")

    def load(path):
        return json.loads(path.read_text(encoding="utf8"), object_pairs_hook=unique,
                          parse_constant=m7_campaign.invalid_constant)

    try:
        if args.example:
            setup, marks = example()
            print(json.dumps(setup if args.example == "setup" else marks, indent=2))
            return 0
        if args.seal:
            print(json.dumps(seal(load(args.seal)), indent=2))
            return 0
        setup, marks = map(load, args.files)
        lines, failed = check(setup, marks, through=args.through or "H")
        if args.digests:
            print(json.dumps(panel_digests(marks), indent=2))
            return int(failed)
    except (OSError, ValueError, RecursionError) as exc:
        parser.error(str(exc))
    print(*lines, "Numerical preflight only. No M7 qualification.", sep="\n")
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
