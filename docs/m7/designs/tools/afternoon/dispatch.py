"""One launch event can issue at most one pulse. Check every legal interruption."""
from collections import Counter
from itertools import combinations, product
import json
from pathlib import Path
import sys

if __package__:
    from . import day, holds
else:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from afternoon import day, holds

BASE = (516, 792, 1380)
NOON = 2400


def send(e, i, tick):
    """0 silent, 1 flip, 2 set. No knowledge of other launches."""
    day.integer("loss budget", e, 0, 2)
    day.integer("ticket", i, 1, 4)
    day.integer("launch", tick, 0, 1800)
    if e == 0:
        if i == 1 and 433 <= tick <= 516:
            return 1
        if i == 4 and tick == 264:
            return 2
    if e == 1:
        if (i, tick) == (1, 768) or (i == 2 and (tick == 180 or 625 <= tick <= 708)):
            return 1
        if i == 4 and (tick == 264 or 709 <= tick <= 792):
            return 2
    if e == 2 and (i == 1 and 1213 <= tick <= 1296
                   or i == 3 and 1297 <= tick <= 1380
                   or i == 4 and (tick == 264 or 709 <= tick <= 792)):
        return 2
    return 0


def signal(e, row):
    return tuple(send(e, i+1, x) for i, x in enumerate(row.launch))


def omit(e, heard):
    if 2 in heard:
        return 4
    return 1 << ((heard.count(1) + (e == 0)) % 2)


def deliveries(pulses, e):
    active = tuple(i for i, s in enumerate(pulses) if s)
    for size in range(min(len(active), e)+1):
        for erase in combinations(active, size):
            yield tuple(pulses[i] for i in active if i not in erase)


def audit():
    """Count actual inputs, including the one clear morning, and all deletions."""
    report = []
    for e, end in enumerate(BASE):
        sends, results, checks = Counter(), Counter(), 0
        leaves = set()
        for group in holds.batches():
            row = group.row
            pulses = signal(e, row)
            if any(t > end and p for p, t in zip(pulses, row.launch)):
                raise ValueError("missed source deadline")
            # Distinct positive labels let the same sender plan handle
            # retries or overlapping batches with a simple maximum.
            relay = tuple(3 if e == 1 and i == 0 and s else s for i, s in enumerate(pulses))
            for heard in deliveries(relay, e):
                rank = max(heard, default=0)
                bit = ((2, 1, 4, 0), (1, 2, 4, 1), (1, 0, 4, 0))[e][rank]
                if not bit & row.stock():
                    raise ValueError(("overlap", e, row.launch, heard, bit))
                leaves.add((7 ^ bit, row.stock()))
            sends[sum(bool(p) for p in pulses)] += group.weight
            for heard in deliveries(pulses, e):
                bit = omit(e, heard)
                if not bit & row.stock():
                    raise ValueError((e, row.launch, heard, bit))
                checks += group.weight
                results[day.TOOLS[bit.bit_length()-1]] += group.weight
                leaves.add((7 ^ bit, row.stock()))
        # Check the rest of the actual outing once per distinct continuation.
        # The host supplies the authorized market result independently.
        returns = 0
        for (packed, stock), receipt, activity in product(sorted(leaves), day.market(), day.NAMES[:3]):
            end_state = day.play(receipt, packed, stock, activity)
            if (end_state.rested > day.CLOSE or end_state.left != receipt.coins
                    or end_state.pigment != receipt.ochre):
                raise ValueError((packed, stock, receipt, end_state))
            returns += 1
        report.append(dict(losses=e, lag=NOON-end, inputs=sum(sends.values()),
                           sends=dict(sorted(sends.items())), total_sent=sum(k*v for k,v in sends.items()),
                           deletions_including_none=checks, omit=dict(results),
                           distinct_walk_checks=returns))
    return report


