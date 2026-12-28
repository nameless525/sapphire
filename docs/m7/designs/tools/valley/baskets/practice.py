"""An independent orchard study from Valley's closed winter publication.

One synthetic harvest groups two real fixture crossings and dated work. The
treasuries, adult roster, plot staff, press and ferry terms are local inputs.
Nobody in this module can ask the supply verifier what will happen.
"""
from collections import Counter
from copy import deepcopy
from dataclasses import asdict, dataclass, field, fields
import json
from typing import NamedTuple, Optional

from ..event import simulate
from ..fixtures import ecology, flag, integer

HORIZON = 300
Q = ecology.Q
HEADER = b"valley.baskets.v1\0"
# Already adult at enrollment. No generation, age or migration model.
ENROLLMENT = {i: 1 + (i - 2) * 24 for i in range(2, 16)}


@dataclass(frozen=True)
class Policy:
    rack: int = 3
    berth: int = 2
    job: int = 2
    vote: str = "yes"
    skipper: bool = True
    remedy: bool = True
    teach: bool = True
    student: bool = True
    passage: bool = True
    release: bool = False
    access: bool = True
    varied: bool = False
    target: int = 1
    extra: bool = False
    aid: int = 4
    kits: int = 60
    install: bool = True
    allowance: int = 2    # part of the court treasury authorized for the hook
    after_spill: bool = False
    room: bool = True
    licensed: bool = True
    # Dated controls. Zero leaves the permission or appointment intact.
    withdraw: int = 0    # end future freight agreements
    revoke: int = 0      # remove access to the seam
    blocked: int = 0     # one failed return leg
    occupied: int = 0    # one bench appointment already taken

    def __post_init__(self):
        for f in fields(self):
            if f.type is bool:
                flag(f.name, getattr(self, f.name))
        integer("rack", self.rack, 2, 4)
        integer("outside cost", self.berth, 2, 4)
        integer("Foundry wage", self.job, 2, 3)
        integer("material", self.target, 0, 1)
        integer("trial funds", self.aid, 0, 4)
        integer("kits", self.kits, 0, 60)
        integer("hook allowance", self.allowance, 0, 2)
        for key in ("withdraw", "revoke", "blocked", "occupied"):
            integer(key, getattr(self, key), 0, HORIZON)
        if type(self.vote) is not str or self.vote not in ("yes", "no", "silent"):
            raise ValueError("grower vote")


@dataclass(frozen=True)
class Bookings:
    """Voluntary dates for a paired control. No reservation overrides a veto."""
    lessons: tuple
    fares: tuple

    def __post_init__(self):
        for dates in (self.lessons, self.fares):
            if type(dates) is not tuple or len(dates) > HORIZON:
                raise ValueError("bookings")
            last = 0
            for day in dates:
                last = integer("appointment", day, last + 1, HORIZON + 12)
        for term, day in enumerate(self.lessons):
            if (day - 1) // 24 != term or not day % 5:
                raise ValueError("lesson outside a working term")
        if any(t > 24 * len(self.lessons) or t in self.lessons or not t % 5 for t in self.fares):
            raise ValueError("fare without a reinforced trip")


PAIR = Bookings((1, 41, 49), (18, 29, 42, 54))


class Motion(NamedTuple):
    turn: int
    missed: Optional[int]  # previous first shortage supporting an amendment
    retainer: int
    proposed: int          # agreement the crew would accept, zero if none
    votes: tuple


class Duty(NamedTuple):
    vote: int              # original approval, even after replacement
    sale: int
    owed: int


class Assay(NamedTuple):
    turn: int
    maker: int
    teacher: Optional[int]
    sample: Optional[int]  # visible edge from this earlier successful assay
    fold: int
    soak: int
    passed: bool


class Edge(NamedTuple):
    turn: int
    fold: int


