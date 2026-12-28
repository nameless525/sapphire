"""Exact Studio projections and a verifiable minimum set of review histories.

Each bit is one detached owner history. Inputs to an operation are its
complete *local* arguments in this fixed experiment. Only named effects
feed another operation. Results never issue receipts or authorize an action.
"""
from dataclasses import dataclass, replace
from itertools import product
from typing import NamedTuple

from . import agency, courier, event, fixtures, market, review
from .contracts import Agreement, Fill, Standby


class ProjectionLimit(OverflowError):
    """Exhausted work space. Every other failure is a broken experiment."""


def _typed(value):
    """The alphabet is finite. In particular, 1 and True cannot share a row."""
    if type(value) is tuple:
        return tuple(_typed(v) for v in value)
    if type(value) not in (bool, int, str):
        raise ValueError("mutable or unsupported projected value")
    return type(value), value


class Cell(NamedTuple):
    stage: str
    inputs: tuple
    output: tuple
    support: int


def _column(domain, rows):
    """Check one complete partition. Coalesce equal values only after checking."""
    values = {}
    seen = 0
    for value, support in rows:
        key = _typed(value)
        if (type(support) is not int or support <= 0 or support & ~domain or seen & support):
            raise ValueError("empty, foreign or overlapping support")
        seen |= support
        prior = values.get(key)
        values[key] = (value, support | (prior[1] if prior else 0))
    if seen != domain:
        raise ValueError("incomplete column")
    return tuple(values.values())


def _join(domain, columns, limit):
    # A nonempty partial key always has a completion. On checked partitions
    # later stages can only split a partial key, never eliminate it.
    rows = [((), domain)]
    for column in columns:
        following = []
        for args, lanes in rows:
            for value, support in column:
                common = lanes & support
                if common:
                    if len(following) == limit:
                        raise ProjectionLimit("projection too wide, use ordinary replay")
                    following.append((args + (value,), common))
        rows = following
    return rows


def _oil(restock, flood, permit):
    s = fixtures.Scenario(restock=restock, flood=flood, permit=permit)
    oil, _ = market.settle(s, reference=False)
    return oil.lit, oil.first_edge


def _mail(lit, kept, delivered, split):
    s = fixtures.Scenario(cancelled=not kept, delivered=delivered, split=split)
    boat, _ = courier.depart(s.cancelled, lit, reference=False)
    sent = courier.dispatch(s, boat)
    ack = None
    if sent and s.arrived and s.delivered:
        # In this experiment the landing and optional signed reply are both
        # dated 4. A different landing date needs another input and a new proof.
        ack = courier.acknowledge(courier.Arrival(sent, 4),
                                  courier.Acknowledgement(sent, s.acknowledged_at))
    return bool(boat.seats), bool(sent), bool(ack), boat.wages


def _council(lit, previous, vote, staff, materials, clash):
    s = fixtures.Scenario(previous_short=previous, vote=vote, staff=staff,
                          materials=materials, split_customs=clash)
    current = event._initial_guild(s)
    next_dates = []
    for day in range(1, 11):
        current, offer = event._guild_day(s, current, day, lit if day == 3 else None, False)
        if 5 <= day <= 9:
            next_dates.append(offer.extra_capacity)
    return bool(current.opened_on), tuple(next_dates), current.paid, current.materials


def _terminal(agreement, porter):
    g = agreement.grain
    return (g.state == "complete", g.next_season() == ("paid shift", "reduced days"),
            g.next_season() == ("stall", "stall"), g.stock, g.source, g.awards,
            tuple((f.day, f.path, f.destination) for f in agreement.fills),
            (porter.paid, porter.held, porter.player) if porter else ())


def _delivery(signed, capacity, alternate, split, last):
    s = fixtures.Scenario(alternate=alternate, split=split, last_day=last)
    agreement = Agreement.open(s)
    porter = None
    for day in range(1, 11):
        if day <= 2:
            path = "local"
        elif signed and day >= 4:
            path = "courier"
        else:
            path = event._service(capacity[day-6], porter) if day >= 6 else "none"
        agreement, _, _, porter = event._movement(s, agreement, porter, day, path, False)
        if day == 2 and s.alternate and s.ridge:
            porter = Standby(s.run, s.branch, (6, 7, 8, s.last_day))
    return _terminal(agreement, porter)


