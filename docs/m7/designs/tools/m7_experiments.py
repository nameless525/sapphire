#!/usr/bin/env python3
"""Run all M7 reference kernels and verify or regenerate their workload counts.

Use --write to replace only the generated comparison table and --json to
inspect individual metrics. Use --follow-up, --options or --systems for separate groups,
--all for all reports or --work for modules directly linked by selected designs.
Unit counts here are deliberately never averaged.
"""
import argparse
from decimal import Decimal
import importlib
import json
from pathlib import Path
import sys

if __name__ == "__main__":
    # Ignore stale sibling bytecode even after same-size edits within a second.
    sys.pycache_prefix = str(Path(__file__).resolve())

if __package__:
    from .check_links import prose_lines
    from .m7 import sync_derived
else:
    if __name__ == "__main__" and sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from check_links import prose_lines
    from m7 import sync_derived

HERE = Path(__file__).resolve().parent
REPORT = HERE.parent / "m7-optimization.md"
START = "<!-- m7-workloads:start -->"
END = "<!-- m7-workloads:end -->"
SUITES = (
    "contact", "deformation", "pose", "bind_groups", "rendering", "spatial",
    "studio", "world", "fields", "society", "price_runs", "dispatch", "gameplay", "network", "simulation",
)


FOLLOW_REPORT = HERE.parent / "m7-integrated-review.md"
FOLLOW_SUITES = (
    "an4_lifetime", "animation_admission", "contact_dense", "coop", "cues_dense", "deform_dense",
    "field_dense", "gait_search", "gameplay_dense", "society_dates", "spatial_dense", "studio_gaps",
)


OPTIONS_REPORT = HERE.parent / "m7-options.md"
OPTION_SUITES = (
    "pose_join", "recovery_cut", "deform_rigid", "deform_envelope", "secondary_join",
    "an4_selector", "ambient_join", "group_wind", "studio_remount", "graph_editing",
    "discourse_join", "quest_join", "grid_transfer",
)

SYSTEM_REPORT = HERE.parent / "m7-systems.md"
SYSTEM_SUITES = (
    "physics_core", "awake", "media_mix", "creation", "bonds", "den_install",
    "jurisdiction", "stage_stream", "campaign_continuity",
)


def _groups():
    # Resolve report paths at call time so staging never targets a different
    # publication from the one the caller selected.
    return {
        "base": (REPORT, SUITES, measure),
        "follow": (FOLLOW_REPORT, FOLLOW_SUITES, follow_up),
        "options": (OPTIONS_REPORT, OPTION_SUITES, options),
        "systems": (SYSTEM_REPORT, SYSTEM_SUITES, systems),
    }

def validate(rows, *, allow_zero=False):
    seen = set()
    counts = dict(reduced=0, at_least_70=0, unchanged=0, increased=0)
    for row in rows:
        if set(row) != {"suite", "name", "unit", "fixture", "baseline", "optimized"}:
            raise ValueError("Unexpected metric fields")
        key = tuple(row[name] for name in ("suite", "name", "unit", "fixture"))
        if not all(isinstance(x, str) and x.strip() and len(x.splitlines()) == 1 and x == x.strip() for x in key):
            raise ValueError(f"Missing or multiline metric identity {key}")
        if key in seen:
            raise ValueError(f"Duplicate measurement {key}")
        seen.add(key)
        a, b = row["baseline"], row["optimized"]
        if type(a) is not int or type(b) is not int or a < 0 or (a == 0 and not allow_zero) or b < 0:
            raise ValueError(f"Invalid count for {key}")
        counts["at_least_70"] += a > 0 and 10 * b <= 3 * a
        counts["reduced" if b < a else "increased" if b > a else "unchanged"] += 1
    return counts


# Known heavy modules scheduled first under LPT parallel execution (--jobs > 1).
_LPT_WEIGHTS = {
    ("options", "grid_transfer"): 3150,
    ("base", "society"): 2650,
    ("base", "fields"): 910,
    ("base", "spatial"): 720,
    ("options", "studio_remount"): 640,
    ("options", "deform_rigid"): 590,
    ("base", "world"): 450,
    ("base", "network"): 420,
    ("follow", "gait_search"): 310,
    ("follow", "spatial_dense"): 250,
    ("base", "gameplay"): 235,
    ("systems", "den_install"): 230,
    ("base", "rendering"): 225,
    ("systems", "bonds"): 200,
    ("systems", "stage_stream"): 195,
    ("base", "contact"): 165,
    ("base", "deformation"): 155,
    ("follow", "contact_dense"): 145,
    ("follow", "deform_dense"): 140,
    ("follow", "society_dates"): 120,
}


