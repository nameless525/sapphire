"""M7 offline Valley integration. One immutable cut spans all participating owners.

These are authored campaign dates, not new gameplay ticks. The owner fixtures
allocate Python objects and do not qualify a shipping build or a new save format.
"""
from __future__ import annotations

from dataclasses import asdict, dataclass, replace
from functools import lru_cache
import json
from typing import Optional

from . import courier, market, society
from .contracts import Agreement, Receipt, Standby, Visit, Work, account, proposal, visit
from .fixtures import Scenario, flag, integer, trade

_HEADER = b"valley.event.v1\0"


@dataclass(frozen=True)
class State:
    day: int
    agreement: Agreement
    society: society.Society
    market: Optional[market.Market] = None
    ferry: Optional[courier.Ferry] = None
    letter: Optional[courier.Letter] = None
    arrival: Optional[courier.Arrival] = None
    acknowledgement: Optional[courier.Acknowledgement] = None
    mode: str = "none"
    porter: Optional[Standby] = None


@dataclass(frozen=True)
class Result:
    scenario: Scenario
    state: State
    history: tuple
    work: Work

    def view(self, reader: int, *, support=True, disclose=True):
        """Audience projection. Neither diagnostic provenance nor the guild board travels."""
        state = self.state
        oven = account(self.scenario, state.agreement, reader, support=support, disclose=disclose)
        facts = dict(day=state.day, oven=oven)
        if state.ferry:
            boat = state.ferry
            facts["sailing"] = "departed" if boat.seats else "cancelled"
            if reader <= 128 and reader != 90:
                facts["booking"] = ("cancelled" if reader == 23 and boat.cancelled
                                    else "aboard" if boat.boarded(reader) else "released")
            if reader == 90:
                facts["oil"] = state.market.reason
            if reader == 24 and state.letter:
                facts["letter"] = ("acknowledged" if state.acknowledgement else
                                   "expired" if state.day >= state.letter.expires else
                                   "awaiting receipt" if state.arrival else "in transit")
        if state.day == 10:
            facts["schedule"] = state.agreement.grain.next_season()
        return facts

    def actions(self):
        grain = self.state.agreement.grain
        if grain.state == "shortfall":
            return ["Keep the market oven open", "Ask about optional recovery work"]
        if grain.state == "complete":
            if grain.stock == (4, 2):
                return ["Take the paid market shift", "Check the foundry’s reduced baking days"]
            return ["Trade at the market stall", "Trade at the foundry stall"]
        if self.state.day < 2:
            return ["Deliver one market sack"]
        if self.state.day == 2:
            return ["Check the oil route before dusk"]
        if self.state.mode != "none":
            # On day nine the last ordinary slot is spent. A day-ten
            # booking, if present, loses to the cutoff before movement.
            if self.state.day == 9:
                return ["Review the cutoff terms", "Read the delivery ledger"]
            return ["Check the next booked freight date", "Read the delivery ledger"]
        hearing = self.state.society.motion and self.scenario.ridge and self.scenario.meeting
        return ["Check the quay noticeboard", "Visit the ridge hearing" if hearing
                else "Read the delivery ledger"]

    def visit(self, action: str) -> Visit:
        """Try a detached claim_shift, buy_market or buy_foundry after the cutoff."""
        return visit(self.state.agreement, action)

    def summary(self):
        """Detached Studio diagnostics. For in-world dialogue use view(reader) only."""
        state = self.state
        grain = state.agreement.grain
        freight = dict(mode=state.mode, market=grain.stock[0], foundry=grain.stock[1],
                       remaining=grain.source, status=grain.state, awards=grain.awards,
                       schedule=list(grain.next_season()), acknowledged=bool(state.acknowledgement))
        return dict(day=state.day, market=state.market.summary() if state.market else None,
                    ferry=state.ferry.summary() if state.ferry else None, freight=freight,
                    porter=state.porter.summary() if state.porter else None,
                    society=state.society.summary(), timeline=[asdict(r) for r in self.history],
                    views=dict(operator=self.view(90), courier=self.view(24), guest=self.view(25)),
                    actions=self.actions())

    def checkpoint(self) -> bytes:
        # Fixed producer schema. Keep all private pins and the paid occurrence.
        # Work counters and caches have no authority and can differ across solvers.
        body = (asdict(self.scenario), asdict(self.state), [asdict(r) for r in self.history])
        payload = json.dumps(body, sort_keys=True, separators=(",", ":"), allow_nan=False,
                             default=bytes.hex).encode("ascii")
        return _HEADER + bytes([self.state.day]) + payload