# stage, argument columns, output columns, detached pure computation
STAGES = (
    ("oil", ("restock", "flood", "permit"), ("lit", "edge"), _oil),
    ("mail", ("lit", "kept_seat", "delivered", "split"),
     ("sailing", "sent", "acknowledged", "wages"), _mail),
    ("council", ("lit", "previous_short", "vote", "staff", "materials", "split_customs"),
     ("workshop", "capacity", "council_pay", "boards_left"), _council),
    ("delivery", ("acknowledged", "capacity", "alternate", "split", "last_day"),
     ("complete", "paid_shift", "both_stalls", "stock", "source", "awards", "movements", "pay"), _delivery),
)


def _level(s, name):
    return not s.cancelled if name == "kept_seat" else getattr(s, name)


def _evidence(s, days):
    """Independent dated control for the thirteen switches in review.case.

    Both replays and the local projections share dispatch and movement code.
    Use the fixture rules directly here. Do not derive a failed attempt from
    the remaining stock, or a valid order from a truthy acknowledgement.
    """
    lit = not s.flood or (s.restock and s.permit)
    letter = courier.Letter(s.run, s.split, s.branch) if lit and s.cancelled else None
    landing = courier.Arrival(letter, 4) if letter else None
    signed = courier.Acknowledgement(letter, 4) if letter and s.delivered else None
    built = not lit and s.previous_short and s.vote and s.staff and s.materials == 2
    history = days[-1].history
    keys = [(r.day, r.kind) for r in history]
    if (len(set(keys)) != len(keys) or any(not 1 <= d <= 10 for d, _ in keys)
            or any(a.day > b.day for a, b in zip(history, history[1:]))
            or any(p >= i for i, row in enumerate(history) for p in row.parents)):
        raise ValueError("invalid receipt chronology")

    # The dated outcomes and mandatory supporting records. Additional
    # diagnostic detail may be supplied without changing these obligations.
    expected = {(1, "fill"): ((1, "agreement"),), (2, "fill"): ((1, "agreement"),),
                (2, "oven"): ((2, "fill"),), (2, "split"): ((1, "fill"), (2, "fill")),
                (10, "cutoff"): ((2, "split"),)}
    if letter:
        expected[3, "dispatch"] = ((3, "sailing"), (2, "split"))
        expected[4, "arrival"] = ((3, "dispatch"),)
        if signed:
            expected[4, "acknowledgement"] = ((4, "arrival"), (2, "split"))
        else:
            expected[5, "expired"] = ((4, "arrival"),)
    if s.alternate:
        expected[2, "porter"] = ((2, "split"),)

    fills = []
    path = "none"
    cursor = 0
    for day, cut in enumerate(days, 1):
        while cursor < len(history) and history[cursor].day <= day:
            cursor += 1
        if cut.history != history[:cursor]:
            raise ValueError("wrong daily evidence")
        if day <= 2:
            fills.append(Fill(s.run, day, 0, "local", s.branch))
        elif day in (6, 7, 8, s.last_day):
            if s.alternate:
                expected[day, "standby"] = ((2, "porter"),)
            if path == "none":
                if day == 6:
                    expected[day, "missed"] = ((3, "sailing"), (2, "report"), (3, "report"))
            elif day == 10:
                expected[day, "late"] = ((2, "split"),)
            else:
                to = int(len(fills) >= s.split[0])
                fills.append(Fill(s.run, day, to, path, s.branch))
                source = {"courier": (4, "acknowledgement"), "workshop": (day - 1, "guild"),
                          "porter": (day, "standby")}[path]
                expected[day, "fill"] = ((2, "split"), source)
                if len(fills) == 6:
                    expected[day, "award"] = tuple((f.day, "fill") for f in fills)
        # A workshop can support only *tomorrow's* shipment. In this sweep
        # a mismatched first fitting is repaired on the following date.
        path = ("courier" if signed and day >= 4 else
                "workshop" if built and day >= 5 + int(s.split_customs) else
                "porter" if s.alternate and day >= 5 else "none")
        state = cut.state
        if ((state.letter, state.arrival, state.acknowledgement) !=
                (letter if day >= 3 else None, landing if day >= 4 else None, signed if day >= 4 else None)
                or state.mode != path or state.agreement.fills != tuple(fills)):
            raise ValueError(f"freight evidence mismatch on day {day}")
    kinds = {"fill", "oven", "split", "dispatch", "arrival", "acknowledgement", "expired",
             "porter", "standby", "missed", "late", "award", "cutoff"}
    if {k for k in keys if k[1] in kinds} != set(expected):
        raise ValueError("missing or unexpected freight evidence")
    for key, row in zip(keys, history):
        if key in expected and not set(expected[key]).issubset(keys[p] for p in row.parents):
            raise ValueError("missing freight parent")


