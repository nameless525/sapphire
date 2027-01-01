#!/usr/bin/env python3
"""Inventory M6 handoff drift for M7. Read-only, offline, no release verdict.

Default to the exact local tag. Use --candidate REV for a rehearsal. A normal
exit means the inventory completed. --check returns 1 for input drift or any
committed path change against development. Missing refs and input errors exit 2.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
import subprocess
import sys

if __package__:
    from . import m7, m7_reference as ref
    from .m7_check import DEVELOPMENT
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7
    import m7_reference as ref
    from m7_check import DEVELOPMENT


TAG = "refs/tags/" + m7.M6_TAG
# M7 target versions by inherited wire ID, cross-checked against D20,
# D25 and the architecture in test_m7_registry. These are reservations.
WRITERS = {
    1: 20, 3: 21, 6: 2, 7: 3, 9: 3, 11: 13, 12: 9, 13: 34, 14: 3, 17: 5, 18: 5, 19: 3,
    21: 5, 22: 5, 24: 4, 25: 2, 26: 2, 30: 2, 32: 3, 33: 2, 34: 9, 35: 2, 36: 6, 37: 2,
    38: 3, 40: 2,
}
# A format that M7 raises more than once: the versions after its first writer's. D3b's part C writes Zone 34, D3 then
# writes 35, for props of several parts, and I9 writes 36. D4 writes
# Ragdoll 2, without limits, and 3, without masses. A timeline gets its holds with 5 (Q1), face lanes with 6 (O10)
# and things that change hands with 7 (Q8). A zone's ambient people got greetings with 2 (I6) and get scenes with 3 (Q4).
LATER_WRITERS = {13: 35, 18: 6, 30: 3, 40: 3}
THIRD_WRITERS = {13: 36, 18: 7}
# A tree ID covers the entire directory. Keep the counts file explicit
# so a change to that calibration can be distinguished at a glance.
TREES = {"crates/sapphire_gameplay/baked/zones", "tests/golden", "tests/replays", "tests/saves",
         "crates/sapphire_body_pose/tests/fixtures/graphs"}
EVIDENCE = {".github/workflows/ci.yml", "Cargo.toml", "Cargo.lock", "docs/engine-spec.md",
            "docs/m6-exit-run.md", "bench/reference.ron", "bench/probes.ron", "tests/counts/district-ci.txt",
            "crates/sapphire_core/src/name.rs", "crates/sapphire_body_pose/src/graph.rs",
            "crates/sapphire_body_pose/src/graph/debug.rs", "crates/sapphire_body_pose/src/graph/program.rs",
            "crates/sapphire_body_pose/src/graph/v2_tests.rs", "crates/sapphire_body_pose/tests/support/humanoid.rs"}
OPEN = [*m7.M6_DEVELOPMENT_HOLDS.values(),
        "W10 desktop conditions and W11 mobile evidence",
        "N8b + N9 qualification on matching workloads (N14 killed at line 77)",
        "Review the Z1 runbook, the Z2 final run (3c48a7fb6, some windows at 43dee61e0) and the Z3 dispositions, "
        "all recorded by line 77",
        "Z4 docs/m7-handoff.md, spec section 10, changelog and workspace version",
        "Compare Z2 with the exact tag and rerun affected checks including A5c on both profiles",
        "Per-input dispositions, review of source changes and artifact identities",
        "The exact tag against m6_0_3_0_contract.lock, which only the engine's verify-m6-handoff checks. The lock says "
        "which of these are settled"]


def git(repo, *args):
    return subprocess.check_output(
        ["git", "--no-replace-objects", "--no-lazy-fetch", "-C", str(repo), *args],
        env=m7.git_env(), stderr=subprocess.PIPE,
    )


def tag_id(repo):
    # A same-named branch, descendant tag or symbolic alias must not become
    # the release input. Read the name, target and immutable ID together.
    try:
        raw = git(repo, "for-each-ref", "--format=%(refname)%00%(symref)%00%(objectname)", TAG)
    except subprocess.CalledProcessError as error:
        raise ValueError(f"cannot read local {TAG}. Use --candidate REV only for a rehearsal") from error
    record = raw.removesuffix(b"\n").split(b"\0")
    if (len(record) != 3 or record[0] != TAG.encode("ascii") or record[1] or
            not re.fullmatch(rb"[0-9a-f]{40}|[0-9a-f]{64}", record[2])):
        raise ValueError(f"expected a direct local {TAG}. Use --candidate REV only for a rehearsal")
    return record[2].decode("ascii")


def objects(repo, oid, paths):
    raw = git(repo, "ls-tree", "-z", "--full-tree", oid, "--", *sorted(paths))
    entries = dict.fromkeys(paths)
    for record in raw.split(b"\0"):
        if not record:
            continue
        header, name = record.decode().split("\t", 1)
        mode, kind, digest = header.split()
        if name not in entries or entries[name] is not None:
            raise ValueError(f"unexpected Git entry {name}")
        entries[name] = dict(mode=mode, kind=kind, oid=digest)
    return entries


def tree_diff(repo, baseline, revision, watched):
    """Account for every changed file, including both sides of renames, without loading blobs."""
    result = {"covered": [], "unreviewed": []}
    if baseline == revision:
        return result
    raw = git(repo, "diff-tree", "-r", "-z", "--name-only", "--no-commit-id", "--no-renames",
              "--no-ext-diff", "--no-textconv", "--ignore-submodules=none", baseline, revision, "--")
    names = raw.split(b"\0")
    if names.pop() or any(not path for path in names):
        raise ValueError("incomplete Git tree difference")
    prefixes = tuple(path + "/" for path in TREES)
    for name in sorted(names):
        # Git paths are byte strings. Retain even non-UTF-8 spellings in JSON.
        path = name.decode("utf-8", "surrogateescape")
        covered = path in watched or path.startswith(prefixes)
        result["covered" if covered else "unreviewed"].append(path)
    return result


def scan(repo, rev):
    """Read one commit's values and the paths to watch in it. A moved format is watched where it is."""
    oid, blobs = ref.snapshot(repo, rev)
    data = ref.compare(oid, blobs)
    rows = {(group, row["name"]): row for group in ref.GROUPS for row in data[group]}
    paths = {r["path"] for r in rows.values()} | {ref.current_path(ref.GRAPH, blobs)} | EVIDENCE | TREES
    return oid, rows, paths, blobs.get(ref.PLAN, "").split("\n")