def transmission_bounds():
    """Lower bounds for each default omission at each earliest decision.

    Count the cost of sending once on a specific (ticket, launch) over
    all original inputs. The sender cannot distinguish other histories.
    """
    cost = Counter()
    for b in holds.batches():
        for event in enumerate(b.row.launch, 1):
            cost[event] += b.weight

    def price(events):
        return sum(cost[x] for x in events)

    def bound(e, bit):
        # Any history that forbids the default must send e+1 times or
        # the entire observed prefix can disappear. Uniform maximum lag
        # keeps launches past BASE[e] out of the common decision.
        rows = {frozenset((i, x) for i, x in enumerate(r.launch, 1) if x <= BASE[e])
                for r in holds.histories() if not r.stock() & bit}
        if min(map(len, rows)) <= e:
            return None
        forced = set().union(*(r for r in rows if len(r) == e+1))
        if (e, bit) == (0, 2):
            # The late lap row has only tickets 2 and 4 by 516.
            pair = {(2, 180), (4, 264)}
            if pair not in rows or forced & pair:
                raise ValueError("wrong lap pair")
            return price(forced) + min(cost[x] for x in pair)
        if (e, bit) == (1, 1):
            # P, C, D all agree if the extra launch in C and D is silent
            # and the only C and P pulse from ticket 4 is erased.
            p, c, d = (holds.play(*key) for key in ((265, 528), (769, 528), (181, 84)))
            views = [{x for x in enumerate(r.launch, 1) if x[1] <= BASE[e]} for r in (p, c, d)]
            extra = (1, 768)
            if (p.stock() & c.stock() & d.stock() or extra in forced
                    or views != [{(2, 180), (4, 264)}, {(2, 180), (4, 264), extra},
                                 {(2, 180), extra}]):
                raise ValueError("wrong triple")
            return price(forced | {extra})
        if (e, bit) == (2, 1):
            # Every P row has the same pair B. Either pay for both,
            # or pay for one, every shared A pair and one more per N.
            common = {(2, 180), (4, 264)}
            shared, other = set(), 0
            for y in range(625, 709):
                a = {(1, y+588), (3, y+672)}
                b = {(2, y), (4, y+84)}
                if (a | common) not in rows or (a | b) not in rows:
                    raise ValueError("wrong linked rows")
                shared.update(a)
                other += min(cost[x] for x in b)
            return min(price(common), min(cost[x] for x in common)+price(shared)+other)
        return price(forced)

    return tuple(tuple(bound(e, bit) for bit in (1, 2, 4)) for e in range(3))

def smaller(e, labels, capacity, repeated=False):
    """Necessary small subproblem for zero or one loss at the earliest deadline.

    Allow arbitrary symbols per (ticket, launch). Give the clerk the entire
    multiset at the cut. For the impossibility controls no timing is needed.
    """
    day.integer("loss budget", e, 0, 1)
    day.integer("symbols", labels, 1, 3)
    day.integer("pulse limit", capacity, 0, 3)
    keys = ((97, 528), (0, 516), (265, 528), (769, 528), (181, 84))
    rows = tuple(holds.play(*k) for k in keys)
    events = [tuple((i, t) for i, t in enumerate(h.launch) if t <= BASE[e]) for h in rows]
    variables = sorted(set().union(*events))
    for values in product(range(labels+1), repeat=len(variables)):
        policy = dict(zip(variables, values))
        allowed = {}
        for row, launches in zip(rows, events):
            pulses = tuple(policy[x] for x in launches)
            if sum(s != 0 for s in pulses) > capacity:
                break
            for heard in deliveries(pulses, e):
                outcome = tuple(sorted(set(heard) if repeated else heard))
                allowed[outcome] = allowed.get(outcome, 7) & row.stock()
                if not allowed[outcome]:
                    break
            else:
                continue
            break
        else:
            return True
    return False


if __name__ == "__main__":
    print(json.dumps(dict(receipts=audit(), lower_bounds=transmission_bounds()), indent=2))
