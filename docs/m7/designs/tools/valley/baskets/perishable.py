"""A detached quality-control experiment on the paid 56-harvest calendar."""
from .practice import PAIR, Policy, Runner
from .shelf import Shelves

# 56 dated offers at most, plus the two spares. Above that limit every
# offer fits. The 3- and 4-place plain histories also have paid controls.
LIMIT = 58
SIZES = (3, 4, 5)


def _rack(shelves, k):
    return [shelves.item(k, i) - 2 for i in range(shelves.stock(k))]


def _trial(rows, withdraw, photo):
    # A rejected offer leaves no trace on the hooks. Compare actual requests
    # and returns before using either paid run as a control for the other.
    if len(rows) != len(photo) or len(rows) > LIMIT - 2:
        raise ValueError("mismatched harvest calendar")
    for day, (row, other) in enumerate(zip(rows, photo), 1):
        if (row.turn != day or other.turn != day or row.demand != other.demand
                or (row.freight in ("stored", "overflow")) !=
                   (other.freight in ("stored", "overflow"))):
            raise ValueError("different offers or orders in paid histories")
    shelves = Shelves(LIMIT)
    offered = {-1, 0}
    for origin in (-1, 0):
        shelves.offer(origin + 2)
    shots, orders, expired = [], [], []
    for h in rows:
        day = h.turn
        spoiled = day - 7
        gone = None
        if spoiled in offered:
            gone = shelves.recall(spoiled + 2)
            if gone is not None:
                expired.append([day, spoiled, gone])
        # Special withdrawal targets the item returned on 37, even on a
        # larger rack where it is neither the oldest nor the newest.
        recall = shelves.recall(39) if day == 40 and withdraw else None
        before = [_rack(shelves, k) for k in SIZES]
        picked = [x[0] if h.demand == 2 and x else None for x in before]
        first = None
        if h.demand == 2:
            first = shelves.serve()
            orders.append(first)
        returned = None
        if h.freight in ("overflow", "stored"):
            offered.add(day)
            returned = shelves.offer(day + 2)
        closing = [_rack(shelves, k) for k in SIZES]
        if not withdraw:
            other = photo[day - 1]
            if (before[:2] != [list(h.opening), list(other.opening)]
                    or picked[:2] != [h.used, other.used]
                    or closing[:2] != [list(h.hooks), list(other.hooks)]):
                raise ValueError("fixed rack control no longer matches both paid histories")
        shots.append(dict(before=before, after=closing, used=picked, recall=recall,
                          expired=gone, ordered=h.demand == 2, offer=returned, first=first))
    counts = [sum(floor is not None and floor <= k for floor in orders)
              for k in range(LIMIT + 1)]
    complete = next((k for k, value in enumerate(counts) if value == len(orders)), None)
    return dict(minimum=complete, served=counts, orders=len(orders), expired=expired, frames=shots)


def study():
    rows, photo = (Runner(Policy(rack=k), PAIR).advance(56) for k in (3, 4))
    return dict(sizes=list(SIZES), plain=_trial(rows, False, photo), recall=_trial(rows, True, photo))
