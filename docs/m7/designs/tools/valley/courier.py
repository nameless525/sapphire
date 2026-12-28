"""One MH ferry pool, its crew shift, and a separately receipted dispatch."""
from dataclasses import dataclass
from functools import lru_cache
from typing import Optional

from .fixtures import Scenario, allocation, arcs, flag, integer, routes

world = routes.world
FIRST = (1 << 32) - 23
ALL = (1 << 128) - 1


@dataclass(frozen=True)
class Ferry:
    """The bit at position citizen−1 is that person's actual admission."""
    seats: int
    mask: int
    cancelled: bool
    checkpoint: tuple

    def __post_init__(self):
        flag("cancelled", self.cancelled)
        integer("seat capacity", self.seats, 0, 23)
        integer("passenger mask", self.mask, 0, ALL)
        # Tickets increase with citizen IDs at this venue. A nonempty FIFO
        # winner set is exactly its eligible prefix through the highest bit.
        eligible = ALL ^ (int(self.cancelled) << 22)
        prefix = (1 << self.mask.bit_length()) - 1
        if self.mask != eligible & prefix or bin(self.mask).count("1") != self.seats:
            raise ValueError("out-of-order appointment grant")

    def boarded(self, citizen: int) -> bool:
        integer("ferry booking", citizen, 1, 128)
        return bool(self.mask & (1 << (citizen - 1)))

    @property
    def wages(self) -> int:
        # One minor unit per hour from a distinct two-unit D33 crew purse.
        return 1 + int(self.seats > 0)

    def summary(self):
        return dict(residents=100_000, pool=128, seats=self.seats, boarded=bin(self.mask).count("1"),
                    cancelled=self.cancelled, courier=self.boarded(24), ticket=FIRST + 23,
                    wages=self.wages, crew_purse=2 - self.wages, operators=self.checkpoint[1][0][1])


def _opening(cancelled):
    service = routes.bookings()
    projection = service.projection
    if sum(run.size for run in projection.runs) != 100_000:
        raise ValueError("incomplete appointment roster")
    if not cancelled:
        riders = tuple(r._replace(pending=True) if r.cit == 23 else r
                       for r in projection.riders.values())
        service = world._Occurrence(world._Appointments(projection.runs, riders, projection.cursor))
    return service


def _scalar(service, seats):
    """Rank every due ticket. Independently encode the resulting run boundaries.

    For this fixture the capacity cut is either zero or a rider, so runs only
    split at pending exception tickets. Other pools remain on their own dates.
    """
    p = service.projection
    run, = (r for r in p.runs if r.venue == 1)
    waiting = []
    for i in range(run.size):
        citizen = run.first + i
        rider = p.riders.get(citizen)
        if rider is None or rider.pending:
            waiting.append((run.ticket + i, citizen))
    chosen = sorted(waiting)[:seats]
    mask = sum(1 << (citizen - 1) for _, citizen in chosen)
    if chosen and chosen[-1][1] not in p.riders:
        raise ValueError("non-rider split outside fixture")
    starts = [run.first] + sorted(r.cit for r in p.riders.values() if r.pending)
    runs = [r for r in p.runs if r.venue != 1]
    for first, end in zip(starts, starts[1:] + [run.first + run.size]):
        exceptions = sum(1 << (cit - first) for cit in p.riders if first <= cit < end)
        runs.append(world._Run(first, end - first, run.ticket + first - run.first, 1, exceptions))
    cost = 1 + len(starts) + len(p.riders)
    projection = world._Appointments(runs, p.riders.values(), p.cursor)
    return mask, world._Occurrence(projection, ((1, cost),)).checkpoint(), run.size


def _compact(service, seats):
    """Project all 128 outcomes from charged fragments without expanding the run."""
    decisions, remaining = service.publish(seats)
    mask = seen = 0
    for row, ok in decisions:
        if type(row) is world._Rider:
            first, bits = row.cit, 1
        else:
            first, bits = row.first, ((1 << row.size) - 1) ^ row.holes
        segment = bits << (first - 1)
        if row.venue != 1 or row.ticket != FIRST + first - 1 or seen & segment:
            raise ValueError("invalid ticket or duplicate decision")
        seen |= segment
        if ok:
            mask |= segment
    if remaining or seen != ALL:
        raise ValueError("incomplete ferry decisions")
    return mask, service.checkpoint(), len(decisions)


def _depart(cancelled, seats, reference):
    service = _opening(cancelled)
    old = service.projection
    mask, wire, rows = (_scalar if reference else _compact)(service, seats)
    paid = world._Occurrence.restore(wire).projection
    if (paid.cursor != old.cursor or [r for r in old.by_id if r.venue != 1] !=
            [r for r in paid.by_id if r.venue != 1]):
        raise ValueError("other appointments changed")
    return Ferry(seats, mask, cancelled, wire), rows


# Only four possible frozen producer cuts. Never cache an _Occurrence, a
# mutable projection, a traveller's knowledge, or a letter acknowledgement.
departures = lru_cache(maxsize=4)(_depart)


def depart(cancelled: bool, lit: bool, *, reference: bool):
    flag("cancelled", cancelled)
    flag("lit", lit)
    flag("reference", reference)
    return (_depart if reference else departures)(cancelled, 23 if lit else 0, reference)


@dataclass(frozen=True)
class Letter:
    run: int
    split: tuple
    branch: int = 1
    lot: tuple = arcs.WINTER_LOT
    day: int = 3
    venue: int = 1
    citizen: int = 24
    ticket: int = FIRST + 23
    recipient: int = 71
    expires: int = 5

    def __post_init__(self):
        integer("run", self.run, 1, 2**64 - 1)
        integer("branch", self.branch, 1, 2**32 - 1)
        allocation(self.split)
        if type(self.lot) is not tuple or self.lot != arcs.WINTER_LOT or type(self.lot[2]) is not int:
            raise ValueError("foreign winter lot")
        for name, key in (("day", 3), ("venue", 1), ("citizen", 24), ("ticket", FIRST + 23),
                          ("recipient", 71), ("expires", 5)):
            integer(name, getattr(self, name), key, key)


@dataclass(frozen=True)
class Arrival:
    """Confirmation by the destination landing, independent of the freight clerk."""
    letter: Letter
    day: int

    def __post_init__(self):
        if type(self.letter) is not Letter:
            raise ValueError("passage")
        integer("arrival day", self.day, 4, 4)


@dataclass(frozen=True)
class Acknowledgement:
    letter: Letter
    day: int

    def __post_init__(self):
        if type(self.letter) is not Letter:
            raise ValueError("letter")
        integer("acknowledgement day", self.day, 4, 5)


def dispatch(s: Scenario, ferry: Ferry) -> Optional[Letter]:
    if ferry.boarded(24):
        return Letter(s.run, s.split, s.branch)
    return None


def acknowledge(arrival: Optional[Arrival], incoming: Acknowledgement,
                prior: Optional[Acknowledgement] = None) -> Optional[Acknowledgement]:
    """An acknowledgement is one dated receipt, including on an exact retry."""
    if (type(arrival) is not Arrival or type(incoming) is not Acknowledgement
            or incoming.letter != arrival.letter or incoming.day < arrival.day):
        raise ValueError("unmatched letter")
    sent = arrival.letter
    if prior is not None:
        if type(prior) is not Acknowledgement or prior != incoming or prior.day >= sent.expires:
            raise ValueError("conflicting acknowledgement")
        return prior
    return incoming if incoming.day < sent.expires else None
