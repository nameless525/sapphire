#!/usr/bin/env python3
"""Generate the M7 reading guide from owner links and checked measurement records."""
import argparse
import json
from pathlib import Path
import re
from statistics import median
import sys

if __package__:
    from . import m7_kernel_delta as d, m7_kernels as k, m7_work
    from .fieldbook import entries, work
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import m7_kernel_delta as d
    import m7_kernels as k
    import m7_work
    from fieldbook import entries, work

ROOT = k.TOOLS.parent
OUTPUT = k.TOOLS / "fieldbook" / "data.js"
PILLARS = ["Character and physics", "Rendering and world", "Living world",
           "Gameplay and scripting", "Interface, tools and operations"]
STUDIES = [
    ("afternoon", "An afternoon of your own", "Pack two tools. Can you choose the outing later?"),
    ("bells", "The last chair under the willows", "Keep a promise to your father and let two friends change their plans."),
    ("kettle", "Two minutes", "Follow one missing second from a cup of tea to a sold-out market stall."),
    ("gangway", "Gangway", "Ask a porter to stop the crossing. Move the request by one tick."),
    ("alley", "Alley of Ovens", "Cover a shift and follow the consequences to a different generation."),
    ("winter", "Winter freight", "Find a delivery that a flood could save. Check who paid for it."),
    ("trade", "Apprenticeship", "Offer a lesson, then let the pupil decide whether to work."),
    ("hook", "Fourth hook", "Try to save one basket after the storage rack fills."),
    ("shade", "Moon cloth", "Leave both skies open for the next maker."),
    ("watch", "Bronze Watch", "Read a signal through two moving shutters before a crossing closes."),
    ("load", "Shared weight", "Turn an elbow early enough to keep a handoff clear."),
    ("light", "Light and water", "Look at the ford from 144 metres, then close a lamp room."),
]


def owners():
    files = sorted((ROOT / "subsystems").glob("*/m7-d*-*.md"))
    index = {}
    for path in files:
        num = int(re.fullmatch(r"m7-d(\d+)-.+\.md", path.name)[1])
        pillar = int(path.parent.name.split("-", 1)[0])
        k.require(num not in index and 1 <= pillar <= len(PILLARS), f"owner D{num}")
        index[num] = (pillar, path.relative_to(ROOT).as_posix())
    k.require(index.keys() == set(range(1, 45)), "all 44 owners are required")
    return index


def target(href):
    """Constrain the local evidence browser to existing sources inside this kit."""
    path, _, fragment = href.partition("#")
    k.require(re.fullmatch(r"[a-zA-Z0-9_./-]+", path)
              and not ({"", ".", ".."} & set(path.split("/"))), f"nonlocal path {path}")
    local = (ROOT / path).resolve()
    local.relative_to(ROOT)
    k.require(local.is_file(), f"missing source {path}")
    if "#" in href:
        k.require(local.suffix == ".html" and re.fullmatch(r"[a-zA-Z0-9_-]+", fragment)
                  and local.read_text(encoding="utf-8").count(f'id="{fragment}"') == 1,
                  f"missing study {href}")
    return href


def studies():
    return [dict(label=name, hint=hint, href=target(f"m7-{slug}.html" if slug in ("afternoon", "bells")
                                                   else "m7-valley-lab.html#" + slug))
            for slug, name, hint in STUDIES]


def responsibilities(paths):
    """The developer guide names the whole design. Each card highlights one experiment."""
    rows = {}
    guide = (ROOT.parent / "README.md").read_text(encoding="utf-8")
    for line in guide.splitlines():
        fields = re.fullmatch(r"\| \[D(\d+)\]\(designs/(subsystems/[^)]+)\) \| [^|]+ \| ([^|]+) \|", line)
        if fields is None:
            continue
        num = int(fields[1])
        k.require(num not in rows and num in paths and paths[num][1] == fields[2], "design index")
        rows[num] = fields[3].replace("`", "")
    k.require(rows.keys() == paths.keys(), "incomplete design index in README")
    return rows


