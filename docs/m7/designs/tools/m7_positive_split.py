"""Construct the M7 positive interface split used by the schedule and soak trials."""

if __package__:
    from . import m7, m7_staffing as staffing
else:
    import m7
    import m7_staffing as staffing


def witness(packages, joined, phase):
    """Return half-day costs and a complete five-owner calendar for this split."""
    ticks = staffing.durations(packages, joined)
    # I20.capture lies on A's longest path, so it gets the least. What R3.mobile gets fits beside that path.
    prices = {**m7.PART_TICKS, "R3.mobile": 8, "I20.capture": 1}
    for key in m7.PARTS:
        ticks[key] = prices.get(key, 1)
        parent = key.split(".")[0]
        ticks[parent] -= ticks[key]
        if ticks[parent] < 1:
            raise ValueError(f"{parent} needs a positive residual after funding {key}")

    def interval(keys):
        return {k: joined[k] & keys for k in keys}

    # Back from A's receipt, whatever lies behind the longest path goes first.
    # That reaches A's path floor, with D3's private start and integration reserve.
    a = interval({k for k in phase if phase[k] == "A"} | {"A.receipt"})
    paths = staffing._path_costs(a, set(a), ticks)
    jobs = staffing.backward_schedule(a, ticks, {k: (-paths[k], -ticks[k]) for k in a})

    # The receipt order fills the middle without a gap that costs a half-day.
    middle = interval({k for k in phase if phase[k] not in ("A", "H")} | {"H.ready"})
    seed, _ = staffing.receipt_schedule(middle, ticks, jobs["A.receipt"].end, phase)
    jobs.update(seed)

    h = interval({k for k in phase if phase[k] == "H"})
    jobs.update(staffing.dispatch(h, ticks, jobs["H.ready"].end, None))
    staffing.verify(jobs, joined, ticks)
    return ticks, jobs