def _paired_sort_key(row):
    parts = row["name"].split()
    head = parts[0] if parts else ""
    if len(head) >= 2 and head[0].isalpha() and head[1:].isdigit():
        return (0, int(head[1:]), head[0])
    return (1, 0, row["name"])


def _exp_worker_init():
    sys.pycache_prefix = str(Path(__file__).resolve())
    here_str = str(HERE)
    if here_str not in sys.path:
        sys.path.append(here_str)


def _run_one_module(task):
    kind, name, package = task
    if kind == "base":
        module = importlib.import_module(package + "experiments." + name)
        data = module.run()
        if not data:
            raise ValueError(f"No measurements for {name}")
        return kind, name, [dict(suite=name, **row) for row in data]
    suite = "test_m7_" + name
    data = list(importlib.import_module(package + suite).comparison_rows())
    if not data:
        raise ValueError(f"No paired measurements for {name}")
    return kind, name, [
        dict(suite=suite, name=title, unit=unit, baseline=base, optimized=alternative, fixture=note)
        for title, unit, base, alternative, note in data
    ]


def _run_tasks(tasks, jobs=1):
    if jobs <= 1 or len(tasks) <= 1:
        return {_key: rows for kind, name, rows in (_run_one_module(t) for t in tasks) for _key in ((kind, name),)}
    from concurrent.futures import ProcessPoolExecutor
    from multiprocessing import get_context
    import os
    import threading
    # LPT ordering starts heaviest modules first; results are reassembled by canonical key.
    ordered = sorted(tasks, key=lambda t: (-_LPT_WEIGHTS.get((t[0], t[1]), 50), t[0], t[1]))
    results = {}
    worker_count = min(jobs, len(ordered))
    use_fork = os.name == "posix" and hasattr(os, "fork") and threading.active_count() == 1
    ctx = get_context("fork" if use_fork else "spawn")
    init_kwargs = {"initializer": _exp_worker_init}
    with ProcessPoolExecutor(max_workers=worker_count, mp_context=ctx, **init_kwargs) as pool:
        for kind, name, rows in pool.map(_run_one_module, ordered):
            results[(kind, name)] = rows
    return results


def measure(*, jobs=1):
    if not __debug__:
        raise RuntimeError("Experiment oracles require assertions. Disable Python -O and PYTHONOPTIMIZE.")
    files = {f.stem for f in (HERE / "experiments").glob("*.py") if not f.name.startswith("_")}
    if files != set(SUITES):
        raise ValueError(f"Review experiment inventory {sorted(files ^ set(SUITES))}")
    return _baseline(SUITES, jobs=jobs)


def _baseline(suites, *, jobs=1):
    package = (__package__ + ".") if __package__ else ""
    tasks = [("base", name, package) for name in suites]
    by_key = _run_tasks(tasks, jobs=jobs)
    rows = []
    for name in suites:
        rows.extend(by_key[("base", name)])
    return rows, validate(rows)


def follow_up(*, jobs=1):
    return _paired(FOLLOW_SUITES, jobs=jobs, kind="follow")


def options(*, jobs=1):
    return _paired(OPTION_SUITES, jobs=jobs, kind="options")


def systems(*, jobs=1):
    return _paired(SYSTEM_SUITES, jobs=jobs, kind="systems")


def _paired(suites, *, jobs=1, kind="paired"):
    """Run the same oracles as the independent fixtures, including extra charges."""
    if not __debug__:
        raise RuntimeError("Experiment oracles require assertions. Disable Python -O and PYTHONOPTIMIZE.")
    package = (__package__ + ".") if __package__ else ""
    tasks = [(kind, name, package) for name in suites]
    by_key = _run_tasks(tasks, jobs=jobs)
    rows = []
    for name in suites:
        rows.extend(by_key[(kind, name)])
    counts = validate(rows, allow_zero=True)
    if len({(r["name"], r["unit"]) for r in rows}) != len(rows):
        raise ValueError("Duplicate paired metric label")
    rows.sort(key=_paired_sort_key)
    return rows, counts