def _reviewed_delta(repo, watched, baseline, revision, expected_digest, coverage, label):
    """Check the Git difference independently of the package assignments."""
    delta = tree_diff(repo, baseline, revision, watched)
    paths = sorted(delta["covered"] + delta["unreviewed"])
    # Exact membership matters. A file can be replaced without changing counts.
    digest = sha256("\n".join(paths).encode("utf-8", "surrogateescape")).hexdigest()
    if digest != expected_digest:
        raise ValueError(f"unexpected paths between {label}")
    groups = coverage(paths)
    if (sorted(p for g in groups for p in g["paths"]) != paths
            or any(not g["paths"] or len(g["paths"]) != g["count"] for g in groups)):
        raise ValueError(f"incomplete review coverage between {label}")
    return dict(baseline=baseline, revision=revision, paths=len(paths),
                watched=len(delta["covered"]), outside_watches=len(delta["unreviewed"]),
                groups=groups)


def line47_delta(repo, watched):
    if __package__:
        from . import m7_line47
    else:
        import m7_line47
    return _reviewed_delta(repo, watched, m7.M6_WRITER_REFERENCE, m7.M6_LINE47,
                           "72e2b0e32f1a7ff6135860493daaed9527028a50399293577ba4f4cf74329481",
                           m7_line47.coverage, "line 46 and line 47")


def line77_delta(repo, watched):
    if __package__:
        from . import m7_line77
    else:
        import m7_line77
    return _reviewed_delta(repo, watched, m7.M6_LINE47, m7.M6_LINE77,
                           "d826592b57ae64183bc8d76fe722afb7377cda54d72fd6e2625afd262faf0ff8",
                           m7_line77.coverage, "line 47 and line 77")


def line78_delta(repo, watched):
    """Keep the line 78 renderer supplement separate from the full line 77 review."""
    if __package__:
        from . import m7_line78
    else:
        import m7_line78
    return _reviewed_delta(repo, watched, m7.M6_LINE77, m7.M6_LINE78,
                           "87b7f3018221be06bb7b0169ec2d095fc0ae8d3afb71979cc9a3df96b2af3bc1",
                           m7_line78.coverage, "line 77 and line 78")