@dataclass(frozen=True)
class Harvest:
    turn: int
    habitat: ecology.Habitat
    blanks: int
    fruit: int
    demand: int
    shipped: int
    opening: tuple
    used: Optional[int]
    hooks: tuple
    places: int
    fitted_for: Optional[int]  # opening commission (0) or witnessed overflow
    keeper: Optional[int]
    successor: Optional[int]
    moved: Optional[int]
    bench: str
    teeth: int
    kits: int
    assay: Optional[Assay]
    freight: str
    motion: Optional[Motion]
    pact: Optional[Motion]
    duty: Optional[Duty]
    payments: tuple

    @property
    def missed(self):
        # A failed crop ends the commercial comparison separately.
        return self.fruit > 0 and self.shipped < self.demand

    def custody(self):
        """Closing disposition of each carrier handled on this date.

        The two spares at opening are -1 and 0. A fresh sling has this
        turn's number. A lost return stays with the receiving kitchen.
        """
        if not self.shipped:
            return ()
        where = {"plain": "spent", "sold": "kitchen", "blocked": "kitchen",
                 "overflow": "neighbor", "stored": "rack"}[self.freight]
        old = ((self.used, "spent"),) if self.used is not None else ()
        return old + ((self.turn, where),)

    def view(self, audience):
        """Two direct observations. Neither carries the board's private record."""
        if audience == "kitchen":
            return dict(turn=self.turn, ordered=self.demand, meals=self.shipped)
        if audience == "rack":
            return dict(turn=self.turn, hooks=list(self.hooks), places=self.places,
                        local=self.fruit - self.shipped)
        raise ValueError("unknown audience")


@dataclass
class _Town:
    habitat: ecology.Habitat
    places: int
    kits: int
    coins: Counter
    hooks: tuple = (-1, 0)
    teeth: int = 4
    keeper: Optional[int] = 1
    until: int = 24
    next_adult: int = 2
    relief: Optional[int] = None
    moved: Optional[int] = None
    sample: Optional[Edge] = None
    skills: dict = field(default_factory=dict)
    attempts: tuple = ()
    pact: Optional[Motion] = None
    duty: Optional[Duty] = None
    last_offer: int = 0
    short: Optional[int] = None
    lost: Optional[int] = None
    first_spill: Optional[int] = None