class _Journal:
    """Stage local rows. A published parent is a one-way, zero-based reference."""

    def __init__(self, previous):
        self.day = previous.state.day + 1
        self.rows = list(previous.history)

    def add(self, owner, kind, detail, *parents):
        index = len(self.rows)
        row = Receipt(self.day, owner, kind, detail, parents)
        if any(p >= index for p in parents):
            raise ValueError("future receipt")
        self.rows.append(row)
        return index

    def last(self, kind, day=None):
        for i in reversed(range(len(self.rows))):
            row = self.rows[i]
            if row.kind == kind and (day is None or row.day == day):
                return i
        raise ValueError("missing evidence for " + kind)


def _quay(s, state, work, journal, reference, families, policy):
    oil, reads = market.settle(s, reference=reference, families=families, policy=policy)
    boat, rows = courier.depart(s.cancelled, oil.lit, reference=reference)
    if (boat.seats, boat.cancelled) != (23 if oil.lit else 0, s.cancelled):
        raise ValueError("mixed fuel and booking cuts")
    letter = courier.dispatch(s, boat)
    # Bind dispatch to the committed allocation before publishing even the
    # first "in transit" view. A letter can be valid for a different pledge.
    order = state.agreement
    expected = (courier.Letter(order.run, order.grain.allocation, order.branch)
                if boat.boarded(24) else None)
    if letter != expected:
        raise ValueError("unmatched dispatch")
    habitat = journal.add("BS1", "orchard", "The third bloom set fruit." if oil.habitat.pollinated
                          else "The third bloom lacked pollinators.")
    bank = journal.add("LC3", "reed_bank", "The reed bank is closed." if 3 in oil.closed
                       else "The reed bank is dry and open under permit.", habitat)
    ford = journal.add("WS2", "ford", "The ford flooded." if 1 in oil.closed else "The ford is open.")
    routes = {7: "Oil merchant 8 can take the reed bank.",
              9: "Oil merchant 8 can take the ford.",
              0: "No supplier can reach the quay before dusk."}
    route = journal.add("WS2", "route", routes[oil.first_edge], bank, ford)
    purchase = journal.add("OB4", "oil", "The ferryman paid four coins for one lot of lamp oil."
                           if oil.lit else f"The ferryman bought no oil ({oil.reason}).", route)
    journal.add("OB4", "report", "Lamp oil demand met." if oil.lit else "Lamp oil short.", purchase)
    queue = journal.add("WS1", "queue", "Rider 23 cancelled." if boat.cancelled else "Rider 23 kept the seat.")
    if boat.seats:
        manifest = ("Courier 24 took the last of 23 seats." if letter
                    else "Rider 23 took the last of 23 seats. Courier 24 stayed ashore.")
    else:
        manifest = "Without lamp oil, the crew cancelled the late ferry. Nobody boarded."
    sailing = journal.add("WS1", "sailing", manifest, purchase, queue)
    journal.add("SL5", "wages", "The crew earned two coins for two hours." if boat.seats
                else "The crew earned one coin for one hour.", sailing)
    if letter:
        journal.add("WS2", "dispatch", "The sealed freight order left on ticket 4294967296.",
                    sailing, journal.last("split"))
    return (replace(state, market=oil, ferry=boat, letter=letter),
            Work(reads, rows, boat.checkpoint[1][0][1], work.grain_rows))


def _receive(s, state, journal):
    sent = state.letter
    if not sent:
        return state
    if journal.day == 4 and s.arrived:
        if not state.ferry.boarded(sent.citizen) or (sent.run, sent.branch) != (s.run, s.branch):
            raise ValueError("unmatched passage")
        state = replace(state, arrival=courier.Arrival(sent, journal.day))
        journal.add("WS2", "arrival", "Courier 24 reached the freight landing.",
                    journal.last("dispatch"))
    if state.arrival and s.delivered and s.acknowledged_at == journal.day:
        receipt = courier.Acknowledgement(sent, journal.day)
        ack = courier.acknowledge(state.arrival, receipt, state.acknowledgement)
        if ack != (receipt if journal.day < sent.expires else None):
            raise ValueError("unmatched acknowledgement")
        if ack:
            journal.add("SL5", "acknowledgement", "The freight clerk acknowledged the order.",
                        journal.last("arrival"), journal.last("split"))
            return replace(state, acknowledgement=ack, mode="courier")
    if journal.day == sent.expires and not state.acknowledgement:
        detail = ("No landing was confirmed before expiry." if not state.arrival else
                  "The receipt arrived after expiry." if s.delivered else "No receipt arrived.")
        journal.add("WS2", "expired", detail, journal.last("arrival" if state.arrival else "dispatch"))
    return state


@lru_cache(maxsize=512)
def _guild(current, observation):
    return society.step(current, observation)