def freight_evidence(number, survey):
    """Privileged explanation of one sealed history, never a reader hint.

    The full survey need not have been verified. Recheck this case against
    both dated replays and the independent control before publishing it.
    """
    s = review.case(number)
    runner, control = event.start(s), event.start(s, reference=True)
    days = tuple(runner.advance(day) for day in range(1, 11))
    for day, cut in enumerate(days, 1):
        if cut.checkpoint() != control.advance(day).checkpoint():
            raise ValueError(f"evidence mismatch on day {day}")
    _evidence(s, days)
    if any(value != bool(survey.target(goal) & (1 << number))
           for goal, value in review.outcomes(days[-1]).items()):
        raise ValueError("evidence disagrees with survey")

    end = days[-1].state
    boat = end.ferry
    # Only one earlier ticket can withdraw. A cancelled departure never
    # reaches the rank guard, and a missed seat never generates a letter.
    rank = 24 - int(boat.cancelled) if boat.seats else None
    passage = dict(oil=end.market.reason, seats=boat.seats, rank=rank,
                   margin=boat.seats - rank if rank else None,
                   landed_on=end.arrival.day if end.arrival else None,
                   outcome=("no oil" if not boat.seats else "no seat" if not end.letter else
                            "signed on day 4" if end.acknowledgement else "expired on day 5"))
    hearing = days[3].state.society
    bench = days[4].state.society
    workshop = dict(shortage_days=[d for d in (2, 3) if days[d-1].state.society.last_short],
                    hearing_on_4=hearing.events[0] if hearing.events else "no motion",
                    opened_on=bench.opened_on or None,
                    first_fitting=("matched" if bench.extra_capacity else "mismatched")
                    if bench.opened_on else None)
    porter = (dict(reserved_on=2, paid=end.porter.paid, returned=end.porter.player)
              if end.porter else dict(reserved_on=None))
    dates = []
    fills = {f.day: f for f in end.agreement.fills}
    for day in (6, 7, 8, s.last_day):
        prior = days[day - 2].state
        # Standby is paid even alongside another route. List every offer
        # separately from the actual movement and the day-10 refusal.
        offered = [name for name, active in (("courier", prior.acknowledgement),
                                             ("workshop", prior.society.extra_capacity),
                                             ("porter", prior.porter and day in prior.porter.dates))
                   if active]
        fill = fills.get(day)
        if prior.mode != (offered[0] if offered else "none"):
            raise ValueError(f"unverified freight offer on day {day}")
        outcome = ("cutoff" if day == 10 else "no service" if not fill else
                   ("market", "foundry")[fill.destination])
        dates.append(dict(day=day, offered=offered, used=fill.path if fill else None, outcome=outcome))
    return dict(audience="studio", replayed_case=number, courier=passage, workshop=workshop, porter=porter,
                freight=dates, sacks_left=end.agreement.grain.source)


def _observed(days):
    """The dated owner columns compared with each local projection."""
    state = days[-1].state
    return (
        (state.market.lit, state.market.first_edge),
        (bool(state.ferry.seats), bool(state.letter), bool(state.acknowledgement), state.ferry.wages),
        (bool(state.society.opened_on), tuple(d.state.society.extra_capacity for d in days[4:9]),
         state.society.paid, state.society.materials),
        _terminal(state.agreement, state.porter),
    )


