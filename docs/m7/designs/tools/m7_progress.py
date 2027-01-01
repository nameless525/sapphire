#!/usr/bin/env python3
"""What of M7 is built, held against the plan's graph, and what to begin next.

integration/progress.tsv has a row for every package or interface that has begun:

- days_left: days of building still to do, at most, and never more than its price.
  0 is built. A timing that only waits for its machine is none of them.
- takes: what it takes from each prerequisite that isn't built yet, whether its own
  row in the plan names that one or a spike does. Nothing can be taken from what hasn't
  begun, and an edge for which nothing can be named isn't one.
- after: what the rest of it waits for. The graph can't say that: it orders starts.
- gives: what somebody takes from it who needs it, and for whom its own rest waits. Without
  that the two would wait for each other. It has to be there already.
- basis: why those days.

integration/order.tsv has the order for one builder, which somebody wrote: the graph knows
what has to wait and not what's worth doing first. A package can come more than once, with the
days of each part. progress.tsv and the plan own the days: what's done comes off the front, and
what's been added goes to a package's last part.

The engine's contract for formats has the order in which M7 writes their versions,
and by whom. The graph has to keep that order too.
"""
from graphlib import CycleError, TopologicalSorter
import re

HEADER = "package days_left takes after gives basis"
ORDER = "step package days what"
_FORMAT = re.compile(r'^("[^"]+"|\w+) = \{.* next = \[(.*)\] \}$', re.M)
_VERSION = re.compile(r'\{ version = \d+, package = "(\w+)"(, written = true)? \}')
# Who the contract names for a mend that is no package's.
REPAIR = "repair"


def _require(condition, message):
    if not condition:
        raise SystemExit(message)


def _names(keys):
    return ", ".join(sorted(keys))


def load(path, table, known):
    """`table` splits a register's rows, `known` holds every package and interface."""
    def pairs(key, cell, word):
        parts = [] if cell == "-" else [part.partition(": ")[::2] for part in cell.split("; ")]
        named = dict(parts)
        _require(len(named) == len(parts) and all(named.values()), f"{key} doesn't say what {word}")
        return named

    rows = {}
    for key, left, takes, after, gives, basis in table(path, HEADER):
        _require(key in known and key not in rows, f"Unknown or repeated {key} in {path.name}")
        _require(re.fullmatch(r"\d{1,3}(\.[05])?", left), f"{key} has {left} days left, and half days are the least")
        takes, gives = pairs(key, takes, "it takes from whom"), pairs(key, gives, "it gives to whom")
        waits = set() if after == "-" else set(after.split())
        _require(waits <= known.keys() - {key}, f"{key} waits for something unknown")
        _require(basis != "-" and not any("|" in text for text in (basis, *takes.values(), *gives.values())),
                 f"{key} needs a reason for its days left")
        rows[key] = dict(days_left=float(left), takes=takes, after=sorted(waits), gives=gives, basis=basis)
    return rows


def load_order(path, table, known):
    """Returns (step, package, days, what it gives) as they're written."""
    parts, step = [], 0
    for number, key, days, what in table(path, ORDER):
        _require(key in known, f"Unknown {key} in {path.name}")
        _require(number in (str(step or 1), str(step + 1)), f"{path.name} has step {number} after {step}")
        _require(re.fullmatch(r"\d{1,2}(\.[05])?", days) and float(days),
                 f"{path.name} gives {key} {days} days, and half days are the least")
        _require(what != "-" and "|" not in what, f"{path.name} doesn't say what {key} gives in step {number}")
        step = int(number)
        parts.append((step, key, float(days), what))
    return parts


def writers(path):
    """The packages that write each format's next versions, in order, and whether they have."""
    formats = {}
    for name, versions in _FORMAT.findall(path.read_text(encoding="utf-8")):
        rows = [(package, bool(written)) for package, written in _VERSION.findall(versions)]
        _require(len(rows) == versions.count("{") and rows, f"Can't read the next versions of {name} in {path.name}")
        formats[name.strip('"')] = rows
    _require(formats, f"No versions in {path.name}")
    return formats


def _before(key, deps):
    seen, pending = set(), [key]
    while pending:
        new = deps[pending.pop()] - seen
        seen |= new
        pending += new
    return seen


def _met(progress, key, refs):
    """The prerequisites that `key` still has to wait for: none that already gives it what it takes."""
    return {ref for ref in refs if key not in progress.get(ref, {}).get("gives", ())}


