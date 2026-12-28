"""Every duration of one interruption. Offline extension of the day-seven study.

The gate does not know the length of the interruption when it commits to the
next launch. Its preemption budget stays at the advertised maximum. Once the
player is clear, a shorter hold can change which head goes first.
"""
from dataclasses import dataclass
from functools import lru_cache

from . import day

gate = day.oracle


@lru_cache(maxsize=1)
def _opening():
    q = gate.FOUR
    rows = gate.ticks(q, 1, day.HELD)
    prefix, holds = gate.policy(q, 1, day.HELD, rows, ())
    if holds or prefix[-1][1] + 1 != day.LAST:
        raise ValueError("day seven has a different interruption horizon")
    side = {ticket: i for i, queue in enumerate(q) for ticket, *_ in queue}
    empty = day.supply()[-1]
    ages = tuple(b - a for a, b in zip(empty.launch, empty.stop))
    return rows, tuple(prefix), side, ages


def _finish(taken, end):
    """Resume at an empty gate with no further hold. Match the original
    oracle's successor tests and deterministic ordering of viable heads.
    """
    rows, prefix, side, ages = _opening()
    a = sum(side[p] == 0 for p, _ in prefix[:taken])
    b = taken - a
    if not (rows[0, a, b][0] >> end & 1):
        raise ValueError("unsafe reopening")
    plan = dict(prefix[:taken])
    now, last = end, None
    while len(plan) < len(side):
        ok = []
        for n, (p, ready, due, lag), i, j in gate.heads(gate.FOUR, a, b):
            delta = 0 if last is None else gate.H + lag if n == last else gate.CLEAR
            start = max(now + delta, ready)
            if start <= due and rows[0, i, j][n+1] >> start & 1:
                ok.append((start, p, n, i, j))
        if not ok:
            raise ValueError("no safe continuation")
        now, p, last, a, b = min(ok)
        plan[p] = now
    launches = tuple(plan[i+1] for i in range(len(side)))
    return day.Landing(launches, tuple(t + dt for t, dt in zip(launches, ages)))


def play(request, duration):
    """Tick 853 and a zero duration denote the uninterrupted crossing."""
    day.integer("request", request, 0, day.LAST)
    if request == day.LAST:
        day.integer("no interruption", duration, 0, 0)
        return day.supply()[-1]
    day.integer("duration", duration, 1, day.HELD)
    prefix = _opening()[1]
    taken = sum(t < request for _, t in prefix)
    clear = prefix[taken-1][1] + gate.CLEAR if taken else 0
    return _finish(taken, max(request, clear) + duration)


@dataclass(frozen=True)
class Batch:
    """Requests first..last have identical prior launches and reopening tick."""
    first: int
    last: int
    clear: int
    end: int
    taken: int
    row: day.Landing

    @property
    def weight(self):
        return self.last - self.first + 1

    def inputs(self):
        for q in range(self.first, self.last + 1):
            yield q, self.end - max(self.clear, q)


@lru_cache(maxsize=1)
def batches():
    """Group by the number launched and the exact reopening tick, losslessly."""
    prefix = _opening()[1]
    lo, clear, out = 0, 0, []
    for taken, (_, hi) in enumerate(prefix):
        for end in range(max(lo, clear) + 1, max(hi, clear) + day.HELD + 1):
            # end-HELD <= max(q, clear) < end, with lo <= q <= hi.
            first = lo if clear >= end - day.HELD else max(lo, end - day.HELD)
            last = min(hi, end - 1)
            if first <= last:
                out.append(Batch(first, last, clear, end, taken, _finish(taken, end)))
        lo, clear = hi + 1, hi + gate.CLEAR
    out.append(Batch(day.LAST, day.LAST, 0, day.LAST, len(prefix), day.supply()[-1]))
    return tuple(out)


@lru_cache(maxsize=1)
def histories():
    """Equal true launches have identical field observations and desk stock."""
    return tuple(dict.fromkeys(b.row for b in batches()))


def clock_cases(limit=546):
    """One logical record per distinct launch transcript. BIT 1 means late awl."""
    day.integer("link delay", limit, 0, 2048)
    rows = histories()
    yield "m7-clock 1 4 %d %d" % (len(rows), limit)
    for row in rows:
        yield " ".join(map(str, (int(not row.stock() & 4), *row.launch)))