def _initial_guild(s):
    return society.Society(s.seed, s.funds, s.materials, (0, 7) if s.split_customs else (0, 0),
                           run=s.run, branch=s.branch)


def _guild_day(s, current, day, lit, reference):
    """Apply the town's own report clock. Only day 3 reads the new oil outcome."""
    # Days without an order have zero unmet demand. Only dates 2 and 3 have
    # a positive demand, and day 2 is an already confirmed market report.
    short = s.previous_short if day == 2 else (day == 3 and not lit)
    observation = society.Day(day, short, route=s.ridge, meeting=s.meeting,
                              available=s.available if s.staff else 0, land=s.land,
                              walkable=s.walkable, readbacks=s.readbacks, willing=s.willing,
                              opposed=s.opposed, vote=s.vote, clerk=s.clerk, card=s.card,
                              repair=s.repair)
    if reference:
        new, offer = society.step(current, observation, reference=True)
    else:
        new, offer = _guild(current, observation)
    if (new.funds + new.paid != s.funds or new.materials + 2 * bool(new.opened_on) != s.materials
            or new.extra_capacity != offer.extra_capacity or new.day != day):
        raise ValueError("guild conservation")
    return new, offer


def _service(capacity, porter):
    """An unsigned order can use next-date capacity or prepaid standby."""
    return "workshop" if capacity else "porter" if porter else "none"


def _hearing(s, state, journal, reference):
    day = journal.day
    new, offer = _guild_day(s, state.society, day, state.market.lit if day == 3 else None, reference)
    if offer.events:
        if day == 3:
            parents = journal.last("report", 2), journal.last("report", 3)
        else:
            parents = (journal.last("guild"),)
        journal.add("SL4", "guild", " ".join(offer.events), *parents)
    mode = state.mode
    if day >= 5 and not state.acknowledgement:
        # A workshop earns capacity only for the *next* date. A porter
        # contract, if selected, was voluntarily funded in advance.
        mode = _service(offer.extra_capacity, state.porter)
    return replace(state, society=new, mode=mode)


def _movement(s, old, porter, day, path, reference):
    """Resolve one date privately. Returning a new value does not issue any receipt."""
    incoming = proposal(s, old.grain, day, path)
    # Include the refused date at the cutoff. A missing proposal there would
    # otherwise leave both the final stock and the earned award unchanged.
    due = day <= 2 or (path != "none" and day in (6, 7, 8, s.last_day))
    if (incoming is not None) != due:
        raise ValueError("missing or unexpected freight proposal")
    settled = porter.close(s, day) if porter else None
    if path == "porter" and (porter is None or (incoming and settled == porter)):
        raise ValueError("no funded porter date" if porter else "missing porter contract")
    agreement, rows = old.settle(s, day, path, incoming, reference=reference)
    return agreement, rows, incoming, settled


def _freight(s, state, work, journal, reference):
    day = journal.day
    old = state.agreement
    porter = state.porter
    if day == 1:
        journal.add("LC6", "agreement", "The player committed six winter sacks. "
                    "The market secured three and the foundry secured two.")
    if day == 2:
        journal.add("OB4", "report", "Lamp oil short." if s.previous_short else "Lamp oil demand met.")
    path = "local" if day <= 2 else state.mode
    if day >= 6:
        # Today's freight can use only the previous close's posted capacity.
        # A mode label alone is insufficient to issue a delivery.
        funded = ("courier" if state.acknowledgement else "workshop" if state.society.extra_capacity
                  else "porter" if porter else "none")
        if path != funded:
            raise ValueError("unfunded freight mode")
    new, rows, incoming, settled = _movement(s, old, porter, day, path, reference)
    if porter:
        if settled != porter:
            detail = ("The cutoff released the final standby coin to the player." if day == 10
                      else "The porter earned one coin for standing by on the ridge.")
            journal.add("SL3", "standby", detail, journal.last("porter"))
        porter = settled
    if incoming and day < 10:
        if day <= 2:
            parents = (journal.last("agreement"),)
        else:
            evidence = {"courier": "acknowledgement", "workshop": "guild", "porter": "standby"}
            parents = (journal.last("split"), journal.last(evidence[path]))
        name = ("market", "foundry")[incoming.destination]
        service = {"local": "on the local run", "courier": "under the clerk’s order",
                   "workshop": "with a pack from the ridge shed",
                   "porter": "with the contracted ridge porter"}
        journal.add("OB5", "fill", f"The player hauled one sack to the {name} {service[path]}.", *parents)
    if day == 2:
        journal.add("SO1", "oven", "The market oven reopened.", journal.last("fill"))
        journal.add("NV2", "split", f"The player pledged {s.split[0]} sacks to the market "
                    f"and {s.split[1]} to the foundry in total.",
                    journal.last("fill", 1), journal.last("fill", 2))
        if s.alternate and s.ridge:
            porter = Standby(s.run, s.branch, (6, 7, 8, s.last_day))
            journal.add("SL3", "porter", "The player set aside four coins for four days of porter standby.",
                        journal.last("split"))
    if day == 6 and state.mode == "none":
        parents = [journal.last("sailing"), journal.last("report", 2), journal.last("report", 3)]
        if state.letter:
            parents.append(journal.last("expired"))
        if any(r.kind == "guild" for r in journal.rows):
            parents.append(journal.last("guild"))
        journal.add("LC6", "missed", "No authorized freight slot on the first dispatch date.", *parents)
    if new.grain.awards > old.grain.awards:
        journal.add("NV2", "award", "The sixth sack arrived in time. The player earned the agreed reward.",
                    *(i for i, r in enumerate(journal.rows) if r.kind == "fill"))
    if day == 10:
        if incoming:
            journal.add("NV2", "late", "The cutoff preceded the final sack. It stayed at the source.",
                        journal.last("split"))
        roots = tuple(i for i, row in enumerate(journal.rows)
                      if row.kind in ("split", "fill", "missed", "late", "award"))
        next_season = {
            ("paid shift", "reduced days"): "The market keeps a paid baking shift. The foundry bakes on fewer days.",
            ("stall", "stall"): "Two smaller stalls keep both towns selling bread next season.",
            ("optional recovery",): "The winter road closed with sacks undelivered. Recovery work is available.",
        }
        journal.add("NV2", "cutoff", next_season[new.grain.next_season()], *roots)
    return replace(state, agreement=new, porter=porter), replace(work, grain_rows=work.grain_rows + rows)