def render(rows, counts, *, follow=False, options=False, systems=False):
    selected = [name for name, enabled in (("follow", follow), ("options", options),
                                           ("systems", systems)) if enabled]
    if len(selected) > 1:
        raise ValueError("select one group")
    sources = len(_groups()[selected[0] if selected else "base"][1])
    folder = "tools" if selected else "tools/experiments"
    out = [
        "",
        f"The {sources} reference modules produced **{len(rows)} comparisons**. "
        f"{counts['reduced']} reduced the named cost, including **{counts['at_least_70']} by at least 70%**. "
        f"{counts['unchanged']} were unchanged and {counts['increased']} increased it. "
        "These rows include negative controls and secondary costs on the same workload. They are neither independent trials nor a measure of game speed.",
        "",
        "| Kernel | Cost | Reference | Candidate | Change | Workload and limits |",
        "|---|---|---:|---:|---:|---|",
    ]
    for row in rows:
        suite = row["suite"]
        a, b = row["baseline"], row["optimized"]
        if not a:
            delta = "Equal" if not b else "Added"
        elif a == b:
            delta = "0%"
        else:
            diff = Decimal(b - a) * 100 / a
            delta = f"{diff:+.2f}%".replace("-", "−")
        title, unit, workload = (row[k].replace("|", "&#124;") for k in ("name", "unit", "fixture"))
        out.append(f"| [{title}]({folder}/{suite}.py) | {unit} | {a:,} | {b:,} | {delta} | {workload} |")
    return "\n".join(out) + "\n"


def replace_table(body, block):
    if body.count(START) != 1 or body.count(END) != 1 or body.index(END) < body.index(START):
        raise ValueError("Missing, reversed or duplicate result table delimiters")
    if START not in body.splitlines() or END not in body.splitlines():
        raise ValueError("Result table delimiters must each occupy their own line")
    prefix = body.split(START)[0]
    # Preserve the marker's newline style and every byte outside the region.
    replacement = block.replace("\n", "\r\n") if START + "\r\n" in body else block
    updated = prefix + START + replacement + END + body.split(END)[1]
    # Validate the proposed output before --write, at the actual marker
    # location. A visible copy elsewhere cannot rescue a hidden table.
    start = prefix.count("\n") + 1
    lines = block.strip("\n").split("\n")
    if prose_lines(updated)[start:start + len(lines)] != lines:
        raise ValueError("Generated workload table hidden by Markdown markup")
    return updated


def _linked_trials(design, *, registered=()):
    """Retain registered test links for validation even if their source is missing."""
    if __package__:
        from . import check_links
    else:
        import check_links
    paths = {f"../../tools/experiments/{k}.py": k for k in SUITES}
    paths.update({f"../../tools/test_m7_{k}.py": "test_m7_" + k
                  for k in (*FOLLOW_SUITES, *OPTION_SUITES, *SYSTEM_SUITES)})
    linked, checks = {}, {}
    # Callers group by design within each request. A later request may see edits.
    for number, block in check_links.link_blocks(prose_lines(design.read_text(encoding="utf-8"))):
        for line, link in check_links.located_links(number, block):
            target = link.partition("#")[0]
            if target.startswith("../../tools/test_m7") and target.endswith(".py"):
                module = target[len("../../tools/"):-3]
                if module.isidentifier() and (module in registered or (HERE / (module + ".py")).is_file()):
                    checks.setdefault(module, line)
            key = paths.get(target)
            if key is not None:
                linked.setdefault(key, line)
    return linked, checks


def _check_subset(path, rows, counts, kind="base"):
    """Recompute the selected modules and match every printed row including losses."""
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"Expected a regular file at {path}")
    body = path.read_text(encoding="utf-8")
    block = body.partition(START)[2].partition(END)[0]
    if replace_table(body, block) != body:
        raise ValueError(f"Unexpected workload layout in {path.name}")
    generated = _table(kind, rows, counts)
    folder = "tools/experiments" if kind == "base" else "tools"
    wanted = {f"{folder}/{r['suite']}.py" for r in rows}
    actual = [line for line in block.splitlines()
              if line.partition("](")[2].partition(") |")[0] in wanted]
    expected = [line for line in generated.splitlines() if line.startswith("| [")]
    if actual != expected or len(expected) != len(rows):
        raise ValueError(f"Selected workload rows changed in {path.name}. Review the full group.")