def catalog(cards):
    paths = owners()
    roles = responsibilities(paths)
    row = {}
    for num, suite, title, question, change, result, limit, links in cards:
        k.require(type(num) is int and num in paths and num not in row, "design ID")
        k.require(suite is None or suite in k.SUITES, f"suite for D{num}")
        k.require(1 <= len(links) <= 4 and "Design" not in links, f"source list for D{num}")
        k.require(all(s and s.isprintable() for s in (title, question, change, result, limit, *links)),
                  f"empty or multiline entry for D{num}")
        pillar, location = paths[num]
        refs = {"Design": location, **links}
        k.require(len(set(refs.values())) == len(refs), f"duplicate link for D{num}")
        row[num] = dict(id=num, pillar=pillar, role=roles[num], title=title, question=question, change=change, result=result,
                        limit=limit, suite=suite,
                        links=[dict(label=label, href=target(url)) for label, url in refs.items()])
    k.require(row.keys() == paths.keys(), f"missing designs {sorted(paths.keys() - row.keys())}")
    return [row[num] for num in paths]


def cost(a, b, orders):
    tag, _, result = d.compare(a, b, orders)

    def counter(key):
        return [a[key][1], b[key][1]] if a[key] and b[key] else None

    clocks = mad = change = wins = None
    if a["us"] and b["us"]:
        x, y = ([t[1] for t in row["us"]] for row in (a, b))
        clocks = [median(x), median(y)]
        mad = [median(abs(t - center) for t in arr) for arr, center in zip((x, y), clocks)]
        if result:
            change = round(median(100 * (v - u) / u for u, v in zip(x, y)), 6)
            wins = list(result[:2])
    return dict(id=a["id"], name=b["name"], pins=tag, times=clocks, mad=mad, delta=change,
                wins=wins, work=counter("work"), bytes=counter("bytes"))


def work_catalog(index=None):
    if index is None:
        index = m7_work.WorkIndex()
    ids = {path: num for num, (_, path) in owners().items()}
    return work.catalog(index, m7_work.m7, ids)


def summarize(pair, current, designs):
    suites = []
    for key, (label, _, _, count) in k.SUITES.items():
        a, b = (record["suites"][key] for record in (pair["before"], current))
        orders = [dict(row)[key] for row in pair["order"]]
        rows = [cost(old, new, orders) for old, new in zip(a["rows"], b["rows"])]
        k.require(len(rows) == count, "incomplete comparison")
        suites.append(dict(key=key, label=label, source=target(f"tools/{key}.rs"),
                           tests=[a["tests"], b["tests"]], rows=rows))
    index = m7_work.WorkIndex()
    return dict(version=1, pillars=PILLARS, designs=designs, studies=studies(), machine=current["host"],
                arch=current["machine"], compiler=current["rustc"].splitlines()[0], runs=current["runs"],
                suites=suites, work=work_catalog(index), calendar=work.calendar(index, m7_work.m7))


def render(data):
    raw = json.dumps(data, ensure_ascii=True, allow_nan=False, sort_keys=True, separators=(",", ":"))
    return ("// Generated from fieldbook/entries.py and checked kernel records by m7_fieldbook.py.\n"
            "window.sapphireFieldbook=" + raw.replace("<", r"\u003c") + ";\n").encode("ascii")


def source():
    pair, current = d.published()
    return render(summarize(pair, current, catalog(entries.CARDS)))


def main():
    command = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    options = command.add_mutually_exclusive_group(required=True)
    options.add_argument("--write", action="store_true", help="update the offline data file")
    options.add_argument("--check", action="store_true", help="rebuild and compare without changing files")
    args = command.parse_args()
    try:
        expected = source()
        if args.write:
            OUTPUT.write_bytes(expected)
        elif OUTPUT.read_bytes() != expected:
            raise ValueError("fieldbook data differs from the measured records or design guide")
    except (OSError, KeyError, TypeError, ValueError) as exc:
        command.exit(1, f"m7_fieldbook: {exc}\n")
    print(f"Fieldbook covers {len(entries.CARDS)} designs and {len(STUDIES)} studies.")


if __name__ == "__main__":
    main()
