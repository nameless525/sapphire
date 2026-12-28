"""The existing winter agreement, its one-sack documents and audience checks."""
from dataclasses import dataclass, replace
from typing import Optional

from .fixtures import Scenario, arcs, flag, integer, quests, trade


@dataclass(frozen=True)
class Receipt:
    """Diagnostic provenance only. Parents index earlier committed history rows."""
    day: int
    owner: str
    kind: str
    detail: str
    parents: tuple = ()

    def __post_init__(self):
        integer("receipt day", self.day, 1, 10)
        if any(type(x) is not str or not x for x in (self.owner, self.kind, self.detail)):
            raise ValueError("receipt text")
        if (type(self.parents) is not tuple or any(type(i) is not int or i < 0 for i in self.parents)
                or len(set(self.parents)) != len(self.parents)):
            raise ValueError("receipt parents")


@dataclass(frozen=True)
class Work:
    """Separate logical counts, never additive times or governor discounts."""
    arc_reads: int = 0
    ferry_decisions: int = 0
    operators: int = 0
    grain_rows: int = 0


@dataclass(frozen=True)
class Fill:
    run: int
    day: int
    destination: int
    path: str
    branch: int = 1

    def __post_init__(self):
        integer("fill run", self.run, 1, 2**64 - 1)
        integer("fill branch", self.branch, 1, 2**32 - 1)
        integer("delivery date", self.day, 1, 10)
        integer("destination", self.destination, 0, 1)
        if type(self.path) is not str or self.path not in ("local", "courier", "workshop", "porter"):
            raise ValueError("delivery path")

    @property
    def ticket(self):
        # The lot has capacity for exactly one movement on a service date.
        return f"river.winter.0.harvest/{self.run}/{self.branch}/{self.day}"

    def row(self):
        return self.ticket, self.destination, self.day


@dataclass(frozen=True)
class Agreement:
    run: int
    branch: int
    grain: arcs.Grain
    fills: tuple = ()
    evidence: tuple = ()

    @classmethod
    def open(cls, s: Scenario):
        lead = arcs.inquire((("grain", True),), deliberate=True)
        return cls(s.run, s.branch, arcs.Grain().accept(lead, agreed=True))

    def verify(self):
        integer("agreement run", self.run, 1, 2**64 - 1)
        integer("agreement branch", self.branch, 1, 2**32 - 1)
        if (type(self.grain) is not arcs.Grain or type(self.fills) is not tuple or len(self.fills) > 6
                or any(type(f) is not Fill or f.run != self.run or f.branch != self.branch
                       or (f.day <= 2) != (f.path == "local") or f.day not in (1, 2, 6, 7, 8, 9)
                       for f in self.fills)
                or tuple(f.day for f in self.fills[:2]) != (1, 2)[:self.grain.day]
                or len({f.day for f in self.fills}) != len(self.fills)):
            raise ValueError("mixed winter deliveries")
        quests.restore(self.grain, tuple(f.row() for f in self.fills), self.grain.allocation)

    def settle(self, s: Scenario, day: int, path: str, incoming: Optional[Fill], *, reference: bool):
        """Return the staged agreement and number of one-sack documents processed."""
        old = self.grain
        integer("date", day, 1, 10)
        if (s.run, s.branch) != (self.run, self.branch) or (old.allocation and old.allocation != s.split):
            raise ValueError("agreement changed")
        if incoming is not None:
            if (type(incoming) is not Fill or incoming.run != self.run or incoming.branch != self.branch
                    or incoming.day != day or type(path) is not str or incoming.path != path):
                raise ValueError("foreign delivery")
            if day <= old.day:
                if incoming not in self.fills:
                    raise ValueError("conflicting delivery")
                return self, 0
            if ((day <= 2) != (path == "local") or old.state != "active"
                    or (day > 2 and not old.allocation) or incoming != proposal(s, old, day, path)):
                raise ValueError("unfunded delivery")
        if old.day + 1 != day:
            raise ValueError("nonconsecutive agreement")
        # Crossing the cutoff takes precedence over even an authorized fill.
        fills = self.fills + ((incoming,) if incoming is not None and day < 10 else ())
        if reference:
            rows = tuple(f.row() for f in fills)
            result = quests.project(rows, s.split if day >= 2 else (), day)
            count = len(rows)
        else:
            if incoming is None:
                result = old.settle(day)
            else:
                result = old.settle(day, incoming.ticket, incoming.destination, 1,
                                    owner="player", hauler="player", binding=arcs.WINTER_LOT)
            if day == 2:
                result = result.choose(s.split)
            count = len(fills) - len(self.fills)
        if (len(result.tickets) != len(fills) or sum(result.stock) + result.source != 6
                or result.awards != int(result.state == "complete")):
            raise ValueError("winter settlement")
        evidence = self.evidence
        if result.opening_ticket and not old.opening_ticket:
            evidence = ((result.opening_ticket, s.donor),)
        return Agreement(self.run, self.branch, result, fills, evidence), count


def proposal(s: Scenario, grain: arcs.Grain, day: int, mode: str) -> Optional[Fill]:
    """The player remains hauler. The mode names the freight authorization."""
    if day <= 2:
        return Fill(s.run, day, 0, "local", s.branch)
    if mode == "none" or day not in (6, 7, 8, s.last_day):
        return None
    destination = int(grain.stock[0] == grain.allocation[0])
    return Fill(s.run, day, destination, mode, s.branch)


