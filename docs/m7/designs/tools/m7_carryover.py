#!/usr/bin/env python3
"""Check the register of what M6 left to M7, and list what a package inherits (Python 3.9+, stdlib only).

designs/m7-m6-carryover.md owns the rows, and none is ever removed: a row that is done starts "Closed in". Each names its item, where M6 recorded it, its M7 owners and the work it adds.
An owner is a package of designs/m7-plan.md, linked to its brief, or the maintainer with what it takes, or "Not in M7" with a reason.
"""
import argparse
from collections import Counter
import json
from pathlib import Path
import re
import sys

if __package__:
    from .m7 import TRACKS, visible_tables
else:
    if __name__ == "__main__" and sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from m7 import TRACKS, visible_tables

D = Path(__file__).resolve().parents[1]
REGISTER = D / "m7-m6-carryover.md"
MANIFEST = D / "m7-manifest.json"
COLUMNS = ["ID", "What is open", "Recorded in M6", "M7 owner", "Adds"]
# M6's own sizes: S is hours to a day, M a few days, L a week or more. These days only add them up.
# A row its owner already covers, or that a person, a device or a decision settles, adds none (—).
DAYS = {"S": 1.0, "M": 3.0, "L": 7.0}
OWNER = re.compile(r"\[([A-Z]+\d+)\]\(m7-plan\.md#pkg-([a-z]+\d+)\)")
OWNERS = re.compile(rf"{OWNER.pattern}(?:, {OWNER.pattern})*")
OTHER = re.compile(r"Maintainer · \S.*|Not in M7: \S.*")
SOURCE = re.compile(r"\[[^\]]+\]\([^)]+\)")
# How many rows the register holds. Raise it with each row added, so that losing any row is refused.
ROWS = 162
FIRST = ["Row", "Why it comes first", "Who"]
FIRST_ID = re.compile(r"\[(C\d{3})\]\(#(c\d{3})\)")
ROW_ID = re.compile(r"(?:<a id=\"(c\d{3})\"></a>)?(C\d{3})")
CLOSED = re.compile(r"(?:\*\*)?Closed in \[?#\d+")


def rows(path=REGISTER):
    """Read every register table, in document order."""
    found = []
    for table in visible_tables(path):
        if table[0] == COLUMNS:
            found += [dict(zip(COLUMNS, cells)) for cells in table[1:]]
        elif any(ROW_ID.fullmatch(cells[0]) for cells in table):
            raise SystemExit(f"{path.name}: a table with the register's rows needs the header {' | '.join(COLUMNS)}")
    return found


def closed(row):
    """Say whether a change has already removed the row's need."""
    return CLOSED.match(row["What is open"]) is not None


def first_table(register, path=REGISTER):
    """Return each problem of "Before M7 starts": its rows are open ones of the register, with the same owners."""
    known = {ROW_ID.fullmatch(row["ID"])[2]: row for row in register if ROW_ID.fullmatch(row["ID"])}
    tables = [table[1:] for table in visible_tables(path) if table[0] == FIRST]
    if len(tables) != 1:
        return [f"{path.name} needs one table with the header {' | '.join(FIRST)}"]
    problems = []
    for link, _, who in tables[0]:
        match = FIRST_ID.fullmatch(link)
        if not match or match[1].lower() != match[2] or match[1] not in known:
            problems.append(f"{link}: the first table links to no row of the register")
            continue
        row = known[match[1]]
        if closed(row):
            problems.append(f"{match[1]}: closed, and still in the first table")
        if who != (row["M7 owner"] if OWNER.match(row["M7 owner"]) else row["M7 owner"].split(" ·")[0].split(":")[0]):
            problems.append(f"{match[1]}: the first table names other owners than its row")
    return problems


def audit(register, packages):
    """Return each problem that would leave an item of M6 without a home."""
    problems, seen = [], []
    for row in register:
        match = ROW_ID.fullmatch(row["ID"])
        name = match[2] if match else row["ID"]
        if not match or match[1] != name.lower():
            problems.append(f"{name}: the ID needs the form <a id=\"c001\"></a>C001")
        seen.append(name)
        for column in ("What is open", "M7 owner"):
            if not row[column].strip(" -—"):
                problems.append(f"{name}: {column} is blank")
        if row["What is open"].lstrip("* ").lower().startswith("closed") and not closed(row):
            problems.append(f"{name}: a closed row starts \"Closed in #<pull request>\"")
        if not SOURCE.search(row["Recorded in M6"]):
            problems.append(f"{name}: no link says where M6 recorded it")
        owner, adds = row["M7 owner"], row["Adds"]
        if adds not in {*DAYS, "—"}:
            problems.append(f"{name}: adds {adds or 'blank'} is none of {', '.join(DAYS)} or —")
        if OWNERS.fullmatch(owner):
            for link in OWNER.finditer(owner):
                if link[1].lower() != link[2]:
                    problems.append(f"{name}: {link[1]} links to {link[2]}")
                if link[1] not in packages:
                    problems.append(f"{name}: {link[1]} is no package of the plan")
        elif not OTHER.fullmatch(owner):
            problems.append(f"{name}: the owner is none of linked packages, \"Maintainer · <what it takes>\" "
                            "or \"Not in M7: <why>\"")
        elif adds in DAYS:
            problems.append(f"{name}: only a package's row adds days")
    problems += [f"{name}: listed {n} times" for name, n in Counter(seen).items() if n > 1]
    if len(seen) == len(set(seen)) and seen != [f"C{n:03}" for n in range(1, len(seen) + 1)]:
        problems.append("The IDs do not count up from C001 without a gap")
    return problems


def summary(register):
    """Count open rows and their days by the track of the first owner."""
    tracks, days = Counter(), 0.0
    for row in register:
        if closed(row):
            continue
        link = OWNER.match(row["M7 owner"])
        tracks[re.match("[A-Z]+", link[1])[0] if link else row["M7 owner"].split(":")[0].split(" ·")[0]] += 1
        days += DAYS.get(row["Adds"], 0.0) if link else 0.0
    return tracks, days


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--owner", metavar="ID", help="list the rows a package names, first or second")
    args = parser.parse_args(argv)
    packages = json.loads(MANIFEST.read_text(encoding="utf-8"))["packages"]
    register = rows()
    problems = audit(register, packages) + first_table(register)
    if len(register) != ROWS:
        problems.append(f"{REGISTER.name} has {len(register)} rows and ROWS here says {ROWS}: "
                        "close a row, never remove it, and raise ROWS with one added")
    if problems:
        raise SystemExit("\n".join(problems))
    if args.owner:
        if args.owner not in packages:
            parser.error(f"{args.owner} is no package of the plan")
        mine = [row for row in register if not closed(row) and args.owner in {m[1] for m in OWNER.finditer(row["M7 owner"])}]
        for row in mine:
            print(f"{ROW_ID.fullmatch(row['ID'])[2]} [{row['Adds']}] {row['What is open']}")
        print(f"{args.owner} inherits {len(mine)} of M6's {sum(not closed(row) for row in register)} open items.")
        return
    tracks, days = summary(register)
    order = {name: n for n, name in enumerate(TRACKS)}
    print(f"{sum(tracks.values())} open items of M6 have an owner, {len(register) - sum(tracks.values())} closed, about {days:g} days of work: " +
          ", ".join(f"{name} {n}" for name, n in sorted(tracks.items(), key=lambda t: (order.get(t[0], 99), t[0]))) + ".")


if __name__ == "__main__":
    main()
