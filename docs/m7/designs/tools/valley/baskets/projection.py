"""Studio-only joint observations. Materialize all answers before display."""
from collections import Counter

from .capacity import comparison
from .practice import PAIR, Policy, Runner
from .proof import certify
from .perishable import study

NAMES = {str(i): name for i, name in enumerate(
    ("Ona", "Len", "Pia", "Eli", "Mar", "Tom", "Devi", "Fenn", "Lea",
     "Noor", "Hana", "Ravi", "Ira", "Joss", "Ada"), 1)}

CASES = (
    ("default", "The ordinary agreement", Policy()),
    ("cost3", "A three-coin outside option", Policy(berth=3)),
    ("cost3fixed", "Three coins and no amendment", Policy(berth=3, remedy=False)),
    ("cost4", "A four-coin outside option", Policy(berth=4)),
    ("cost4fixed", "Four coins and no amendment", Policy(berth=4, remedy=False)),
    ("opposed", "The grower votes against", Policy(vote="no")),
    ("silent", "The grower stays silent", Policy(vote="silent")),
    ("leave", "Len moves to the Foundry", Policy(job=3)),
    ("edge", "Len leaves a visible seam", Policy(job=3, release=True)),
    ("revoke", "Access ends before the test", Policy(job=3, release=True, revoke=26)),
    ("varied", "Pia tests both folds", Policy(job=3, varied=True)),
    ("material", "The other soak works", Policy(job=3, varied=True, target=0)),
    ("extra", "The grower orders a second blank", Policy(job=3, extra=True)),
)


def _opportunities(row):
    notes = []
    if row.bench == "teach":
        notes.append(f"{NAMES[str(row.assay.maker)]} gets a practical lesson at the press.")
    elif row.bench == "study":
        result = "passes" if row.assay.passed else "fails"
        notes.append(f"The two-coin trial {result} the load test.")
    elif row.bench == "repair":
        notes.append("The fitter uses the appointment to service the press.")
    if row.moved:
        notes.append(f"{NAMES[str(row.moved)]} takes the Foundry shift.")
    if row.freight == "sold":
        notes.append("The skipper takes four coins for other cargo.")
    elif row.freight == "overflow":
        notes.append("A neighbor can use the returned basket at home.")
    if row.missed:
        notes.append("The second crate stays at the orchard for a local meal.")
    elif row.shipped == 2:
        notes.append("The Foundry cook earns a second coin for the extra meal.")
    elif row.demand == 1:
        notes.append("The orchard keeps one crate for its own table.")
    elif not row.fruit and row.blanks:
        notes.append("The cutter is paid. Both blanks sit unused after fruit set fails.")
    elif not row.demand:
        notes.append("The bank goes another bloom without treatment.")
    return notes


def _frames(rows):
    earned = Counter()
    for r in rows:
        wages = Counter()
        for _, recipient, coins, _ in r.payments:
            if recipient != "held":
                wages[recipient] += coins
        earned.update(wages)
        yield dict(turn=r.turn, opening=list(r.opening), hooks=list(r.hooks), used=r.used,
                   places=r.places, demand=r.demand, shipped=r.shipped, local=r.fruit - r.shipped,
                   bench=r.bench, teeth=r.teeth, k=r.pact.proposed if r.pact else 0,
                   debt=r.duty.owed if r.duty else 0, keeper=r.keeper, successor=r.successor,
                   learner=r.assay.maker if r.assay else None, moved=r.moved,
                   blanks=r.blanks, moths=sum(r.habitat.lanes[1]),
                   wages=dict(wages), earned=dict(earned), opportunities=_opportunities(r),
                   **{"return": r.freight})


def _case(key, name, policy):
    rows = Runner(policy).advance()
    misses = [r.turn for r in rows if r.missed]
    trials = [[r.turn, r.assay.fold, r.assay.soak, r.assay.passed]
              for r in rows if r.bench == "study"]
    dates = [r.turn for r in rows if r.keeper != r.successor]
    amendments = [[r.turn, r.pact.proposed] for r in rows if r.motion and r.motion == r.pact]
    lost = next((r.turn for r in rows if r.blanks and not r.fruit), None)
    count = Counter(r.bench for r in rows)
    interesting = {1, len(rows), lost, *misses[:3], *dates[:3]}
    interesting.update(r.turn for r in rows if r.motion or r.bench == "study")
    events = [f for f in _frames(rows) if f["turn"] in interesting]
    return dict(id=key, name=name, turns=lost or len(rows), misses=len(misses),
                first=misses[0] if misses else None, lost=lost, taught=count["teach"],
                repairs=count["repair"], pressed=count["press"], dates=dates,
                moves=sum(r.moved is not None for r in rows), amendments=amendments,
                trials=trials, events=events)


def _proof(k, window):
    result = dict(k=k, window=window)
    for hooks, tag in ((2, "firstTwo"), (3, "firstThree"), (4, "firstFour")):
        c = certify(k, window, 2, hooks)
        result[tag] = c.failure.turn if c.failure else None
    result.update(states=c.states, edges=c.edges, opening=c.opening, hooks=c.hooks)
    return result


def _bookings():
    return (Runner(Policy(rack=3), PAIR).advance(56),
            Runner(Policy(rack=4), PAIR).advance(56),
            Runner(Policy(rack=4, after_spill=True), PAIR).advance(56))


def stock():
    return comparison(*_bookings())


def studio():
    three, four, later = _bookings()
    return dict(names=dict(NAMES), stock=comparison(three, four, later), shelf=study(),
                three=list(_frames(three)), four=list(_frames(four)), later=list(_frames(later)),
                proof=[_proof(k, w) for k in (1, 8, 9, 10, 128) for w in (0, *range(2, 25))],
                cases=[_case(*case) for case in CASES])