def check(progress, formats, deps, prices, halves=()):
    """`deps` has every prerequisite, those of the spikes among them, and `prices` the days of each package.

    `halves` has who waits with one half only, and for what of whom.
    """
    built = {key for key, row in progress.items() if not row["days_left"]}
    for key, row in progress.items():
        _require(row["days_left"] <= prices.get(key, row["days_left"]),
                 f"{key} has more days left than its price")
        unbuilt = deps[key] - built
        silent = unbuilt - row["takes"].keys()
        _require(not silent, f"{key} has begun and {_names(silent)} isn't built. Say in progress.tsv what {key} takes "
                             "from it, or take the edge out of the plan")
        stale = row["takes"].keys() - unbuilt
        _require(not stale, f"progress.tsv has {key} take something from {_names(stale)}, which is built or no "
                            "prerequisite")
        early = row["takes"].keys() - progress.keys()
        _require(not early, f"{key} can't have taken anything from {_names(early)}, which hasn't begun")
        _require(not row["after"] or key not in built and built.isdisjoint(row["after"]),
                 f"progress.tsv has {key} wait for {_names(row['after'])}, though one of them is built")
        later = set(row["after"]).union(*(_before(ref, deps) for ref in row["after"]))
        for taker in row["gives"]:
            _require(taker in deps and key in deps[taker], f"{taker} takes something from {key} and doesn't need it")
            _require(taker in later, f"{key} gives {taker} something, though its rest doesn't wait for {taker}. Then "
                                     f"{taker} waits until {key} is built")
    for key, needs in dict(halves).items():
        silent = needs.keys() - built - set(progress[key]["after"]) if key in progress.keys() - built else ()
        _require(not silent, f"{key} has begun, and half of it waits for {_names(silent)}. Say so under `after` in "
                             "progress.tsv")
    try:
        TopologicalSorter({key: _met(progress, key, refs) | set(progress.get(key, {}).get("after", ()))
                           for key, refs in deps.items()}).prepare()
    except CycleError as error:
        raise SystemExit("What's left waits for itself: " + " -> ".join(error.args[1])) from None

    for name, rows in formats.items():
        rows = [row for row in rows if row[0] != REPAIR]
        for package, written in rows:
            _require(package in deps, f"{name} has a version for {package}, which the plan doesn't know")
            _require(not written or package in progress, f"{package} has written {name}: give it a row in progress.tsv")
            _require(written or package not in built, f"{package} can't be built before it has written {name}")
        for (first, _), (second, _) in zip(rows, rows[1:]):
            _require(first == second or first in _before(second, deps),
                     f"{second} writes {name} after {first}, so the plan has to say that it needs {first}")


def ordered(parts, left):
    """`parts` of load_order() that still take days, with those days."""
    more = dict(left)
    for _, key, days, _ in parts:
        more[key] -= days
    rows = []
    for n, (step, key, days, what) in enumerate(parts):
        if more[key] < 0:
            done = min(days, -more[key])
            more[key] += done
            days -= done
        elif key not in (part[1] for part in parts[n + 1:]):
            days += more[key]
        if days:
            rows.append((step, key, days, what))
    return rows


def check_order(parts, progress, deps, left, phase):
    """One phase with all that's left of it, and nobody before what they need."""
    stages, keys = {phase[part[1]] for part in parts}, {part[1] for part in parts}
    _require(len(stages) == 1, f"order.tsv is for one phase, and it has {_names(stages)}")
    missing = {key for key in left if left[key] and phase[key] in stages} - keys
    _require(not missing, f"order.tsv leaves out {_names(missing)}")
    first, last = {}, {}
    for n, (_, key, *_) in enumerate(ordered(parts, left)):
        first.setdefault(key, n)
        last[key] = n
    for key in first:
        # Whatever has begun has what it takes, and can't end before those it takes it from.
        begun = key in progress
        needs = _met(progress, key, deps[key]) | set(progress[key]["after"] if begun else ())
        for before in sorted(needs & last.keys()):
            _require(last[before] < (last if begun else first)[key],
                     f"order.tsv has {key} {'end' if begun else 'begin'} before {before} is built")


