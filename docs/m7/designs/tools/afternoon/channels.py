"""D14 / D44. Which travelers actually need to identify themselves?

A four-position code says what each ticket sends at launch. A dot sends
nothing. Equal letters cause equal pulses. A simultaneous pair counts twice.
This is a Studio search and a scalar reader for the variable-duration gate.
"""
import argparse
from itertools import combinations
import json
from pathlib import Path
import subprocess
import sys
from typing import NamedTuple

if __package__:
    from . import silence as desk
else:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from afternoon import silence as desk


# Well beyond every last possible receipt, for every admissible lag.
ABSENT = 1 << 31
# Last successful lag and corresponding base deadline with all four names.
FRONTIER = ((696, 516), (228, 792), (84, 1380))


def schemes(prefix=""):
    """One representative per partition of any subset of four tickets."""
    if len(prefix) == 4:
        yield prefix
    else:
        count = len(set(prefix) - {"."})
        for c in "." + "ABCD"[:count+1]:
            yield from schemes(prefix+c)


def groups(code):
    if type(code) is not str or len(code) != 4 or set(code) - set(".ABCD"):
        raise ValueError("use four A–D labels or dots in ticket order")
    return tuple((c, tuple(i for i in range(4) if code[i] == c))
                 for c in sorted(set(code) - {"."}))


def _possible(parts, launch, tick, lag, lost, heard):
    # Match each pulse to the earliest launch that could explain it.
    # Every skipped launch and every remaining expired one requires a loss.
    for label, group in parts:
        starts = sorted(launch[i] for i in group)
        j = 0
        for r in heard[label]:
            while j < len(starts) and starts[j] + lag < r:
                lost -= 1
                j += 1
            if j == len(starts) or starts[j] > r:
                return False
            j += 1
        lost -= sum(x + lag <= tick for x in starts[j:])
        if lost < 0:
            return False
    return True


def _heard(parts, tick, arrivals):
    by_label = {c: [] for c, _ in parts}
    if type(arrivals) is not tuple or len(arrivals) > 4:
        raise ValueError("expected up to four pulses")
    for pulse in arrivals:
        if type(pulse) is not tuple or len(pulse) != 2:
            raise ValueError("expected label and receipt tick")
        c, t = pulse
        if type(c) is not str or c not in by_label:
            raise ValueError("unknown pulse")
        desk.day.integer("receipt", t, 0, tick)
        by_label[c].append(t)
    for column in by_label.values():
        column.sort()
    return by_label


def omissions(code, tick, lag, lost, arrivals):
    """Return safe omission bits, zero for wait or −1 for an impossible record."""
    desk.limits(lag, lost)
    desk.day.integer("clock", tick, 0, 4200)
    parts = groups(code)
    heard = _heard(parts, tick, arrivals)
    safe = -1
    for h in desk.source():
        if _possible(parts, h.launch, tick, lag, lost, heard):
            safe &= h.stock()
    return safe


class Catalog(NamedTuple):
    labels: tuple
    ranks: tuple
    # Each action keeps a representative original launch and erasure set.
    origins: tuple


def project(code, lost):
    """Replace each label with arrival ranks after choosing hidden losses."""
    parts = groups(code)
    desk.limits(0, lost)
    labels = tuple(c for c, ids in parts for _ in ids)
    active = [i for _, ids in parts for i in ids]
    cuts = [cut for size in range(min(len(active), lost)+1)
            for cut in combinations(active, size)]
    table = {}
    for h in desk.source():
        forbidden = 7 ^ h.stock()
        if not forbidden:
            continue
        if max(h.launch) + 2400 >= ABSENT:
            raise ValueError("arrival and padding domains overlap")
        for cut in cuts:
            rank = tuple(x for _, ids in parts for x in sorted(
                ABSENT if i in cut else h.launch[i] for i in ids))
            witnesses = table.setdefault(rank, {})
            for bit in (1, 2, 4):
                if bit & forbidden:
                    witnesses.setdefault(bit, (h.launch, cut))
    return Catalog(labels, tuple(table), tuple(table.values()))


