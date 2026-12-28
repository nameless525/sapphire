"""Construct the M7 positive interface split used by the schedule and soak trials."""

if __package__:
    from . import m7, m7_staffing as staffing
else:
    import m7
    import m7_staffing as staffing


def witness(packages, joined, phase):
    """Return half-day costs and a complete five-owner calendar for this split."""
    ticks = staffing.durations(packages, joined)
    prices = {"R3.mobile": 11, "I20.capture": 4}
    for key in m7.PARTS:
        ticks[key] = prices.get(key, 1)
        parent = key.split(".")[0]
        ticks[parent] -= ticks[key]
        if ticks[parent] < 1:
            raise ValueError(f"{parent} needs a positive residual after funding {key}")

    def interval(keys):
        return {k: joined[k] & keys for k in keys}

    # Longest remaining tail first reaches A's path floor, including
    # the private start and integration reserve for D3.
    a = interval({k for k in phase if phase[k] == "A"} | {"A.receipt"})
    jobs = staffing.dispatch(a, ticks, 0, None, tail=True)

    # Replay the receipt order after each priority exchange. The first
    # removes a mid-calendar gap, the second aligns the last five finishes.
    middle = interval({k for k in phase if phase[k] not in ("A", "H")} | {"H.ready"})
    start = jobs["A.receipt"].end
    seed, _ = staffing.receipt_schedule(middle, ticks, start, phase)
    for left, right in (("VX3", "AI4"), ("LC13", "IS6")):
        rank = {k: (j.start, j.owner) for k, j in seed.items() if j.owner}
        rank[left], rank[right] = rank[right], rank[left]
        seed = staffing.dispatch(middle, ticks, start, None, priority=rank)
    jobs.update(seed)

    h = interval({k for k in phase if phase[k] == "H"})
    jobs.update(staffing.dispatch(h, ticks, jobs["H.ready"].end, None))
    staffing.verify(jobs, joined, ticks)
    return ticks, jobs
