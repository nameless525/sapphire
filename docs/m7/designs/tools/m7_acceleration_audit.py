"""Replay M7 staffing witnesses without importing the scheduler or its cost model."""
from collections import defaultdict
from graphlib import TopologicalSorter

if __package__:
    from . import m7
else:
    import m7


def _row(values, key):
    if (not isinstance(values, (tuple, list)) or len(values) != 5
            or any(type(n) is not int or n < 0 for n in values)):
        raise ValueError(f"{key} requires five nonnegative integers")
    return values


def _budgets(index, priced):
    ticks = {}
    for key, package in index.packages.items():
        budget = 2 * package["baseline_days"]
        if budget <= 0 or not float(budget).is_integer():
            raise ValueError(f"Invalid half-day budget for {key}")
        ticks[key] = int(budget)
    for key in m7.PARTS:
        parent = key.partition(".")[0]
        ticks[key] = {"R3.mobile": 3, "I20.capture": 4}.get(key, 1) if priced else 0
        ticks[parent] -= ticks[key]
        if ticks[parent] < 1:
            raise ValueError(f"No residual for {parent}")
    return ticks


def audit(index, jobs, splits, roster, charge, *, priced=True):
    """Raise ValueError on an invalid witness. Times are half-days since M6.

    Each job gives (lead, start, end, side, extra), with 1-based slots local
    to A, B1–S or H and zero for absent roles. Splits give effort by piece,
    excluding the per-helper charge paid on the lead's uninterrupted shift.
    """
    if type(charge) is not int or charge < 0 or type(priced) is not bool:
        raise ValueError("Expected nonnegative integer charge and boolean priced")
    if not isinstance(roster, dict) or roster.keys() != {"A", "B", "H"}:
        raise ValueError("Expected rosters for A, B and H")
    for stage, skills in roster.items():
        if (not isinstance(skills, (tuple, list)) or not skills
                or any(not isinstance(s, str) or not s or set(s) - set("12345") for s in skills)):
            raise ValueError(f"Invalid qualifications in {stage}")
    if not isinstance(splits, dict) or not splits.keys() <= index.packages.keys() or (splits and not priced):
        raise ValueError("Only priced residual packages may be split")
    ticks = _budgets(index, priced)
    if not isinstance(jobs, dict) or not jobs.keys() == ticks.keys() == index._edges.keys() == index.phase.keys():
        raise ValueError("Expected exactly the M7 packages and interfaces")

    busy = defaultdict(list)
    for key, job in jobs.items():
        lead, start, end, side_slot, extra_slot = _row(job, key)
        head = side = extra = 0
        duration = ticks[key]
        if key in splits:
            head, main, side, extra, tail = _row(splits[key], key)
            verification = 2 * index.packages[key]["verification_days"]
            if (sum(splits[key]) != duration or head < 1 or not 0 < side <= main
                    or extra > side or tail < max(2, verification)):
                raise ValueError(f"Invalid split effort or verification reserve for {key}")
            duration = head + main + tail + charge * (1 + bool(extra))
        if end - start != duration:
            raise ValueError(f"Wrong duration for {key}, expected {duration} ticks")
        phase = index.phase[key]
        stage = phase if phase in ("A", "H") else "B"
        path = index.designs[key.partition(".")[0]]["path"]
        pillar = str(int(path.split("/")[1][:2]))
        for slot, at, length in ((lead, start, duration), (side_slot, start + head, side),
                                 (extra_slot, start + head, extra)):
            if bool(slot) != bool(length):
                raise ValueError(f"Missing or spurious worker for {key}")
            if slot:
                if slot > len(roster[stage]) or pillar not in roster[stage][slot - 1]:
                    raise ValueError(f"Unqualified or unknown {stage} slot {slot} for {key}")
                busy[stage, slot].append((at, at + length, key))

    # Check the campaign checkpoint even where no direct code edge exists.
    receipt = m7.CAMPAIGN_RECEIPT
    ready = max(jobs[k][2] for k in receipt["requires"])
    for key in receipt["consumers"]:
        if jobs[key][1] < ready:
            raise ValueError(f"{key} precedes {receipt['checkpoint']}")
    for key, join in m7.FINISH_JOINS.items():
        deadline = jobs[key][2] - join["reserved_half_days"]
        if any(jobs[k][2] > deadline for k in join["requires"]):
            raise ValueError(f"{key} lacks its reserved finish join")

    # Reconstruct the release barriers from actual finishes, including any
    # interfaces assigned to an earlier phase than their parent.
    a_end = max(jobs[k][2] for k, p in index.phase.items() if p == "A")
    h_ready = max(jobs[k][2] for k, p in index.phase.items() if p != "H")
    TopologicalSorter(index._edges).prepare()  # Zero-time cycles can pass time comparisons.
    for key, deps in index._edges.items():
        phase = index.phase[key]
        release = 0 if phase == "A" else h_ready if phase == "H" else a_end
        ready = max(release, max((jobs[k][2] for k in deps), default=0))
        start = jobs[key][1]
        if start < ready or (not ticks[key] and start != ready):
            raise ValueError(f"{key} starts at {start}, ready at {ready}")

    for (stage, slot), intervals in busy.items():
        intervals.sort()
        for (_, end, prev), (start, _, key) in zip(intervals, intervals[1:]):
            if end > start:
                raise ValueError(f"{stage} slot {slot} overlaps on {prev} and {key}")