class _Day:
    """Stage one date. Every transfer has one payer, recipient and purpose."""

    def __init__(self, town, policy, bookings, turn):
        self.town, self.policy, self.bookings, self.turn = town, policy, bookings, turn
        self.payments = []

    def pay(self, payer, recipient, amount, work):
        if amount <= 0 or self.town.coins[payer] < amount:
            raise ValueError("unfunded " + work)
        self.town.coins[payer] -= amount
        self.town.coins[str(recipient)] += amount
        self.payments.append((payer, str(recipient), amount, work))

    def meet(self, demand):
        town, p, t = self.town, self.policy, self.turn
        if p.withdraw and t >= p.withdraw:
            town.pact = None  # previous paid duty remains in force
            return None
        short = town.short if p.remedy else None
        amount = 11 + int(short is not None)
        old = town.pact.proposed if town.pact else 0
        if demand < 2 or old == 9 or amount <= town.last_offer:
            return None
        town.last_offer = amount
        self.pay("court", "clerk", 1, "hearing")
        chosen = next((k for k in (9, 8) if k > old and p.skipper
                       and amount - (k - 1) > p.berth), 0)
        votes = ("yes", p.vote, "no") if chosen else ()
        motion = Motion(t, short, amount, chosen, votes)
        if votes.count("yes") >= 2:
            town.pact = motion
        return motion

    def fit(self):
        town, p = self.town, self.policy
        basis = town.first_spill if p.after_spill else 0
        if (p.rack == 4 and p.install and p.allowance >= 2
                and basis is not None and self.turn == basis + 1):
            self.pay("court", "carpenter", 2, "fit spare hook")
            town.places += 1
            return basis
        return None

    def bloom(self, blanks):
        town, t = self.town, self.turn
        if town.coins["court"] < blanks:
            raise ValueError("unfunded cutting claim")
        order = ((t, 0, ecology.FA, 2 * blanks * Q),) if blanks else ()
        prior, _, _ = ecology.sweep(town.habitat, False)
        town.habitat, paid, fruit = ecology.sweep(prior, True, order)
        expected = ((t, 2 * blanks * Q),) if blanks else ()
        if (paid != expected or type(fruit) is not int
                or town.habitat.season != 5 + 2 * t or town.habitat.due != 600 + 200 * t):
            raise ValueError("orchard publication")
        if blanks:
            self.pay("court", "cutter", blanks, "reed blanks")
            if not fruit:
                town.lost = t
            elif fruit != 2 or blanks != 1:
                raise ValueError("unexpected staffed plot yield")
        return fruit

    def assay(self, teacher):
        town, p, t = self.town, self.policy, self.turn
        who = town.next_adult
        if ENROLLMENT.get(who, HORIZON + 1) > t:
            raise ValueError("missing adult")
        sample = None
        if teacher:
            fold, soak = town.skills[teacher]
            self.pay("court", who, 1, "lesson")
        else:
            if p.access and (not p.revoke or t < p.revoke):
                sample = town.sample
            # The candidate sees the example's edge only. No search by result.
            order = ((0, 0), (1, 1), (0, 1), (1, 0)) if p.varied else (
                (0, 0), (0, 1), (1, 0), (1, 1))
            fold, soak = next(pair for pair in order if pair not in town.attempts
                              and (sample is None or pair[0] == sample.fold))
            town.attempts += ((fold, soak),)
            self.pay("lab", who, 2, "independent trial")
        ok = 2 * fold + int(soak == p.target) >= 3
        result = Assay(t, who, teacher, sample.turn if sample else None, fold, soak, ok)
        if ok:
            town.skills[who] = (fold, soak)
            town.next_adult += 1
            town.attempts = ()  # the next candidate has tried nothing
            if teacher:
                town.relief = who
                if p.release:
                    town.sample = Edge(t, fold)
            else:
                town.keeper, town.until = who, t + 24
        return result

    def work(self):
        town, p, t = self.town, self.policy, self.turn
        keeper = town.keeper
        if (not p.room or not p.licensed or p.occupied == t or
                (not keeper and (not p.student or town.coins["lab"] < 2))):
            return "plain", None
        if not town.teeth:
            if not town.kits:
                return "plain", None
            town.kits -= 1
            town.teeth = 4
            self.pay("court", "fitter", 1, "press service")
            return "repair", None
        town.teeth -= 1
        if not keeper:
            return "study", self.assay(None)
        if keeper not in town.skills or keeper == town.moved:
            raise ValueError("missing local skill")
        self.pay("court", keeper, 2, "bench shift")
        due = (t in self.bookings.lessons if self.bookings else
               t == town.until or (t + 1 == town.until and not town.teeth))
        if (due and p.teach and p.student and town.relief is None
                and ENROLLMENT.get(town.next_adult, HORIZON + 1) <= t):
            return "teach", self.assay(keeper)
        return "press", None

    def return_leg(self):
        town, t = self.town, self.turn
        duty, pact = town.duty, town.pact
        sell = t in self.bookings.fares if self.bookings else not duty
        if sell and not duty:
            self.pay("port", "skipper", 4, "other cargo")
            if pact:
                self.pay("court", "skipper", pact.retainer, "return agreement")
                town.duty = Duty(pact.turn, t, pact.proposed - 1)
                self.pay("court", "held", 3 * town.duty.owed, "reserve")
            return "sold"
        if self.policy.blocked == t:
            # The crew did work. The basket remains at the far landing.
            self.pay("court", "skipper", 3, "interrupted return")
            return "blocked"
        self.pay("held" if duty else "court", "skipper", 3, "return")
        if duty:
            town.duty = duty._replace(owed=duty.owed - 1) if duty.owed > 1 else None
        if len(town.hooks) >= town.places:
            if town.first_spill is None:
                town.first_spill = t
            return "overflow"
        town.hooks += (t,)
        return "stored"

    def handover(self):
        town, p = self.town, self.policy
        pupil = town.relief
        town.keeper = town.relief = None
        if pupil:
            # The newcomer has a prior offer. A local shift plus familiarity
            # must strictly beat that offer to displace it.
            if p.passage and not town.moved and p.job >= 2 + 1:
                self.pay("port", "porter", 1, "passage")
                self.pay("port", "host", 1, "lodging")
                self.pay("port", pupil, p.job, "Foundry shift")
                town.moved = pupil
                return pupil
            town.keeper, town.until = pupil, self.turn + 24
        return None

    def settle(self):
        town, p, t = self.town, self.policy, self.turn
        opening, keeper = town.hooks, town.keeper
        blanks = demand = shipped = 0
        used = moved = assay = motion = fitted_for = None
        bench, freight = "idle", "plain"
        if not town.lost:
            fitted_for = self.fit()
            demand = 1 + int(t % 3 != 0)
            motion = self.meet(demand)
            blanks = 1 + int(p.extra and demand == 2 and not opening)
        fruit = self.bloom(blanks)
        if fruit:
            self.pay("court", "grower", fruit, "picking")
            self.pay("court", "weaver", 1, "plain sling")
            bench, assay = self.work()
            if demand == 2:
                if opening:
                    used, town.hooks = opening[0], opening[1:]
                    if t - used > 6:
                        raise ValueError("expired carrier")
                elif town.short is None:
                    town.short = t
            shipped = 1 + int(used is not None)
            self.pay("court", "skipper", 1, "outward voyage")
            self.pay("port", "grower", shipped, "fruit received")
            self.pay("port", "cook", shipped, "meals")
            if bench == "press":
                freight = self.return_leg()
            if keeper and t == town.until:
                moved = self.handover()
        if (town.coins["held"] != 3 * (town.duty.owed if town.duty else 0)
                or sum(town.coins.values()) != 9000 + p.aid
                or len(town.hooks) > town.places):
            raise ValueError("unbalanced harvest")
        return Harvest(t, town.habitat, blanks, fruit, demand, shipped, opening,
                       used, town.hooks, town.places, fitted_for, keeper, town.keeper, moved,
                       bench, town.teeth, town.kits, assay, freight, motion,
                       town.pact, town.duty, tuple(self.payments))