@dataclass(frozen=True)
class Projection:
    survey: review.Survey
    cells: tuple

    def observe(self, number, days):
        """Reject a mismatched endpoint anywhere in the chain, even on goal parity."""
        fixtures.integer("case", number, 0, self.survey.cube.axes)
        s = review.case(number)
        if len(days) != 10 or any(d.scenario != s or type(d.state.day) is not int or d.state.day != i
                                  for i, d in enumerate(days, 1)):
            raise ValueError("wrong projection history")
        _evidence(s, days)
        actual = _observed(days)
        lane = 1 << number
        facts = {name: _level(s, name) for name in self.survey.cube.names}
        expected = 0
        for cell in self.cells:
            if cell.support & lane:
                pos = _STAGE_POS.get(cell.stage)
                if pos != expected:
                    raise ValueError("missing or reordered projection")
                _, inputs, outputs, _ = STAGES[pos]
                if (_typed(cell.inputs) != _typed(tuple(facts[k] for k in inputs))
                        or _typed(cell.output) != _typed(actual[pos])):
                    raise ValueError(f"projection mismatch in {cell.stage} for case {number}")
                expected += 1
                facts.update(zip(outputs, actual[pos]))
        if expected != len(STAGES):
            raise ValueError("missing projection")

    def cover(self):
        return make_cover(tuple(c.support for c in self.cells), self.survey.cube.legal)

    def report(self, *, proof=False):
        selected = self.cover()
        result = dict(verified=self.survey.checked, domain=self.survey.cube.axes + 1,
                      goals=self.survey.summary()["totals"],
                      stages={name: sum(c.stage == name for c in self.cells) for name in _STAGE_POS},
                      inputs=len(self.cells), lower_bound=len(selected.disjoint),
                      count=len(selected.cases), minimum_proved=selected.optimal,
                      cases=selected.cases)
        if proof:
            result["pairwise_disjoint"] = selected.disjoint
            result["rows"] = [
                dict(id=i, stage=c.stage, arguments=dict(zip(STAGES[_STAGE_POS[c.stage]][1], c.inputs)),
                     outputs=dict(zip(STAGES[_STAGE_POS[c.stage]][2], c.output)),
                     population=review._count(c.support),
                     witness=next(n for n in selected.cases if (1 << n) & c.support))
                for i, c in enumerate(self.cells)]
        return result


_STAGE_POS = {stage[0]: k for k, stage in enumerate(STAGES)}


def project(*, verify=False, limit=64):
    """Compute the six goals and diagnostic columns. No mutable owner is shared."""
    fixtures.flag("verify", verify)
    fixtures.integer("limit", limit, 1, review.SIZE)
    cube = agency.Cube(review.NAMES)
    low, high = review.case(0), review.case(cube.axes)
    columns, cells = {}, []
    for i, name in enumerate(cube.names):
        zeros = cube._low[i]
        columns[name] = _column(cube.legal, [(_level(low, name), zeros),
                                             (_level(high, name), cube.full ^ zeros)])
    for stage, inputs, outputs, operation in STAGES:
        rows = _join(cube.legal, [columns[k] for k in inputs], limit)
        added = []
        for values, support in rows:
            output = operation(*values)
            if type(output) is not tuple or len(output) != len(outputs):
                raise ValueError("wrong projection schema")
            added.append(Cell(stage, values, output, support))
        for i, name in enumerate(outputs):
            if name in columns:
                raise ValueError("duplicate projection writer")
            columns[name] = _column(cube.legal, ((c.output[i], c.support) for c in added))
        cells.extend(added)
    tables = []
    for name in review.GOALS:
        if any(type(value) is not bool for value, _ in columns[name]):
            raise ValueError("non-boolean goal")
        tables.append(sum(support for value, support in columns[name] if value))
    result = Projection(review.Survey(cube, tuple(tables), False), tuple(cells))
    if verify:
        full = review.sweep(expanded=True, verify=True, collect=result.observe)
        if full.tables != result.survey.tables:
            raise ValueError("full table disagreement")
        result = replace(result, survey=full)
    return result


def _supports(masks, domain):
    if (type(domain) is not int or domain <= 0 or domain.bit_length() > 1 << agency.MAX_FACTORS
            or type(masks) is not tuple or not 1 <= len(masks) <= 512
            or any(type(s) is not int or s <= 0 or s & ~domain for s in masks)):
        raise ValueError("invalid family of review obligations")


