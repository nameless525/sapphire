"""Finite winter experiments for M7 Studio, never an in-game oracle.

The ten original flags retain their case numbers. Three further switches pay
for a porter, start two workers with different customs, and keep rider 23's
seat. Scores describe authored interventions, not frequencies in real play.
"""
from dataclasses import dataclass, replace
from itertools import product

from . import agency, fixtures, start


NAMES = fixtures.FACTORS + ("alternate", "split_customs", "kept_seat")
BASE = 1 << len(fixtures.FACTORS)
SIZE = 1 << len(NAMES)
GOALS = ("complete", "paid_shift", "both_stalls", "sailing", "workshop", "acknowledged")
READERS = {"operator": 90, "courier": 24, "guest": 25}
VISITS = ("claim_shift", "buy_market", "buy_foundry")


def case(index):
    fixtures.integer("case", index, 0, SIZE - 1)
    return replace(fixtures.variant(index % BASE),
                   alternate=bool(index & BASE), split_customs=bool(index & (BASE * 2)),
                   cancelled=not bool(index & (BASE * 4)))


def outcomes(result):
    s = result.state
    if s.day != 10:
        raise ValueError("unsettled winter")
    grain = s.agreement.grain
    return dict(complete=grain.state == "complete",
                paid_shift=grain.next_season() == ("paid shift", "reduced days"),
                both_stalls=grain.next_season() == ("stall", "stall"),
                sailing=bool(s.ferry.seats), workshop=bool(s.society.opened_on),
                acknowledged=bool(s.acknowledgement))


def _count(table):
    # Python 3.9 has no int.bit_count.
    return bin(table).count("1")


@dataclass(frozen=True)
class Survey:
    """One row per case, named by the complete assignment, never by display order."""
    cube: agency.Cube
    tables: tuple
    checked: bool

    def target(self, goal):
        return self.tables[GOALS.index(goal)]

    def summary(self, goal="complete"):
        target = self.target(goal)
        effects = []
        for i, name in enumerate(self.cube.names):
            pairs, gains, losses = self.cube.paired(target, i)
            effects.append(dict(factor=name, pairs=_count(pairs), gains=_count(gains),
                                losses=_count(losses), unchanged=_count(pairs ^ gains ^ losses)))
        return dict(cases=self.cube.axes + 1, checked=self.checked, goal=goal,
                    totals={name: _count(self.target(name)) for name in GOALS},
                    effects=effects)

    def why(self, index, goal="complete", *, fixed=()):
        """Give all prime reasons and all minimal edits to the opposite verdict.

        Each claimed fact includes a witness. If that fact alone is freed,
        the witness preserves the other facts and flips the verdict.
        """
        cube, target = self.cube, self.target(goal)
        cube._validate(index, target)
        allowed = cube.axes
        for name in fixed:
            allowed &= ~(1 << cube.names.index(name))
        success = bool((target >> index) & 1)
        opposite = cube.legal ^ target if success else target
        reasons = []
        for mask in cube.sufficient(index, target):
            witnesses = {}
            for i in agency.members(mask):
                keep = mask ^ (1 << i)
                possible = cube._subsets(cube.axes ^ keep) << (index & keep)
                witnesses[cube.names[i]] = next(agency.members(opposite & possible))
            reasons.append(dict(facts=cube.labels(mask), witnesses=witnesses))
        edits = cube.edits(index, opposite, allowed=allowed)
        return dict(case=index, goal=goal, reached=success, cases=cube.axes + 1,
                    high_inputs=cube.labels(index),
                    checked=self.checked, reasons=reasons, fixed=cube.labels(cube.axes ^ allowed),
                    edits=[dict(change=cube.labels(e), case=index ^ e) for e in edits])


def sweep(*, expanded=False, verify=False, collect=None):
    """An interruption or mismatch never returns a partial survey.

    A collector is an offline consumer of resolved dated cuts. Publication
    belongs to its caller, only after this entire function returns.
    """
    fixtures.flag("expanded", expanded)
    fixtures.flag("verify", verify)
    cube = agency.Cube(NAMES if expanded else fixtures.FACTORS)
    tables = [0] * len(GOALS)
    for i in range(cube.axes + 1):
        scenario = case(i)
        runner = start(scenario)
        oracle = start(scenario, reference=True) if verify else None
        days = []
        for day in range(1, 11) if collect is not None else (10,):
            result = runner.advance(day)
            if verify:
                ref = oracle.advance(day)
                # Compare owner state, office, letters, market, ticket ledger,
                # crew, paid dates and all parents. Work counters are specific
                # to each solver and deliberately excluded.
                if (result.state != ref.state or result.history != ref.history
                        or result.scenario != ref.scenario):
                    raise ValueError(f"replay mismatch in case {i}, day {day}")
            if collect is not None:
                days.append(result)
        score = outcomes(result)
        for k, name in enumerate(GOALS):
            if score[name]:
                tables[k] |= 1 << i
        if collect is not None:
            collect(i, tuple(days))
    return Survey(cube, tuple(tables), verify)


def replacement(*, readable=True, in_time=True, offers=(0, 1)):
    """One modeled replacement, two possible broken replies.

    Edit zero keeps the already planned replacement. A readable bit here
    models permission, delivery and common understanding before dispatch.
    This hypothetical service spends no actual campaign money.
    """
    fixtures.flag("readable", readable)
    fixtures.flag("in_time", in_time)
    bits = (1, 16)
    table = 0
    for missing, route in product(range(2), repeat=2):
        readbacks = (63 ^ bits[missing]) | bits[route]
        s = fixtures.scenario(restock=False, readbacks=readbacks)
        if outcomes(start(s).advance(10))["complete"]:
            table |= 1 << (route + 2 * missing)
    cube = agency.Cube(("destination", "missing"))
    choice = cube.decision(0, table, controls=1, uncertain=2, offers=offers)
    visible = 2 if readable and in_time else 0
    return dict(table=table, policy=choice.policy(visible), obstruction=choice.obstruction(visible),
                information=choice.information(visible))