def inventory(repo, candidate=None):
    tag = tag_id(repo) if candidate is None else None
    revision, after, paths, plan = scan(repo, candidate if tag is None else tag)
    if revision == DEVELOPMENT:
        baseline, before, previous_paths, previous_plan = revision, after, paths, plan
    else:
        baseline, before, previous_paths, previous_plan = scan(repo, DEVELOPMENT)
    if baseline != DEVELOPMENT or before.keys() != after.keys() or len(after) != 100:
        raise ValueError("incomplete development reference or changed observation inventory")
    # Watch both ends of a move, so the old file's removal and the new file's content are both compared.
    paths |= previous_paths
    files = objects(repo, revision, paths)
    previous = files if revision == baseline else objects(repo, baseline, paths)
    moved = {old: new for old, new in ref.MOVED.items() if old in files and files.get(new) and not files[old]}

    def row_digest(lines, line):
        return sha256(lines[line-1].encode()).hexdigest() if line else None

    observations, wording, conflicts = [], [], []
    targets = {ref.FORMATS[i-1][0]: v for i, v in WRITERS.items()}
    for (group, name), row in after.items():
        old = before[group, name]
        value = row["observed"]
        item = dict(group=group, name=name, path=row["path"], line=row["line"],
                    baseline_line=old["line"], historical=old["expected"],
                    baseline=old["observed"], observed=value, changed=value != old["observed"])
        if group == "inputs":
            item.update(disposition="open", row_sha256=row_digest(plan, row["line"]),
                        baseline_row_sha256=row_digest(previous_plan, old["line"]))
            if item["row_sha256"] != item["baseline_row_sha256"]:
                wording.append(name)
        if group == "cooked_versions" and name in targets:
            item["reserved_writer"] = targets[name]
            if value is None or value >= targets[name]:
                conflicts.append(name)
        observations.append(item)

    # Unlike the historical split packages, each supporting input has its
    # own row. A parent such as H6 cannot stand in for a missing H6b.
    def support_rows(lines):
        return {name: dict(line=i, marker=marker, row_sha256=row_digest(lines, i))
                for name, marker, i in ref.input_rows("\n".join(lines), ids=m7.M6_SUPPORT, allow_parent=False)}

    old_support = support_rows(previous_plan)
    support = support_rows(plan) if revision != baseline else old_support
    changed_support = sorted(k for k, row in support.items()
                             if row["row_sha256"] != old_support[k]["row_sha256"] or not row["line"])
    # Resolve these suggestions against the live M7 plan separately with --impact.
    impact_inputs = sorted(m7.M6_PENDING_GATES | m7.M6_DEVELOPMENT_HOLDS.keys() | set(wording) | set(changed_support) | {
        item["name"] for item in observations if item["group"] == "inputs" and item["changed"]
    })
    changed = sorted(path for path in files if previous[path] != files[path])
    unexpected = []
    for path, entry in sorted(files.items()):
        modes = ("040000",) if path in TREES else ("100644", "100755")
        if path not in moved and (not entry or entry["mode"] not in modes):
            unexpected.append(path)
    report = dict(mode="tag" if tag else "rehearsal", required_tag=TAG, tag_object=tag,
                revision=revision, baseline=baseline, historical=m7.M6,
                release_handoff="unverified", open_checks=OPEN, review_inputs=sorted(m7.M6_IDS),
                qualification_holds=m7.M6_DEVELOPMENT_HOLDS,
                observations=observations, changed_rows=sum(x["changed"] for x in observations),
                supporting_rows={k: dict(baseline=old_support[k], observed=support[k]) for k in support},
                review_support=changed_support,
                changed_input_text=wording, impact_inputs=impact_inputs, review_writer_versions=conflicts,
                changed_files=changed, missing_or_wrong_type=unexpected,
                tree_diff=tree_diff(repo, baseline, revision, files),
                objects={p: dict(baseline=previous[p], observed=files[p]) for p in sorted(files)})
    if moved:
        report["moved_files"] = moved
    if revision == m7.M6_LINE47:
        report["line47"] = line47_delta(repo, files)
    if revision == m7.M6_LINE77:
        report["line77"] = line77_delta(repo, files)
    if revision == m7.M6_LINE78:
        report["line78"] = line78_delta(repo, files)
    return report


