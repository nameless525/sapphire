"""Join one market appointment and a replayed supply crossing to a visitor's day.

The observation boundaries matter. No request index, hidden order, or private
memory enters a visitor decision. All times on the walking circuit are in
minutes after noon. The physical gate runs at 60 Hz from 11:59:20.
"""
from dataclasses import dataclass
from functools import lru_cache
from heapq import heappop, heappush
import json
from pathlib import Path

if "." in __package__:
    from ..gangway import oracle
    from ..valley import regulars
    from ..valley.fixtures import flag, integer
else:
    from gangway import oracle
    from valley import regulars
    from valley.fixtures import flag, integer

NAMES = ("sail", "lens", "stars", "tile", "boat")
TOOLS = ("shuttle", "lap", "awl")
DEADLINES = (1752, 1884, 1296)  # rest at setup desk, inclusive
TICKETS = (1, 3, 4)
HELD = 528
SIGN = 264
LAST = 853
REST = 10
CLOSE = 75
START = 2
FOLD = 13
DATA = Path(__file__).with_name("day.js")


@dataclass(frozen=True)
class Landing:
    """Four times in ticket order. The second ticket has no consignment."""
    launch: tuple
    stop: tuple

    def stock(self, grace=0):
        cuts = (DEADLINES[0] + integer("setup grace", grace, 0, 648), *DEADLINES[1:])
        return sum(1 << i for i, key in enumerate(TICKETS) if self.stop[key - 1] <= cuts[i])

    def light(self):
        return self.launch[3] <= SIGN

    def lamps(self, tick):
        return sum(1 << i for i, time in enumerate(self.stop) if time <= tick)


@lru_cache(maxsize=1)
def supply():
    """Every integral request through the last unopposed start, then none."""
    q = oracle.FOUR
    live = oracle.ticks(q, 1, HELD)
    lengths = {ticket: 12 + len(line) - i for line in q for i, (ticket, *_) in enumerate(line)}
    if set(lengths) != {1, 2, 3, 4} or not live[1, 0, 0][0] & 1:
        raise ValueError("crossing profile")
    ages = {}
    for ticket, dist in lengths.items():
        age = (dist + 1) * oracle.H // 2
        if not oracle.launched(age - 1, dist) < dist == oracle.launched(age, dist):
            raise ValueError("landing stop")
        ages[ticket] = age
    results = []
    for request in range(LAST + 1):
        steps, holds = oracle.policy(q, 1, HELD, live, () if request == LAST else (request,))
        launches = dict(steps)
        if len(holds) != int(request < LAST) or launches.keys() != lengths.keys():
            raise ValueError("incomplete supply trace")
        start = tuple(launches[i] for i in range(1, 5))
        stop = tuple(t + ages[i] for i, t in enumerate(start, 1))
        if max(stop) > 40 * 60:
            raise ValueError("appointment order")
        results.append(Landing(start, stop))
    if max(results[-1].launch) + 1 != LAST:
        raise ValueError("missing interruption")
    return tuple(results)


@dataclass(frozen=True)
class Receipt:
    coins: int
    ochre: bool
    stock: int

    def options(self):
        return 8 * self.ochre + 16 * (self.coins >= 2)


@lru_cache(maxsize=1)
def market():
    """Four actual Player views. Index is our order plus twice the other order."""
    r = regulars
    t = r.at(7, r.BENCH)
    prior = r.advance(r.start(r.Trial()), t, confirmed=t)
    result = []
    for i in range(4):
        case = r.revise(prior, buy=bool(i & 2), player_order=bool(i & 1))
        if case.view("Player") != prior.view("Player"):
            raise ValueError("order leaked before noon")
        noon = r.at(7, r.MARKET)
        after = r.advance(case, noon, confirmed=noon)
        if after != r.advance(r.start(case.case), noon, confirmed=noon, reference=True):
            raise ValueError("discontinuous market history")
        view = after.view("Player")
        result.append(Receipt(view["coins"], view["ochre"], view["stock"]))
    return tuple(result)


# Bidirectional links. No walking edge runs over the supply deck.
# The longer public ramp parallels the stairs at the arch.
PATHS = (("market", "square", 5), ("square", "west", 2), ("west", "garden", 3),
         ("west", "east", 5), ("east", "loft", 2), ("east", "glass", 4),
         ("east", "dock", 1), ("square", "tower", 3), ("tower", "garden", 6),
         ("square", "kiln", 2), ("kiln", "garden", 2))
STAIR = ("west", "east", 2)


@dataclass(frozen=True)
class Stop:
    key: str
    site: str
    minutes: int
    opens: int = 20
    closes: int = 65


