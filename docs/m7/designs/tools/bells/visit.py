#!/usr/bin/env python3
"""The last chair under the willows. Can you promise Dad a bell at 12:20?"""
import argparse
from dataclasses import dataclass
from functools import lru_cache
from itertools import product
from pathlib import Path
import sys
from typing import NamedTuple

if __package__ and "." in __package__:
    from ..afternoon import day
else:
    if not __package__:
        sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from afternoon import day


class Audit(NamedTuple):
    peak: tuple     # signed shortage, first, last, people, places
    extra: tuple    # minimum additions by bell
    proof: tuple    # disjoint intervals with their original shortages
    safe: str       # where ONE more fixed ticket fits after these edits


def _check(seats, menus):
    """Bound this deliberately small quadratic reader independently of Rust."""
    if type(seats) is not tuple or not 1 <= len(seats) <= 64:
        raise ValueError("bells")
    for x in seats:
        day.integer("seats", x, 0, 2**32 - 1)
    if type(menus) is not tuple or len(menus) > 256:
        raise ValueError("residents")
    remaining = 1024
    for menu in menus:
        if type(menu) is not tuple or len(menu) > remaining:
            raise ValueError("menu")
        remaining -= len(menu)
        for slot in menu:
            if type(slot) is not tuple or len(slot) != 2:
                raise ValueError("interval")
            day.integer("start", slot[0], 0, len(seats) - 1)
            day.integer("end", slot[1], slot[0], len(seats) - 1)


def solve(seats, menus):
    """Count residents literally. Find the heaviest set of disjoint shortfalls."""
    _check(seats, menus)
    rows, weight, proof = [], [0], [()]
    for b in range(len(seats)):
        best, chain = weight[b], proof[b]
        for a in range(b + 1):
            n = sum(any(a <= i and j <= b for i, j in menu) for menu in menus)
            c = sum(seats[a:b+1])
            rows.append((n - c, a, b, n, c))
            if weight[a] + n - c > best:
                best = weight[a] + n - c
                chain = proof[a] + ((a, b, n - c),)
        weight.append(best)
        proof.append(chain)
    extra = tuple(y - x for x, y in zip(weight, weight[1:]))
    safe = ["1"] * len(seats)
    for deficit, a, b, _, _ in rows:
        if weight[b+1] - weight[a] == deficit:
            safe[a:b+1] = ["0"] * (b - a + 1)
    return Audit(max(rows, key=lambda row: row[0]), extra, proof[-1], "".join(safe))


def serve(seats, elections):
    """Each person may pass. Only check-ins at this bell enter the queue."""
    if type(elections) is not tuple or len(elections) > 256:
        raise ValueError("elections")
    _check(seats, tuple(() if e is None else (e,) for e in elections))
    ready, result = [], [None] * len(elections)
    for b, count in enumerate(seats):
        ready.extend((e[1], i) for i, e in enumerate(elections) if e is not None and e[0] == b)
        ready.sort()
        for _, i in ready[:count]:
            result[i] = b
        del ready[:count]
        if ready and ready[0][0] <= b:
            raise ValueError("missed bell")
    return tuple(result)


BELLS = "EML"
PEOPLE = ("You", "Rue", "Otis")
TRIPS = (("stars", "tile"), ("sail", "boat"), ("sail", "boat"))


class Outing(NamedTuple):
    name: str
    arrive: int
    window: tuple
    coins: int
    ochre: bool


@lru_cache(maxsize=128)
def _routes(stock, ramps, early, wash):
    """Use only stock posted at the square. Everyone packs before seeing it."""
    buyer = day.market()[1]
    local = day.Receipt(2, False, 0)
    if buyer != day.Receipt(0, True, 0) or local not in day.market():
        raise ValueError("market changed")
    offers = []
    for names, receipt, pack, ramp in zip(TRIPS, (buyer, local, local), (4, 1, 1), (False, *ramps)):
        trips = []
        for name in names:
            end = day.play(receipt, pack, stock, name, step_free=ramp)
            arrive = end.rested - day.REST
            # Only opening a standby tool needs the ten-minute wash during rest.
            opened = pack & (1 << day.NAMES.index(name)) & ~stock
            due = wash if opened else day.CLOSE
            starts = [b for b, t in enumerate((early, 60, 65)) if arrive <= t <= due - day.REST]
            if not starts:
                raise ValueError("unreachable outing")
            trips.append(Outing(name, arrive, (starts[0], starts[-1]), end.left, end.pigment))
        offers.append(tuple(trips))
    return tuple(offers)


@lru_cache(maxsize=256)
def _tickets(seats, neighbors, own):
    others = solve(seats, neighbors)
    if any(others.extra):
        return ""  # Proposed edits require a separate decision.
    return "".join(BELLS[b] for b, valid in enumerate(others.safe)
                   if valid == "1" and all(i <= b <= j for i, j in own))