def account(s: Scenario, agreement: Agreement, reader: int, *, support=True, disclose=True):
    """A read can narrow existing rights. Return no hidden root, ID, or event count."""
    flag("support", support)
    flag("disclose", disclose)
    integer("reader", reader, 1, 0xffff_fffe)
    grain = agreement.grain
    evidence = {}
    permitted = reader == 90 and s.support and support
    if (permitted and type(agreement.run) is int and type(agreement.branch) is int
            and (agreement.run, agreement.branch) == (s.run, s.branch)
            and type(agreement.fills) is tuple and len(agreement.fills) >= 2
            and type(grain.tickets) is tuple and grain.day >= 2
            and type(grain.stock) is tuple and len(grain.stock) == 2
            and type(grain.stock[0]) is int and grain.stock[0] >= 2
            and type(grain.binding) is tuple and grain.binding == arcs.WINTER_LOT
            and type(grain.binding[2]) is int):
        # Only the two opening documents support the one-hop statement.
        # Never walk later freight, the private journal or a different branch.
        first, opening = agreement.fills[:2]
        if (type(first) is Fill and type(opening) is Fill
                and first == Fill(s.run, 1, 0, "local", s.branch)
                and opening == Fill(s.run, 2, 0, "local", s.branch)
                and grain.tickets[:2] == (first.ticket, opening.ticket)
                and grain.opening_ticket == opening.ticket
                and agreement.evidence == ((opening.ticket, s.donor),)):
            evidence[opening.ticket] = s.donor
    return grain.read_account(grain.opening_ticket, evidence,
                              support=permitted,
                              disclose=reader == 90 and s.disclose and disclose)


@dataclass(frozen=True)
class Standby:
    """Four travel coins held on day 2. The porter earns one per day on call."""
    run: int
    branch: int
    dates: tuple
    paid: int = 0
    player: int = 0

    def __post_init__(self):
        integer("run", self.run, 1, 2**64 - 1)
        integer("branch", self.branch, 1, 2**32 - 1)
        integer("paid", self.paid, 0, 4)
        integer("player", self.player, 0, 1)
        if (type(self.dates) is not tuple or any(type(day) is not int for day in self.dates)
                or self.dates not in ((6, 7, 8, 9), (6, 7, 8, 10))
                or self.paid > 3 and self.dates[-1] == 10
                or self.player and (self.paid != 3 or self.dates[-1] != 10)):
            raise ValueError("standby schedule")

    @property
    def held(self):
        return 4 - self.paid - self.player

    def close(self, s: Scenario, day: int):
        integer("standby day", day, 1, 10)
        if ((s.run, s.branch, s.last_day) != (self.run, self.branch, self.dates[-1])
                or not s.alternate or not s.ridge):
            raise ValueError("unmatched standby")
        if day not in self.dates or self.dates.index(day) < 4 - self.held:
            return self
        if self.dates.index(day) != 4 - self.held:
            raise ValueError("missed standby settlement")
        return replace(self, player=1) if day == 10 else replace(self, paid=self.paid + 1)

    def summary(self):
        return dict(dates=list(self.dates), player=self.player, held=self.held, paid=self.paid)


@dataclass(frozen=True)
class Visit:
    """Detached day-11 control. A job claim earns no wages before the shift."""
    run: int
    branch: int
    action: str
    ledger: trade.Ledger

    def summary(self):
        granted = bool(self.ledger.window)
        return dict(action=self.action, granted=granted, claimed=self.ledger.job[3] == 4,
                    loaves=int(granted and self.action != "claim_shift"),
                    player=dict(self.ledger.balances)[4], stall=dict(self.ledger.balances)[8])

    def retry(self):
        ledger = trade.restart(self.ledger)
        if ledger.window:
            previous, = ledger.window
            ledger, receipt = trade.decide(ledger, previous.command, 12, (4, 8))
            if receipt != previous or ledger != self.ledger:
                raise ValueError("duplicate visit")
        return replace(self, ledger=ledger)


def visit(agreement: Agreement, action: str) -> Visit:
    """Exercise exactly one next-season action on its own dated institutional ledger.

    Slots 4 and 8 are this branch's player and institution accounts. The
    opening is one spending coin and one loaf per authorized small stall.
    """
    if type(action) is not str or action not in ("claim_shift", "buy_market", "buy_foundry"):
        raise ValueError("visit action")
    if agreement.grain.day != 10:
        raise ValueError("season still active")
    agreement.verify()
    schedule = agreement.grain.next_season()
    shift = action == "claim_shift"
    authorized = schedule == (("paid shift", "reduced days") if shift else ("stall", "stall"))
    terms = trade.Terms(base=1, multiplier=trade.Q, lot=52 if action == "buy_foundry" else 51,
                        expiry=12)
    ledger = trade.Ledger(terms=terms, stock=int(authorized and not shift),
                          balances=((4, 1), (8, 0), (90, 0), (99, 0)),
                          job=(11, 1, 12 if authorized and shift else 10, None))
    if authorized:
        command = trade.Command(4, 11, None) if shift else trade.quote(ledger, actor=4)
        ledger, _ = trade.decide(ledger, command, 11, (4, 8))
    return Visit(agreement.run, agreement.branch, action, ledger)