def _readback(code, catalog, lag, lost, line):
    a, b, time, *ids = line.split()
    if (a, b) != (str(lag), "0") or len(ids) != 3:
        raise ValueError("bad rank query readback")
    selected = []
    for bit, text in zip((1, 2, 4), ids):
        j = int(text) - 1
        if not 0 <= j < len(catalog.ranks) or bit not in catalog.origins[j]:
            raise ValueError("missing refusal")
        selected.append((catalog.ranks[j], *catalog.origins[j][bit]))
    # Build the last indistinguishable prefix directly from the ranked rows.
    arrivals = []
    first = None
    for c, column in zip(catalog.labels, zip(*(r for r, _, _ in selected))):
        lo, hi = min(column), max(column)
        if hi > lo + lag:
            first = min(lo + lag, ABSENT if first is None else first)
        elif hi != ABSENT:
            arrivals.append((c, hi))
    if time != ("inf" if first is None else str(first)):
        raise ValueError("nontight rank witness")
    through = 1800 + lag if first is None else first - 1
    common = tuple(sorted((p for p in arrivals if p[1] <= through), key=lambda p: p[1]))
    parts = groups(code)
    heard = _heard(parts, through, common)
    if not all(_possible(parts, x, through, lag, lost, heard) for _, x, _ in selected):
        raise ValueError("rank witness cannot occur on the actual channel")
    return dict(code=code, lost=lost, lag=lag, deadline=first, common=common,
                through=None if first is None else through,
                examples=[dict(forbids_omitting=tool, launch=x, lost=[i+1 for i in cut])
                          for tool, (_, x, cut) in zip(desk.day.TOOLS, selected)])


def check(native, code, lost, lags):
    """Verify each returned deadline and replay its lower bound without ranks."""
    lags = tuple(lags)
    if not lags:
        raise ValueError("at least one lag is required")
    for lag in lags:
        desk.limits(lag, lost)
    catalog = project(code, lost)
    # A constant padding coordinate lets the same solver handle complete silence.
    data = [f"m7-silence 1 {len(catalog.labels) or 1} 3 {len(catalog.ranks)}"]
    data.extend(" ".join(map(str, (sum(origins), *(rank or (ABSENT,)))))
                for rank, origins in zip(catalog.ranks, catalog.origins))
    data.extend(f"{lag} 0" for lag in lags)
    raw = subprocess.run([native], input="\n".join(data)+"\n", text=True,
                         capture_output=True, timeout=30, check=False)
    if raw.returncode:
        raise ValueError(f"rank solver failed for {code}, e={lost} — {raw.stderr.strip()}")
    lines = raw.stdout.splitlines()
    if len(lines) != len(lags):
        raise ValueError("incomplete rank readback")
    return [_readback(code, catalog, lag, lost, line) for lag, line in zip(lags, lines)]


def classify(native, deep=False):
    """For each loss budget tag equality at the frontier and eventual success."""
    for code in schemes():
        exact, works = [], []
        for lost, (last, base) in enumerate(FRONTIER):
            lags = range(last+2) if deep else (last,)
            rows = check(native, code, lost, lags)
            if deep:
                offsets = [ABSENT if r["deadline"] is None else r["deadline"]-r["lag"]
                           for r in rows]
                if any(a > b for a, b in zip(offsets, offsets[1:])):
                    raise ValueError("deadline base decreased")
                if offsets[0] < base or offsets[-1] != ABSENT:
                    raise ValueError("less information improved a named deadline")
            d = rows[last if deep else 0]["deadline"]
            exact.append(d == base + last)
            works.append(d is not None)
        yield code, tuple(exact), tuple(works)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--native", type=Path, required=True, help="compiled silence.rs")
    p.add_argument("--code", help="e.g. A..B, ABAB or AAAA")
    p.add_argument("--lag", type=int)
    p.add_argument("--lost", type=int)
    p.add_argument("--deep", action="store_true", help="sweep every intermediate lag")
    a = p.parse_args()
    try:
        native = a.native.resolve(strict=True)
        if a.code is not None:
            if a.deep or a.lag is None or a.lost is None:
                p.error("give --code, --lag and --lost together")
            print(json.dumps(check(native, a.code, a.lost, [a.lag])[0], indent=2))
        else:
            if a.lag is not None or a.lost is not None:
                p.error("a lag or loss query needs a code")
            print("code  same deadlines  same range  (columns for 0, 1, 2 losses)")
            for code, exact, works in classify(native, a.deep):
                print(code, "    ", " ".join("Y" if x else "." for x in exact),
                      "        ", " ".join("Y" if x else "." for x in works))
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        p.error(str(error))


if __name__ == "__main__":
    main()