@dataclass(frozen=True)
class Cover:
    """A hitting set and an independent lower bound. The two need not agree."""
    cases: tuple
    disjoint: tuple

    @property
    def optimal(self):
        return len(self.cases) == len(self.disjoint)

    def check(self, masks, domain):
        """Only set membership, coverage and pairwise disjointness are trusted."""
        _supports(masks, domain)
        seen = hit = 0
        for item in self.disjoint:
            fixtures.integer("obligation", item, 0, len(masks) - 1)
            if seen & masks[item]:
                raise ValueError("overlapping lower bound")
            seen |= masks[item]
        for number in self.cases:
            fixtures.integer("case", number, 0, domain.bit_length() - 1)
            lane = 1 << number
            if lane & hit or not domain & lane:
                raise ValueError("duplicate or unavailable witness")
            hit |= lane
        if any(not hit & m for m in masks):
            raise ValueError("unvisited input tuple")
        return self


def make_cover(masks, domain):
    """Small supports first. A missed optimum yields a gap, never a false proof.

    The disjoint supports must each receive a different witness. Within each,
    intersect compatible uncovered obligations before choosing an actual lane.
    Finally cover any remaining cases without weakening the lower bound.
    """
    _supports(masks, domain)
    order = sorted(range(len(masks)), key=lambda j: review._count(masks[j]))
    occupied = 0
    lower = []
    for i in order:
        if not occupied & masks[i]:
            occupied |= masks[i]
            lower.append(i)
    chosen = 0
    for i in lower + order:
        if chosen & masks[i]:
            continue
        candidates = masks[i]
        for j in order:
            if not chosen & masks[j] and candidates & masks[j]:
                candidates &= masks[j]
        chosen |= candidates & -candidates
    return Cover(tuple(agency.members(chosen)), tuple(lower)).check(masks, domain)


# A candidate certificate, never a source of outcomes. Recheck its upper
# bound and a separate lower bound on the actual survey before use.
_EXTRA = (625, 633, 635, 638, 639, 690, 722, 738, 752, 754, 755, 758, 759, 1536, 1792, 4729)


def _requirements(survey):
    if survey.cube.names != review.NAMES or survey.cube.legal != survey.cube.full:
        raise ValueError("wrong contrast domain")
    directions, patterns = {}, {}
    target = survey.target("complete")
    for i in range(len(survey.cube.names)):
        _, gains, losses = survey.cube.paired(target, i)
        for sign, mask in (("gain", gains), ("loss", losses)):
            if mask:
                directions[i, sign] = [(x, x | (1 << i)) for x in agency.members(mask)]
    for x in agency.members(survey.cube.legal):
        goals = tuple(g for g, table in zip(review.GOALS, survey.tables) if table & (1 << x))
        patterns.setdefault(goals, set()).add(x)
    return directions, patterns


def _witnesses(directions, patterns, base, chosen):
    missing, effects, endings = {}, [], []
    for (i, sign), pairs in directions.items():
        old = next(((a, b) for a, b in pairs if a in base and b in base), None)
        pair = old or next(((a, b) for a, b in pairs if a in chosen and b in chosen), None)
        if pair is None:
            raise ValueError("missing matched contrast")
        effects.append(dict(factor=review.NAMES[i], effect=sign, low=pair[0], high=pair[1]))
        if not old:
            missing[i, sign] = pairs
    for goals, cases in patterns.items():
        if cases.isdisjoint(chosen):
            raise ValueError("missing joint ending")
        endings.append(dict(goals=goals, case=min(cases & base or cases & chosen)))
    return missing, effects, endings


