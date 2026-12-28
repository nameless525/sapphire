"""A complete finite Studio catalogue for Two minutes by the kettle.

Only a producer may read these combinations. Each field belongs to a
different decision, circumstance or actor. The player owns just one order.
"""
from dataclasses import replace
from functools import lru_cache

from . import regulars as r
from .fixtures import integer

# Index zero means the ordinary opening. Set a bit to make that change.
EDITS = {
    "seconds": 3841, "mist": True, "freight_due": True, "fuel": 0,
    "teach": False, "study": False, "fit": False, "shutter": True,
    "offer": False, "cleared": False, "elsewhere": True, "returns": False,
    "speak": False, "buy": False, "player_order": False,
}
NAMES = tuple(EDITS)
SIZE = 1 << len(NAMES)
CLOSE = r.at(7, r.MARKET)


def opening(index):
    integer("kettle variant", index, 0, SIZE-1)
    return r.Trial(**{name: EDITS[name] for i, name in enumerate(NAMES) if index & (1 << i)})


def _next(cut, day, hour, reference):
    through = r.at(day, hour)
    return r.advance(cut, through, confirmed=through, reference=reference)


@lru_cache(maxsize=4)
def _prefix(seconds, mist):
    """Only dwell affects the first 3,598 watches. Only mist also enters by day five.

    Compare the scalar prehistory and the guarded jump, then validate the
    eventual use of each prefix against a fresh uninterrupted seven days.
    """
    t = r.at(1, 0)
    case = r.Trial(seconds=seconds, mist=mist)
    cut = r.advance(r.start(case), t, confirmed=t, reference=True)
    if cut != r.advance(r.start(case), t, confirmed=t):
        raise ValueError("wrong prehistory")
    quay = sketch = ""
    for d in range(1, 6):
        cut = _next(cut, d, r.MARKET, True)
        if cut.lise or cut.yuni or cut.booking or cut.guild.lessons or cut.served:
            raise ValueError("a cue now falls before the split")
        quay += cut.kettle[-1]
        sketch += cut.sketch[-1]
    return cut, quay, sketch


def observe(index):
    case = opening(index)
    prefix, quay, sketch = _prefix(case.seconds, case.mist)
    cut = replace(prefix, case=case)
    lesson = _next(cut, 6, r.MORNING, True)
    bench = _next(lesson, 6, r.BENCH, True)
    offered = _next(bench, 7, r.MORNING, True)
    served = _next(offered, 7, r.BENCH, True)
    end = _next(served, 7, r.MARKET, True)
    # Independently issue every variant. No prefix or stored menu is
    # authority. Compare every owner field, including the private ones.
    if end != r.advance(r.start(case), CLOSE, confirmed=CLOSE):
        raise ValueError(f"unverified regulars variant {index}")
    player, yuni = end.view("Player"), end.view("Yuni")
    return dict(quay=quay+bench.kettle[-1]+end.kettle[-1],
                sketch=sketch+bench.sketch[-1]+end.sketch[-1],
                lise=end.lise, yuni=end.yuni, lesson=bool(lesson.booking),
                trained=bool(bench.guild.trained_on[0]), relief=bool(offered.booking),
                missing=end.missed_shift, late=end.served, together=end.together,
                invite=bool(served.aside(("Kit",), support=True, willing=True)),
                charcoal=end.fuel, ochre=yuni["ochre"], wages=yuni["coins"],
                slots=list(end.slots), player=player)


def compact(rows):
    """Intern an ordered decision diagram by exact equality, never similarity.

    Negative references encode leaves in order of first occurrence. Internal
    nodes have smaller child addresses. Equal branches disappear. No unseen
    state is rounded or represented by a nearest or most likely ending.
    """
    if len(rows) != SIZE:
        raise ValueError("missing regulars cases")
    table = {}

    def branch(level, prefix):
        if level == len(NAMES):
            return -1 - rows[prefix]
        a = branch(level+1, prefix)
        b = branch(level+1, prefix | (1 << level))
        if a == b:
            return a
        return table.setdefault((level, a, b), len(table))

    root = branch(0, 0)
    return root, list(table)


def expand(book, index):
    integer("kettle variant", index, 0, SIZE-1)
    ref = book["root"]
    while ref >= 0:
        axis, keep, change = book["nodes"][ref]
        ref = change if index & (1 << axis) else keep
    return book["outcomes"][-1-ref]


def build(table):
    rows = [table.add(observe(i)) for i in range(SIZE)]
    root, nodes = compact(rows)
    windows = []
    for index in (0, 1):
        trial = opening(index)
        windows.append([trial.quay(r.at(d, 0), r.MORNING) for d in range(1, 8)])
    result = dict(axes=list(NAMES), root=root, nodes=nodes, outcomes=table.rows, spans=windows)
    if any(expand(result, i) != table.rows[j] for i, j in enumerate(rows)):
        raise ValueError("lost a regulars variant")
    return result