def _next(result: Result, reference: bool, families, policy) -> Result:
    journal = _Journal(result)
    s, state, work = result.scenario, result.state, result.work
    if journal.day == 3:
        state, work = _quay(s, state, work, journal, reference, families, policy)
    if journal.day in (4, 5):
        state = _receive(s, state, journal)
    state, work = _freight(s, state, work, journal, reference)
    state = _hearing(s, state, journal, reference)
    return Result(s, replace(state, day=journal.day), tuple(journal.rows), work)


class Runner:
    """A transaction publishes its complete requested date range or nothing."""

    def __init__(self, s: Scenario, *, reference: bool = False, families=None, policy=None):
        if type(s) is not Scenario:
            raise ValueError("scenario")
        self._reference = flag("reference", reference)
        if (families is None) != (policy is None):
            raise ValueError("route policy")
        self._families, self._policy = families, policy
        guild = _initial_guild(s)
        self._result = Result(s, State(0, Agreement.open(s), guild), (), Work())

    def advance(self, day: int) -> Result:
        draft = self._result
        integer("date", day, draft.state.day, 10)
        while draft.state.day < day:
            draft = _next(draft, self._reference, self._families, self._policy)
        self._result = draft
        return draft

    def checkpoint(self) -> bytes:
        return self._result.checkpoint()

    def restore(self, saved: bytes) -> Result:
        """Bounded replay against trusted inputs, never deserializing foreign state.

        Up to ten dates are rebuilt. A recomputed checksum cannot legalize an
        orphaned ticket, a changed vote, a private claim or a mixed prefix.
        """
        if type(saved) is not bytes or len(saved) <= len(_HEADER) or not saved.startswith(_HEADER):
            raise ValueError("checkpoint header")
        fresh = Runner(self._result.scenario, reference=self._reference,
                       families=self._families, policy=self._policy)
        candidate = fresh.advance(saved[len(_HEADER)])
        if candidate.checkpoint() != saved:
            raise ValueError("mixed or damaged checkpoint")
        candidate.state.agreement.verify()
        if candidate.state.market:
            trade.restart(candidate.state.market.ledger)
        self._result = candidate
        return candidate

    def result(self) -> Result:
        return self._result


def start(scenario: Scenario = Scenario(), *, reference: bool = False,
          families=None, policy=None) -> Runner:
    return Runner(scenario, reference=reference, families=families, policy=policy)


def simulate(scenario: Scenario = Scenario(), *, reference: bool = False,
             families=None, policy=None) -> Result:
    return start(scenario, reference=reference, families=families, policy=policy).advance(10)


_CACHES = dict(orchard=market.orchard, routes=market._reverse,
               departures=courier.departures, guild=_guild)


def clear_cache():
    for function in _CACHES.values():
        function.cache_clear()


def cache_info():
    return {key: function.cache_info()._asdict() for key, function in _CACHES.items()}