# These are reviewed activities, independent of venue and price.
VENUES = (Stop("sail", "loft", 20), Stop("lens", "glass", 24), Stop("stars", "tower", 23),
          Stop("tile", "kiln", 27), Stop("boat", "dock", 28))


def distance(paths, source, target):
    pending, seen = [(0, source)], set()
    while pending:
        t, pos = heappop(pending)
        if pos == target:
            return t
        if pos in seen:
            continue
        seen.add(pos)
        for a, b, cost in paths:
            if a == pos or b == pos:
                heappush(pending, (t + cost, a if b == pos else b))
    return None


@dataclass(frozen=True)
class Route:
    key: str
    site: str
    walk: int
    wait: int
    duration: int
    back: int
    finish: int


def plan(paths, stops, close):
    """Earliest finish per family. Waiting is free and travel static."""
    integer("garden closes", close, 0, 1440)
    if type(paths) is not tuple or type(stops) is not tuple:
        raise ValueError("route inputs")
    for a, b, cost in paths:
        if not all(type(s) is str and s for s in (a, b)) or a == b:
            raise ValueError("connection")
        integer("duration", cost, 1, 1440)
    initial = distance(paths, "market", "square")
    if initial is None or START + initial > 7:
        return ()
    # The first voluntary activity runs from 12:07 to 12:20.
    begin = 7 + FOLD
    results = {}
    for stop in stops:
        if type(stop) is not Stop or stop.key not in NAMES or type(stop.site) is not str or not stop.site:
            raise ValueError("unreviewed venue")
        integer("duration", stop.minutes, 1, 1440)
        integer("closing time", stop.closes, 1, 1440)
        integer("opening time", stop.opens, 0, stop.closes - 1)
        walk = distance(paths, "square", stop.site)
        back = distance(paths, stop.site, "garden")
        if walk is None or back is None:
            continue
        wait = max(0, stop.opens - begin - walk)
        end = begin + walk + wait + stop.minutes
        finish = end + back + REST
        if end > stop.closes or finish > close:
            continue
        r = Route(stop.key, stop.site, walk, wait, stop.minutes, back, finish)
        rank = (finish, stop.site, walk, wait, stop.minutes, back)
        if stop.key not in results or rank < results[stop.key][0]:
            results[stop.key] = (rank, r)
    return tuple(results[key][1] for key in NAMES if key in results)


def routes(step_free=False, close=CLOSE):
    return plan(PATHS if flag("step free", step_free) else PATHS + (STAIR,), VENUES, close)


def choices(itinerary):
    return sum(1 << NAMES.index(key) for key in {r.key for r in itinerary})


@dataclass(frozen=True)
class End:
    activity: str
    left: int
    pigment: bool
    rested: int


def play(receipt, packed, stock, activity, *, slots=2, step_free=False, close=CLOSE):
    """One continuous route and one spend. No private decision or scenario ID."""
    integer("capacity", slots, 0, 3)
    integer("stock", stock, 0, 7)
    if bin(integer("pack", packed, 0, 7)).count("1") > slots:
        raise ValueError("overfull")
    if type(receipt) is not Receipt or receipt not in market():
        raise ValueError("receipt")
    integer("coins", receipt.coins, 0, 2)
    flag("pigment", receipt.ochre)
    integer("remaining", receipt.stock, 0, 1)
    if activity not in NAMES or not (1 << NAMES.index(activity)) & (receipt.options() | packed | stock):
        raise ValueError("missing supplies")
    route = next((r for r in routes(step_free, close) if r.key == activity), None)
    if route is None:
        raise ValueError("no walk and rest")
    return End(activity, receipt.coins - 2 * (activity == "boat"),
               receipt.ochre and activity != "tile", route.finish)


def data():
    path = routes()
    if tuple(r.key for r in path) != NAMES or any(r.wait for r in path):
        raise ValueError("walk changed")

    def parcel(times):
        return [times[i - 1] for i in TICKETS]

    return dict(version=1, cut=list(DEADLINES),
                market=[dict(coins=r.coins, ochre=r.ochre, stock=r.stock, options=r.options())
                        for r in market()],
                supply=[dict(depart=parcel(row.launch), rest=parcel(row.stop), stock=row.stock(),
                             extra=row.stock(84), flag=row.light()) for row in supply()],
                routes=[{"walk": r.walk, "do": r.duration, "back": r.back, "finish": r.finish}
                        for r in path])


def script():
    body = json.dumps(data(), sort_keys=True, separators=(",", ":"), allow_nan=False)
    return ("// Studio replay from visit.py --write. Contains alternative histories.\n"
            "window.sapphireAfternoon=" + body + ";\n").encode("ascii")