class Runner:
    """Immutable published dates. Replay from the trusted recipe before restore."""

    def __init__(self, policy=Policy(), bookings=None):
        if type(policy) is not Policy or (bookings is not None and type(bookings) is not Bookings):
            raise ValueError("study input")
        base = simulate()
        base.state.agreement.verify()
        if (base.state.day != 10 or base.state.agreement.grain.stock != (4, 2)
                or base.state.market is None):
            raise ValueError("wrong winter publication")
        seed = base.state.market.habitat
        seed.validate()
        if ((seed.realm, seed.key, seed.season, seed.due) != (ecology.ORCHARD_REALM, 127, 5, 600)
                or seed.lanes != ((0, 0, 4 * Q, 2 * Q), (0, 0, 7 * Q // 2, 0),
                                  ecology.EMPTY, ecology.EMPTY)):
            raise ValueError("unsupported orchard")
        self._opening = base.checkpoint()
        self._policy, self._bookings = policy, bookings
        funds = Counter(court=6000, port=3000, lab=policy.aid)
        self._town = _Town(seed, min(3, policy.rack), policy.kits, funds,
                           skills={1: (1, policy.target)})
        self._rows = ()

    @property
    def rows(self):
        return self._rows

    def advance(self, stop=HORIZON):
        integer("harvest", stop, len(self._rows), HORIZON)
        if self._bookings and stop > 24 * len(self._bookings.lessons):
            raise ValueError("missing booking")
        town = deepcopy(self._town)
        rows = list(self._rows)
        while len(rows) < stop:
            if town.lost and len(rows) == town.lost + 5:
                break  # terminal ecology control
            day = _Day(town, self._policy, self._bookings, len(rows) + 1)
            rows.append(day.settle())
        self._town, self._rows = town, tuple(rows)
        return self._rows

    def checkpoint(self):
        # dataclasses.asdict would let Counter recount (key, value) pairs as keys.
        town = dict(vars(self._town), coins=dict(self._town.coins),
                    habitat=asdict(self._town.habitat))
        body = (asdict(self._policy), self._bookings and asdict(self._bookings),
                town, [asdict(r) for r in self._rows])
        data = json.dumps(body, sort_keys=True, separators=(",", ":"), allow_nan=False)
        return HEADER + len(self._rows).to_bytes(2, "little") + self._opening + data.encode("ascii")

    def restore(self, saved):
        if type(saved) is not bytes or not saved.startswith(HEADER):
            raise ValueError("checkpoint header")
        fresh = Runner(self._policy, self._bookings)
        fresh.advance(int.from_bytes(saved[len(HEADER):len(HEADER) + 2], "little"))
        if self._opening != fresh._opening or saved != fresh.checkpoint():
            raise ValueError("damaged or foreign study")
        self._town, self._rows = fresh._town, fresh._rows
        return self._rows