def cutoff(delay, *, advice=False):
    """Earliest guaranteed awl notice from independently delayed launches.

    All ticks are inclusive. None means that even eventual delivery cannot
    distinguish some two mornings. This closed form is for these four tickets.
    """
    day.integer("link delay", delay, 0, 65535)
    day.flag("advice", advice)
    if delay >= 546:
        return None
    if delay < (445 if advice else 337):
        return 516 + delay
    return min(792, 264 + delay) + delay


def notice(delay, receipts, *, advice=False):
    """Return True for a delayed awl using the received prefix alone.

    With advice=True the bit promises a safe action, and may also be
    positive when neither the awl nor the shuttle is late.

    Each input is its actual time of arrival or None if still pending. Source
    ticks, request IDs, future notices and opening states are absent. Requires
    the authenticated four-ticket gate and the stated latency contract.
    """
    t = cutoff(delay, advice=advice)
    if t is None:
        raise ValueError("ambiguous arrival histories")
    if type(receipts) is not tuple or len(receipts) != 4:
        raise ValueError("expected four receipt positions")
    for receipt in receipts:
        if receipt is not None:
            day.integer("receipt outside observed prefix", receipt, 0, t)
    first, second, _, fourth = receipts
    plausible = ((first is not None and first <= 516 + delay) or
                 (second is not None and second <= 180 + delay))
    return plausible and (fourth is None or first is not None and first + 42 < fourth)


def distinguish(x, y, delay):
    """First tick when the receipt boxes for two launches are disjoint."""
    return min((min(a, b) + delay for a, b in zip(x, y)
                if abs(a-b) > delay), default=None)


def bottleneck(delay, *, advice=False):
    """Return two complete inputs certifying the lower bound on the post."""
    day.integer("link delay", delay, 0, 65535)
    day.flag("advice", advice)
    if delay < (445 if advice else 337):
        return ((97, 528) if advice else (0, 517)), (0, 516)
    if delay < 546:
        y = min(708, 180 + delay)
        return (y - 528 if y > 528 else 0, min(528, y)), (181, 528)
    return (115, 528), (181, 1)



def _candidate(raw):
    """One standby tool must suffice with perfect stock information. Also
    protect the original two bags and Dad's break decided by the 264 flag.
    """
    missing = 7 ^ raw.stock()
    return missing in ((0, 1, 2) if raw.light() else (0, 4))


def continuations(batch):
    """Earliest completion of each FIFO interleaving after the actual hold.

    Time already spent draining the deck and every committed start are sunk.
    Offline control, at most six orders. No later interruption remains.
    """
    _, prefix, side, ages = _opening()
    a = sum(side[p] == 0 for p, _ in prefix[:batch.taken])
    plan = dict(prefix[:batch.taken])

    def visit(i, j, last, now):
        if len(plan) == len(side):
            times = tuple(plan[p+1] for p in range(len(side)))
            yield day.Landing(times, tuple(t + dt for t, dt in zip(times, ages)))
            return
        for n, (ticket, ready, due, lag), u, v in gate.heads(gate.FOUR, i, j):
            gap = 0 if last is None else gate.H + lag if n == last else gate.CLEAR
            tick = max(ready, now + gap)
            if tick <= due:
                plan[ticket] = tick
                yield from visit(u, v, n, tick)
                del plan[ticket]

    yield from visit(a, batch.taken - a, None, batch.end)


def displacement(old, new):
    """Count delays before summing them. Charge advances as changed launches."""
    dt = tuple(y-x for x, y in zip(old.launch, new.launch))
    return sum(t > 0 for t in dt), sum(max(0, t) for t in dt), sum(t != 0 for t in dt)


def divert(batch):
    """Counterfactual proposal at reopening, never a change to the live gate."""
    if _candidate(batch.row):
        return batch.row
    return min((x for x in continuations(batch) if _candidate(x)),
               key=lambda x: (displacement(batch.row, x), x.launch))