def summary(data):
    label = "Local tag" if data["mode"] == "tag" else "Rehearsal"
    print(f"{label} · {data['revision']}")
    if data["tag_object"]:
        print(f"{TAG} · {data['tag_object']}")
    print(f"Compared to {data['baseline']} · {data['changed_rows']}/100 values changed")
    for row in data["observations"]:
        if row["changed"] or row["name"] in m7.M6_PENDING_GATES or row["name"] in data["qualification_holds"]:
            value = f"{row['baseline']} → {row['observed']}"
            if row["group"] == "asset_slots":
                value = "registry changed, see --json"
            print(f"  {row['group']} {row['name']} · {value}")
    for field, label in (("review_writer_versions", "Recheck reserved versions"),
                         ("changed_input_text", "Edited input rows"),
                         ("review_support", "Changed, missing or ambiguous supporting rows"),
                         ("changed_files", "Changed watched Git paths"),
                         ("missing_or_wrong_type", "Missing or unexpected path types")):
        if data[field]:
            print(label + " · " + ", ".join(data[field]))
    if data.get("moved_files"):
        print("Moved files, read at the new path · "
              + ", ".join(f"{old} → {new}" for old, new in sorted(data["moved_files"].items())))
    diff = data["tree_diff"]
    print(f"Changed files · {len(diff['covered'])} covered by watched paths, "
          f"{len(diff['unreviewed'])} outside them.")
    if diff["unreviewed"]:
        print("Review tree_diff.unreviewed in --json and trace additional consumers separately.")
    targets = set(data["impact_inputs"])
    comparisons = ((47, 46), (77, 47), (78, 77))
    reviewed = {previous for line, previous in comparisons if f"line{line}" in data}
    for line, previous in comparisons:
        if f"line{line}" in data:
            delta = data[f"line{line}"]
            print(f"Since line {previous} · {delta['paths']} changed paths. See line{line}.groups in --json.")
            owners = {row["owner"] for row in delta["groups"]}
            targets.update(owners)
            print(f"Additional line {line} regression owners ·", ", ".join(sorted(owners)))
        if line not in reviewed and f"since_line{line}" in data:
            delta = data[f"since_line{line}"]
            count = sum(map(len, delta.values()))
            note = " Recheck the owners against this candidate." if count else ""
            print(f"Since line {line} · {count} changed paths.{note}")
    print(f"This inventory can't verify the release or settle any of its {len(data['review_inputs'])} inputs.")
    print("Trace changed inputs, pending gates and qualification holds through declared M7 dependencies")
    print("  python3 -ISB designs/tools/m7.py --impact", *sorted(targets))
    print("Review other source, schema and artifact changes separately, including indirect consumers.")
    for check in data["open_checks"]:
        print("  - " + check)


def _is_git_repo(path):
    return (path / ".git").exists() or ((path / "HEAD").is_file() and (path / "objects").is_dir())


def main(argv=None):
    cli = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    cli.add_argument("--engine", required=True, type=Path, help="local Git checkout with the development pin")
    pins = {47: m7.M6_LINE47, 77: m7.M6_LINE77, 78: m7.M6_LINE78}
    for line, pin in pins.items():
        cli.add_argument(f"--since-line{line}", action="store_true",
                         help=f"also compare the candidate or tag tree to the {pin[:8]} review")
    cli.add_argument("--candidate", metavar="REV", help="rehearsal only, without a tag lookup")
    cli.add_argument("--check", action="store_true", help="exit 1 for drift in tracked values or any Git path")
    cli.add_argument("--json", action="store_true", help="include historical values, Git identities and open inputs")
    args = cli.parse_args(argv)
    engine = args.engine.expanduser().resolve()
    if not _is_git_repo(engine):
        cli.error(f"expected a local Git repository at {engine}")
    try:
        report = inventory(engine, args.candidate)
        for line, pin in pins.items():
            key = f"since_line{line}"
            if getattr(args, key):
                report[key] = tree_diff(engine, pin, report["revision"], report["objects"])
    except subprocess.CalledProcessError as exc:
        cli.error(exc.stderr.decode(errors="replace").strip() or "could not read the Git objects")
    except (OSError, RuntimeError, ValueError, OverflowError) as exc:
        cli.error(str(exc))
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        summary(report)
    missing_or_wrong = [
        p for p in report["missing_or_wrong_type"]
        if (report["objects"].get(p, {}).get("baseline") is not None
            or report["objects"].get(p, {}).get("observed") is not None
            or p not in (EVIDENCE | TREES))
    ]
    return int(args.check and bool(
        report["changed_rows"] or report["changed_files"] or report["review_support"]
        or report["review_writer_versions"] or missing_or_wrong
        or report["changed_input_text"] or report["tree_diff"]["unreviewed"]
        or any(any(report.get(f"since_line{line}", {}).values()) for line in pins)
    ))


if __name__ == "__main__":
    raise SystemExit(main())