def order(progress, deps, days, engineers):
    """Whoever is free takes what can begin and has the longest chain of days behind it.

    Whatever has begun has what it takes, so only `after` holds up the rest of it. Who is
    given what it needs doesn't wait for the giver.
    Returns (package, first day, last day) in the order they're taken.
    """
    waits = {key: set(progress[key]["after"]) if key in progress else _met(progress, key, refs)
             for key, refs in deps.items()}
    days = {key: progress[key]["days_left"] if key in progress else days[key] for key in deps}
    chain = dict(days)
    for key in reversed(list(TopologicalSorter(waits).static_order())):
        for before in waits[key]:
            chain[before] = max(chain[before], days[before] + chain[key])
    place = {key: n for n, key in enumerate(deps)}
    pending = sorted(deps, key=lambda key: (-chain[key], place[key]))
    done, running, taken, now = set(), [], [], 0.0
    while pending:
        # What takes no days (what's built, and the barriers) is done as soon as it can be, by nobody.
        key = next((key for key in pending
                    if waits[key] <= done and (not days[key] or len(running) < engineers)), None)
        if key is None:
            now = min(running)[0]
            done.update(key for end, key in running if end == now)
            running = [row for row in running if row[0] != now]
            continue
        pending.remove(key)
        if days[key]:
            running.append((now + days[key], key))
            taken.append((key, now, now + days[key]))
        else:
            done.add(key)
    return taken


def render(progress, deps, days, phase, parts, count=10, receipt=None, times=None, halves=()):
    """The first section of the schedule.

    Once the first part of `receipt` in the order is done, the phase is signed. Its rest takes what `times` lists.
    """
    def link(key):
        return f"[`{key}`](m7-plan.md#pkg-{key.partition('.')[0].lower()})"

    one, three = (order(progress, deps, days, n) for n in (1, 3))
    stage = phase[one[0][0]]
    left = [(start, end) for key, start, end in three if phase[key] == stage]
    own = {key: progress[key]["days_left"] if key in progress else days[key] for key in deps}
    check_order(parts, progress, deps, own, phase)
    written = ordered(parts, own)
    signed, parted = 0, [key for _, key, *_ in written].count(receipt) > 1
    if parted:
        for _, key, took, _ in written:
            signed += took
            if key == receipt:
                break
    split = (f": {signed:g} until {link(receipt)} signs its receipt, and {sum(row[2] for row in written) - signed:g} "
             f"after that for [the times that wait for their machine]({times})") if parted else ""
    out = [
        "## What comes next",
        "",
        f"[progress.tsv](tools/integration/progress.tsv) has a row for whatever has begun, with the days it has left at "
        f"most. What only waits for its machine isn't counted there. M7-{stage} has at most "
        f"**{sum(end - start for start, end in left):g} days** left{split}. Three engineers need "
        f"{max(end for _, end in left):g}.",
        "",
    ]
    if written:
        out += ["**One builder on one machine** takes it in this order. It's [written by hand](tools/integration/order.tsv), "
                "and the tools hold it to the graph and to the days left. A finding can make something else more urgent.",
                "", "| Step | Work | Days | From day | What it gives |", "|---:|---|---:|---:|---|"]
        day = 0.0
        for step, key, took, what in written:
            out.append(f"| {step} | {link(key)} | {took:g} | {day:g} | {what} |")
            day += took
        out.append("")
    out += ["**Several engineers.** Whoever is free takes what can begin and has the longest chain of days behind it. "
            "That's all this order knows.", ""]
    rosters = {"Three engineers": three} if written else {"One engineer": one, "Three engineers": three}
    out += ["| |" + "".join(f" {name} | From day |" for name in rosters), "|---:|" + "---|---:|" * len(rosters)]
    for n, taken in enumerate(zip(*(rows[:count] for rows in rosters.values())), 1):
        out.append(f"| {n} |" + "".join(f" {link(key)} | {start:g} |" for key, start, _ in taken))
    notes = [f"Half of {link(key)} waits for {link(before)}: {what}. This order can't say so until {link(key)} has "
             "begun. From then on progress.tsv has it under `after`."
             for key, needs in dict(halves).items() if key not in progress
             for before, what in needs.items() if progress.get(before, {}).get("days_left", 1)]
    if notes:
        out += ["", *notes]
    out += ["", "| Begun | Days left | Takes from what isn't built | Its rest waits for | Why |", "|---|---:|---|---|---|"]
    for key, row in progress.items():
        if row["days_left"]:
            takes = "; ".join(f"{link(k)}: {what}" for k, what in row["takes"].items()) or "—"
            after = ", ".join(link(k) + (f", which takes {row['gives'][k]}" if k in row["gives"] else "")
                              for k in row["after"])
            after = "; ".join([after, *(f"{link(k)} takes {what}" for k, what in row["gives"].items()
                                        if k not in row["after"])] if after else []) or "—"
            out.append(f"| {link(key)} | {row['days_left']:g} | {takes} | {after} | {row['basis']} |")
    built = [link(key) for key, row in progress.items() if not row["days_left"]]
    return out + ["", "**Built:** " + ", ".join(built) + ".", ""]
