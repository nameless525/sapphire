"""D28 pollination → D44 access → D24 routing → D27 oil delivery."""
from dataclasses import dataclass
from functools import lru_cache

from .fixtures import Scenario, discovery, ecology, flag, integer, routes, trade


def _orchard(restock):
    # This is a preceding seasonal history, with its fifth crossing published
    # at the opening of date 3. It is not five seasons in one winter day.
    history = ecology.orchard((500,), (0, 127), save=True, restock=restock)
    row = history[-1][0][127]
    row.validate()
    if (row.realm, row.key) != discovery.ORCHARD or row.season != 5:
        raise ValueError("wrong orchard publication")
    return row


orchard = lru_cache(maxsize=2)(_orchard)


@lru_cache(maxsize=8)
def _reverse(cut):
    ranked, slices = routes.solve(cut)
    return ranked, sum(step[0] for step in slices)


def solve(cut, *, reference: bool, families=None, policy=None):
    """Rank under one Opening including the previously losing sellers.

    Count examined arcs here. Use valley.routes.rank directly to also inspect
    compiled decisions, guards and sources. Unsupported cuts take the owner solve.
    """
    # Refuse numeric aliases and mutable replacements before hashing a cut.
    flag("reference", reference)
    if (type(cut) is not routes.Opening or type(cut.closed) is not frozenset
            or type(cut.sellers) is not tuple or type(cut.roads) is not tuple
            or any(type(row) is not tuple or any(type(a) is not tuple or len(a) != 3 for a in row)
                   for row in cut.roads)):
        raise ValueError("supply cut")
    routes.world._validate_arcs(cut.roads)
    integer("oil clock", cut.now, 0, 2**64 - 1)
    integer("dusk", cut.dusk, 0, 2**64 - 1)
    for edge in cut.closed:
        integer("closed edge", edge, 0, routes.world.EMPTY - 1)
    owners = set()
    for seller in cut.sellers:
        if type(seller) is not routes.Seller:
            raise ValueError("seller")
        integer("seller owner", seller.owner, 1, 2**64 - 1)
        integer("seller location", seller.node, 0, len(cut.roads) - 1)
        integer("seller clock", seller.free_at, 0, 2**64 - 1)
        integer("seller stock", seller.stock, 0, 2**64 - 1)
        if seller.owner in owners:
            raise ValueError("duplicate seller")
        owners.add(seller.owner)
    if reference:
        return routes.scalar(cut)
    if families is not None:
        if policy is None:
            raise ValueError("route policy")
        from . import routes as compiled
        ranking = compiled.rank(families, cut, policy)
        if ranking is not None:
            return ranking.rows, ranking.witness_reads
    return _reverse(cut)


@dataclass(frozen=True)
class Approval:
    """The supplier snapshot alone cannot detect a closure followed by a reopening."""
    run: int
    branch: int
    topology: int
    opening: routes.Opening
    command: trade.Command

    def __post_init__(self):
        integer("approval run", self.run, 1, 2**64 - 1)
        integer("approval branch", self.branch, 1, 2**32 - 1)
        integer("approval topology", self.topology, 1, 2**32 - 1)
        if type(self.opening) is not routes.Opening or type(self.command) is not trade.Command:
            raise ValueError("approval")
        self.command.validate()


@dataclass(frozen=True)
class Market:
    habitat: ecology.Habitat
    closed: tuple
    first_edge: int
    topology: int
    reason: str
    ledger: trade.Ledger

    @property
    def lit(self) -> bool:
        # A quoted price or an available road cannot fuel a sailing.
        return bool(self.ledger.window)

    def summary(self):
        accounts = dict(self.ledger.balances)
        return dict(pollinated=self.habitat.pollinated, season=self.habitat.season,
                    closed=list(self.closed), first_edge=self.first_edge, topology=self.topology,
                    oil_paid=sum(r.goods for r in self.ledger.window),
                    oil_stock=self.ledger.stock, seller_balance=accounts[8],
                    buyer_balance=accounts[90], lit=self.lit, reason=self.reason)


def settle(s: Scenario, *, reference: bool, families=None, policy=None):
    """Return one immutable posting and the logical routing reads, including recheck."""
    habitat = (_orchard if reference else orchard)(s.restock)
    verdict = ((habitat.realm, habitat.key), habitat.season, habitat.pollinated)
    paths, _ = discovery.approach((), dry=s.dry, legal=s.permit, season=habitat.season,
                                  verdict=verdict, licensed=False, available=False, jammed=False)
    closed = tuple(edge for edge, blocked in ((1, s.flood), (3, "reed_bank" not in paths))
                   if blocked)
    cut = routes.district()._replace(now=2, dusk=4, closed=frozenset(closed))
    if families is not None and not reference:
        from . import routes as compiled
        # These are producer identities, not permission granted by a cache.
        # All physical and legal restrictions are in the live closed-edge set.
        expected = compiled.Policy(world=s.run, epoch=s.branch, grants=1, endpoints=1,
                                   profile=1, clock=1)
        if type(policy) is not compiled.Policy:
            raise ValueError("route policy")
        if policy != expected:
            families = None
    ranking, reads = solve(cut, reference=reference, families=families, policy=policy)
    ledger = trade.Ledger(terms=trade.Terms(expiry=cut.dusk, base=4, multiplier=trade.Q), stock=1)
    first_edge = 0
    topology = 3 if s.stale else 1
    if families is not None and not reference:
        # Even a nonempty ranking can cause a shortage through its travel
        # time. Check the entire witness before using it for *any* decision.
        # The owner cut is immutable through handoff. Charge this solve once.
        current, slices = routes.solve(cut)
        reads += sum(row[0] for row in slices)
        if (type(ranking) is not tuple or len(ranking) != len(current)
                or any(type(row) is not tuple or len(row) != 4 or any(type(x) is not int for x in row)
                       for row in ranking)
                or ranking != current):
            raise ValueError("changed supply cut" if ranking else "unverified shortage")
    if not ranking:
        reason = "no route before dusk"
    else:
        cost, _, first_edge, seller = ranking[0]
        command = trade.quote(ledger)
        if seller != command.terms.seller[0]:
            raise ValueError("wrong oil owner")
        approved = Approval(s.run, s.branch, 1, cut, command) if s.approved else None
        if approved is None:
            reason = "declined"
        elif approved != Approval(s.run, s.branch, topology, cut, trade.quote(ledger)):
            reason = "stale route approval"
        elif s.oil_at < cut.now + cost:
            reason = "arrival before travel was possible"
        elif s.oil_at >= cut.dusk:
            reason = "missed dusk"
        else:
            if reference:
                current, extra = routes.scalar(cut)
                if current != ranking:
                    raise ValueError("changed supply cut")
                reads += extra
            if reference or families is not None:
                ledger, receipt = trade.decide(ledger, command, s.oil_at, (8, 90))
            else:
                # The existing owner checks a fresh WS2 solve before settlement.
                ledger, receipt = routes.oil(ledger, approved.command, approved.opening, cut, s.oil_at)
                reads *= 2  # routes.oil invokes the same reverse solve with the pinned cut
            if (receipt.goods, receipt.fee, ledger.stock, ledger.window) != (4, 0, 0, (receipt,)):
                raise ValueError("unverified oil delivery")
            reason = "delivered"
    if sum(value for _, value in ledger.balances) != 200 or ledger.stock + len(ledger.window) != 1:
        raise ValueError("oil conservation")
    return Market(habitat, closed, first_edge, topology, reason, ledger), reads