@dataclass(frozen=True)
class Garden:
    request: int = 265
    grace: int = 0
    early: int = 55
    wash: int = 70
    ramps: tuple = (False, False)
    seats: tuple = (1, 1, 1)

    def __post_init__(self):
        day.integer("hold request", self.request, 0, day.LAST)
        day.integer("extra setup ticks", self.grace, 0, 648)
        day.integer("first bell", self.early, 55, 59)
        day.integer("wash closes", self.wash, 70, day.CLOSE)
        if type(self.ramps) is not tuple or len(self.ramps) != 2 or any(type(x) is not bool for x in self.ramps):
            raise ValueError("ramp access")
        _check(self.seats, ())
        if len(self.seats) != 3:
            raise ValueError("three garden bells")

    @property
    def offers(self):
        stock = day.supply()[self.request].stock(self.grace)
        return _routes(stock, self.ramps, self.early, self.wash)

    @property
    def windows(self):
        return tuple(tuple(t.window for t in row) for row in self.offers)

    def tickets(self, you=None):
        """Which tickets preserve both neighbors' menus? None keeps yours too."""
        if you is not None and (type(you) is not str or you not in TRIPS[0]):
            raise ValueError("your outing")
        own = tuple(t.window for t in self.offers[0] if you is None or you == t.name)
        return _tickets(self.seats, self.windows[1:], own)

    def play(self, picks, *, book=None, withdraw=()):
        """Reject unsafe promises even when this particular future works."""
        if type(picks) is not tuple or len(picks) != 3:
            raise ValueError("three choices")
        if book is not None:
            if type(book) is not str or len(book) != 1 or book not in self.tickets() or picks[0] == "pass":
                raise ValueError("no safe advance ticket")
        if (type(withdraw) is not tuple or any(type(p) is not str or p not in PEOPLE for p in withdraw)
                or len(set(withdraw)) != len(withdraw)):
            raise ValueError("withdrawal")
        chosen, elections = [], []
        for person, key, row in zip(PEOPLE, picks, self.offers):
            if type(key) is not str:
                raise ValueError("outing")
            trip = next((t for t in row if t.name == key), None)
            if trip is None and (key != "pass" or person in withdraw):
                raise ValueError("outing")
            chosen.append(trip)
            elections.append(None if trip is None or person in withdraw else trip.window)
        if book is not None and "You" not in withdraw:
            elections[0] = (BELLS.index(book),) * 2
        return tuple(zip(chosen, serve(self.seats, tuple(elections))))


def lamp(grace):
    """Move E to 12:59. Before the outings, ask if carrier 1 launched by t."""
    by_stock, seen = {}, set()
    for request, row in enumerate(day.supply()):
        stock = row.stock(grace)
        if stock not in by_stock:
            by_stock[stock] = Garden(request, grace, 59).tickets()
        seen.add((row.launch[0], by_stock[stock]))
    result = {}
    for yes, no in product(BELLS, repeat=2):
        lo = max([0] + [t for t, tickets in seen if no not in tickets])
        hi = min([2401] + [t for t, tickets in seen if yes not in tickets])
        if lo < hi:
            result[yes, no] = (lo, hi)
    return result


def clock(minute):
    return f"{12 + minute // 60}:{minute % 60:02}"


def main():
    cmd = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    cmd.add_argument("--request", type=int, default=265, help="hold tick 0–852, or 853 for no hold")
    cmd.add_argument("--grace", type=int, default=0, help="extra sail setup ticks")
    cmd.add_argument("--early", type=int, default=55, help="first bell, minutes after noon (55–59)")
    cmd.add_argument("--wash", type=int, default=70, help="wash closes, minutes after noon (70–75)")
    cmd.add_argument("--step-free", action="store_true", help="both neighbors take the ramp")
    cmd.add_argument("--add", action="append", choices=tuple(BELLS), default=[], help="add one chair here")
    cmd.add_argument("--book", choices=tuple(BELLS), help="promise this time to Dad before the fork")
    cmd.add_argument("--withdraw", action="append", choices=PEOPLE, default=[], help="leave before E")
    for who, names in zip(PEOPLE, TRIPS):
        cmd.add_argument("--" + who.lower(), choices=(*names, "pass"), default=names[0])
    args = cmd.parse_args()
    seats = tuple(1 + args.add.count(b) for b in BELLS)
    repair = ""
    try:
        g = Garden(args.request, args.grace, args.early, args.wash, (args.step_free,) * 2, seats)
        extra = solve(g.seats, g.windows).extra
        if any(extra):
            edits = " ".join(f"--add {b}" for b, n in zip(BELLS, extra) for _ in range(n))
            repair = f"To cover every choice at service, try {edits}."
        picks = (args.you, args.rue, args.otis)
        run = g.play(picks, book=args.book, withdraw=tuple(args.withdraw))
    except ValueError as exc:
        cmd.error(f"{exc}. {repair}".strip())
    print("The last chair under the willows")
    times = (g.early, 60, 65)
    print("   ".join(f"{b} {clock(t)}" for b, t in zip(BELLS, times)))
    for person, row in zip(PEOPLE, g.offers):
        options = [f"{t.name} {BELLS[t.window[0]:t.window[1]+1]}" for t in row]
        print(person.ljust(6), "  |  ".join([*options, "pass"]))
    print(repair or "Every combination works if you wait for the bells.")
    if args.you != "pass":
        safe = " or ".join(g.tickets())
        print("12:20 ", f"You can promise Dad {safe}." if safe else "No bell is safe to promise Dad.")
        print("      ", f"You promise {args.book}." if args.book else "You leave the time open.")
    order = sorted(range(len(run)), key=lambda i: -1 if run[i][1] is None else run[i][1])
    for i in order:
        person, (trip, bell) = PEOPLE[i], run[i]
        if trip is None:
            print(f"{person} passed.")
        elif bell is None:
            print(f"{person} chose {trip.name} and left the line.")
        else:
            start = times[bell]
            guests = "You and Dad" if i == 0 and args.book else person
            print(f"{clock(start)}–{clock(start + day.REST)}  {guests} after {trip.name}")


if __name__ == "__main__":
    main()