def for_work(names, *, jobs=1):
    """Related module comparisons only. No transitive impact or qualification credit."""
    if not __debug__:
        raise RuntimeError("Experiment oracles require assertions.")
    names = tuple(names or ())
    if not names:
        raise ValueError("Request at least one work ID")
    if __package__:
        from . import m7_work
    else:
        import m7_work
    index = m7_work.WorkIndex()
    sources = [index.source(name) for name in names]
    seen = {}
    trials = set()
    for source in sources:
        path = source["design"]
        if path not in seen:
            seen[path] = _linked_trials(HERE.parent / path)
        selected, checks = seen[path]
        source["modules"] = selected.copy()
        source["check_sources"] = checks.copy()
        source["receipt_checks"] = index.receipt_checks(source["node"])
        trials.update(selected)

    comparisons = []
    reports = {}
    for kind, (path, allowed, _) in _groups().items():
        lead = "" if kind == "base" else "test_m7_"
        chosen = [k for k in allowed if lead + k in trials]
        if not chosen:
            continue
        rows, counts = _baseline(chosen, jobs=jobs) if kind == "base" else _paired(chosen, jobs=jobs, kind=kind)
        _check_subset(path, rows, counts, kind)
        comparisons.extend(rows)
        reports[path.name] = [lead + k for k in chosen]
    if trials != {r["suite"] for r in comparisons}:
        raise ValueError("Missing selected module")
    return dict(scope="Direct subsystem links only. Includes every control in each selected module. "
                      "Design and receipt checks give references only. Use m7_focus.py to run related tests. "
                      "Use m7.py --impact and m7_check.py for full review.",
                work=sources, reports=reports, comparisons=comparisons,
                counts=validate(comparisons, allow_zero=True))


def _show_work(report):
    lines = [report["scope"]]
    for row in report["work"]:
        modules = ", ".join(f"{k} at line {v}" for k, v in row["modules"].items())
        lines.append(f"{row['id']} → {row['package']} · {row['design']} · {modules or 'No linked comparisons'}")
        if row["check_sources"]:
            checks = ", ".join(f"{k} at line {v}" for k, v in row["check_sources"].items())
            lines.append(f"Linked test sources (not run) · {checks}")
        for sid, receipt in row["receipt_checks"].items():
            lines.append(f"{sid} at acceptance line {receipt['line']} (not run) · " + ", ".join(receipt["modules"]))
    for path, modules in report["reports"].items():
        lines.append(f"\n{path}")
        for row in report["comparisons"]:
            if row["suite"] in modules:
                lines.append(f"{row['name']} · {row['unit']} · {row['baseline']:,} → {row['optimized']:,} · "
                             f"{row['fixture']}")
    lines.append(f"\n{len(report['comparisons'])} comparisons. {report['counts']}")
    return "\n".join(lines)


def _table(kind, rows, counts):
    return render(rows, counts, **({kind: True} if kind != "base" else {}))


def module_results(rows):
    """Keep wins and adverse cases visible together without summing different units."""
    grouped = {}
    for row in rows:
        grouped.setdefault(row["suite"], []).append(row)
    by_module = {suite: dict(metrics=len(items), **validate(items, allow_zero=True))
                 for suite, items in grouped.items()}
    return dict(by_module=by_module,
                lower=sum(r["reduced"] > 0 for r in by_module.values()),
                target=sum(r["at_least_70"] > 0 for r in by_module.values()),
                higher=sum(r["increased"] > 0 for r in by_module.values()),
                target_and_higher=sum(r["at_least_70"] > 0 and r["increased"] > 0
                                      for r in by_module.values()),
                new_costs=sum(r["baseline"] == 0 < r["optimized"] for r in rows))