def contrasts(survey, fixed):
    """Minimum additions *holding this local review set fixed*.

    Show both endpoints of every attainable signed one-factor effect on
    completion, and one case for every joint pattern of the six goals.
    """
    directions, patterns = _requirements(survey)
    if (type(fixed) is not tuple or any(type(x) is not int or not 0 <= x < review.SIZE
                                       for x in fixed + _EXTRA)
            or len(set(fixed)) != len(fixed)):
        raise ValueError("wrong contrast domain")
    base = set(fixed)
    chosen = base.union(_EXTRA)
    missing, effects, endings = _witnesses(directions, patterns, base, chosen)
    graph = {}
    for pairs in missing.values():
        for a, b in pairs:
            graph.setdefault(a, set()).add(b)
            graph.setdefault(b, set()).add(a)

    # Choose one edge per missing direction. Any cycle must flip each axis
    # twice, so only axes with BOTH signs could occur. Freeze the other
    # coordinates. Within every such slice each axis has at most one sign,
    # which rules out a cycle since a direction is used at most once.
    both = sum(1 << i for i, sign in missing if sign == "gain" and (i, "loss") in missing)
    signs = {}
    for (i, sign), pairs in missing.items():
        if both & (1 << i) and any(signs.setdefault((i, a & ~both), sign) != sign for a, _ in pairs):
            raise ValueError("contrast forest unproved")
    # Each tree costs at least its edge count in new cases if at most one
    # old vertex is reachable. A direction entirely outside the reachable
    # graph needs a tree with one more new vertex than edges.
    unseen = set(graph)
    for root in base.intersection(graph):
        if root not in unseen:
            raise ValueError("two existing cases in one contrast component")
        stack = [root]
        unseen.remove(root)
        while stack:
            fresh = graph[stack.pop()] & unseen
            unseen -= fresh
            stack.extend(fresh)
    isolated = next((k for k, pairs in missing.items() if all(a in unseen for a, _ in pairs)), None)
    lower = len(missing) + int(isolated is not None)

    lower += sum(cases.isdisjoint(base) and cases.isdisjoint(graph) for cases in patterns.values())
    if lower != len(chosen - base) or lower != len(_EXTRA):
        raise ValueError("minimum supplement unproved")
    return dict(fixed_count=len(base), minimum_added=lower, added=_EXTRA, total=len(chosen),
                missing_directions=len(missing), effects=effects, endings=endings)



# A starting set of matched pairs. The lower bound does not use this set.
_JOINT_SEED = (246, 519, 526, 527, 539, 543, 556, 558, 630, 694, 726, 742, 755,
               756, 758, 759, 2806, 3830, 4623)


def _joint_bound(projection, directions):
    # Every local cover hits every disjoint row. Erasing these two axes
    # preserves each row. Each erasure collapses at least one required
    # pair, even after the other axis has been erased.
    rows = projection.cover().disjoint
    labels = {x: j for j in rows for x in agency.members(projection.cells[j].support)}
    erased = ("delivered", "kept_seat")
    bits = sum(1 << review.NAMES.index(name) for name in erased)
    if (len(labels) != review.SIZE or not set(erased) <= {review.NAMES[i] for i, _ in directions}
            or any(labels[x] != labels[x & ~bits] for x in labels)):
        raise ValueError("joint projection unproved")

    # Count extra distinct projected histories forced into already covered
    # rows by three required comparisons. Test every choice of their pairs.
    required = (("restock", "loss"), ("permit", "loss"), ("flood", "gain"))
    choices = [directions.get((review.NAMES.index(name), sign), ()) for name, sign in required]
    if tuple(map(len, choices)) != (6, 6, 18):
        raise ValueError("unexpected contrast family")
    extra = len(rows)
    for edges in product(*choices):
        points = {x & ~bits for edge in edges for x in edge}
        extra = min(extra, len(points) - len({labels[x] for x in points}))
    return dict(disjoint_rows=len(rows), erased=erased, comparisons=required,
                choices=tuple(map(len, choices)), forced_duplicates=extra)


def joint(projection):
    """Minimum local, matched and joint-ending cover, free to replace all cases."""
    directions, patterns = _requirements(projection.survey)
    proof = _joint_bound(projection, directions)
    lower = proof["disjoint_rows"] + len(proof["erased"]) + proof["forced_duplicates"]
    for x in _JOINT_SEED:
        fixtures.integer("seed", x, 0, review.SIZE - 1)
    required = tuple(c.support for c in projection.cells) + tuple(
        sum(1 << x for x in group) for group in patterns.values())
    cases = make_cover(required + tuple(1 << x for x in _JOINT_SEED), projection.survey.cube.legal).cases
    _, effects, endings = _witnesses(directions, patterns, set(), set(cases))
    if len(cases) != lower:
        raise ValueError("minimum joint cover unproved")
    return dict(lower_bound=lower, count=len(cases), cases=cases, minimum_proved=True,
                proof=proof, effects=effects, endings=endings)