def retain(batch, glance):
    """Keep the lap carrier's original start where the specified single
    glance at four stop lamps still permits one backup. Requires different
    bags. This is the analytically derived refinement for this fixture.
    """
    day.integer("first window", glance, 1308, 1752)
    row = divert(batch)
    if batch.row.stock() == 1 and row.stop[0] <= glance:
        def move(new, old):
            return (*new[:2], old[2], new[3])
        return day.Landing(move(row.launch, batch.row.launch), move(row.stop, batch.row.stop))
    return row



def retime(batch, *, peak=True):
    """Preserve every timely kit. Permit a later public sample of ticket 4.
    Within the double shortage choose minimum peak or fewest travelers delayed.
    """
    day.flag("minimize peak", peak)
    stock = batch.row.stock()
    if stock != 1:
        return batch.row

    def score(row):
        shift = max(v-u for u, v in zip(batch.row.launch, row.launch))
        return (shift if peak else 0, displacement(batch.row, row), row.launch)

    return min((r for r in continuations(batch)
                if r.stock() & stock == stock and (7 ^ r.stock()) in (0, 1, 2, 4)),
               key=score)


def policies(batch):
    return (batch.row, divert(batch), retain(batch, 1644),
            retime(batch), retime(batch, peak=False))

def scan(rows):
    """All single-glance windows in linear event count after sorting.

    A stop lamp is lit at its stop tick. A glimpse suffices exactly if every
    displayed lamp mask requires at most one distinct backup across histories.
    """
    from itertools import groupby
    events = []
    counts = [[0, 0, 0] for _ in range(16)]

    def update(mask, need, sign):
        for i in range(3):
            counts[mask][i] += (need >> i & 1) * sign

    for raw in rows:
        need = 7 ^ raw.stock()
        if need & (need - 1):
            return ()
        if not need:
            continue
        update(0, need, 1)
        mask = 0
        for time, bit in sorted((t, 1 << j) for j, t in enumerate(raw.stop)):
            events.append((time, mask, mask | bit, need))
            mask |= bit

    def fits():
        return all(sum(n > 0 for n in cell) <= 1 for cell in counts)

    start, windows = (0 if fits() else None), []
    for t, changes in groupby(sorted(events), key=lambda e: e[0]):
        for _, old, new, need in changes:
            update(old, need, -1)
            update(new, need, 1)
        if fits():
            if start is None:
                start = t
        elif start is not None:
            windows.append((start, t))
            start = None
    if start is not None:
        windows.append((start, 2401))
    return tuple(windows)


def runs():
    """Compress the computed policies into contiguous affine pieces.
    Every policy below sees exactly the same launches until the actual hold.
    """
    from itertools import groupby
    blocks = []
    for used, same in groupby(batches(), key=lambda b: b.taken):
        cells = []
        for b in same:
            base = tuple(t for policy in policies(b) for t in policy.launch)
            if cells:
                lo, hi, origin, slope = cells[-1]
                if b.end != hi + 1:
                    raise ValueError("gap in gate times")
                if lo == hi:
                    cells[-1][3] = [x-y for x, y in zip(base, origin)]
                elif any(y+(b.end-lo)*d != x for x, y, d in zip(base, origin, slope)):
                    cells.append([b.end, b.end, base, [0] * len(base)])
                    continue
                cells[-1][1] = b.end
            else:
                cells.append([b.end, b.end, base, [0] * len(base)])
        blocks.append(cells)
    return blocks


def display():
    """Studio data contain alternate histories. No pending player decision is here."""
    from json import dumps
    from . import questions, silence
    cost = []
    for lag in range(546):
        fixed, reads = questions.metrics(questions.tree(lag))
        if cost and (len(fixed), reads) == cost[-1][1:]:
            cost.pop()
        cost.append((lag, len(fixed), reads))
    _, prefix, _, ages = _opening()
    data = dict(held=day.HELD, ages=ages, doors=day.DEADLINES, flags=(day.SIGN, day.SIGN, day.SIGN, 792, 792),
                unopposed=[t for _, t in prefix], clear=gate.CLEAR, pieces=runs(),
                count=sum(b.weight for b in batches()), clocks=len(histories()), questions=cost,
                counter=silence.exhibits())
    return ("// Offline Studio. Regenerate with afternoon/interrupt.py --write.\n"
            "window.sapphireGate=" + dumps(data, separators=(",", ":")) + ";\n")