def combined(*, jobs=1):
    """Re-run and verify every complete report before emitting a combined view."""
    if not __debug__:
        raise RuntimeError("Experiment oracles require assertions. Disable Python -O and PYTHONOPTIMIZE.")
    groups = _groups()
    if jobs > 1:
        files = {f.stem for f in (HERE / "experiments").glob("*.py") if not f.name.startswith("_")}
        if files != set(SUITES):
            raise ValueError(f"Review experiment inventory {sorted(files ^ set(SUITES))}")
        package = (__package__ + ".") if __package__ else ""
        all_tasks = [(kind, name, package) for kind, (_, suites, _) in groups.items() for name in suites]
        by_key = _run_tasks(all_tasks, jobs=jobs)
    else:
        by_key = None

    comparisons, reports, known = [], {}, set()
    for kind, (path, suites, collect) in groups.items():
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"Expected a regular file at {path}")
        if by_key is None:
            rows, counts = collect()
        else:
            rows = []
            for name in suites:
                rows.extend(by_key[(kind, name)])
            counts = validate(rows, allow_zero=kind != "base")
            if kind != "base":
                if len({(r["name"], r["unit"]) for r in rows}) != len(rows):
                    raise ValueError("Duplicate paired metric label")
                rows.sort(key=_paired_sort_key)
        expected = {k if kind == "base" else "test_m7_" + k for k in suites}
        if (len(expected) != len(suites) or known & expected or expected != {r["suite"] for r in rows}
                or counts != validate(rows, allow_zero=kind != "base")):
            raise ValueError(f"Inconsistent comparison inventory in {path.name}")
        known.update(expected)
        body = path.read_text(encoding="utf-8")
        if replace_table(body, _table(kind, rows, counts)) != body:
            raise ValueError(f"Review changed workload rows in {path.name}")
        reports[path.name] = dict(modules=len(suites), comparisons=len(rows), counts=counts)
        comparisons.extend(rows)
    return dict(scope="Different cost units and overlapping cases. No whole-engine percentage.",
                reports=reports, comparisons=comparisons, counts=validate(comparisons, allow_zero=True),
                modules=module_results(comparisons))


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    cohort = parser.add_mutually_exclusive_group()
    cohort.add_argument("--follow-up", action="store_true", help="check the separate dense and adverse trials")
    cohort.add_argument("--options", action="store_true", help="check the later integrated tradeoffs")
    cohort.add_argument("--systems", action="store_true", help="check the additional subsystem controls")
    cohort.add_argument("--all", action="store_true", help="verify all reports and summarize their counts")
    cohort.add_argument("--work", metavar="ID", nargs="+", action="extend",
                        help="Replay complete modules linked by the given work IDs' subsystem designs.")
    parser.add_argument("--jobs", type=int, default=1, choices=range(1, 17), metavar="N",
                        help="run independent experiment modules across 1–16 worker processes (default 1)")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--json", action="store_true")
    group.add_argument("--write", action="store_true")
    args = parser.parse_args()
    if args.all:
        if args.write:
            parser.error("--all is read only. Review and publish each group separately.")
        try:
            data = combined(jobs=args.jobs)
        except (OSError, ValueError) as exc:
            parser.error(str(exc))
        if args.json:
            print(json.dumps(data, ensure_ascii=False, indent=2))
        else:
            for path, group in data["reports"].items():
                print(f"{path} · {group['comparisons']} comparisons. {group['counts']}")
            print(f"{len(data['comparisons'])} comparisons. {data['counts']}")
            modules = data["modules"]
            print(f"Of {len(modules['by_module'])} modules, {modules['target']} have a reduction of at least "
                  f"70%. Of those, {modules['target_and_higher']} also have an increased cost.")
            print(data["scope"])
        return 0
    if args.work:
        if args.write:
            parser.error("--work checks a subset and cannot update a report")
        try:
            selected = for_work(args.work, jobs=args.jobs)
        except (OSError, ValueError) as exc:
            parser.error(str(exc))
        print(json.dumps(selected, ensure_ascii=False, indent=2) if args.json else _show_work(selected))
        return 0
    kind = "systems" if args.systems else "options" if args.options else "follow" if args.follow_up else "base"
    report, modules, collect = _groups()[kind]
    sources = len(modules)
    rows, counts = collect(jobs=args.jobs) if args.jobs > 1 else collect()
    if args.json:
        print(json.dumps({"comparisons": rows, "counts": counts}, ensure_ascii=False, indent=2))
        return 0
    if report.is_symlink() or not report.is_file():
        raise SystemExit(f"Expected a regular file at {report}")
    try:
        original = report.read_bytes()
        body = original.decode("utf-8")
        table = _table(kind, rows, counts)
        updated = replace_table(body, table)
    except (OSError, ValueError) as exc:
        raise SystemExit(f"Cannot prepare {report.name}: {exc}") from None
    if args.write:
        sync_derived({report: updated}, write=True, expected={report: original})
    elif body != updated:
        raise SystemExit("Workload results changed. Review --json before updating with --write.")
    print(f"{sources} reference modules, {len(rows)} comparisons. {counts}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
