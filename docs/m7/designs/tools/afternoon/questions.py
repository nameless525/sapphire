"""Optimal yes/no questions for the four-ticket awl bulletin.

Use the whole tree as a fixed list of scheduled observations. Alternatively
probe the stored answers on one path if the clerk can inspect history. This
permission is specific to the second cost model. Neither model has arbitrary
event timers or is allowed to inspect the actual hold.
"""
from . import day, holds


def tree(limit, *, earliest=False):
    """Minimize checks by the cart seal or, with earliest=True, by the
    first certain reporting tick. Nodes hold (question, if yes, if no).
    A True leaf means the awl missed setup.
    """
    day.integer("receipt delay", limit, 0, 545)
    day.flag("earliest", earliest)
    deadline = holds.cutoff(limit) if earliest else 2340
    if earliest and limit <= 504:
        fourth = ((4, deadline), False, True)
        if limit <= 294:
            return (2, max(180 + limit, 2*limit - 72)), fourth, ((1, deadline), True, False)
        if limit <= 378:
            return (4, deadline), False, ((1, 516 + limit), True, ((2, 180 + limit), True, False))
        return (2, 180 + limit), fourth, ((1, 516 + limit), ((4, 980), False, True), False)

    if limit <= 228:
        return (4, 1020), False, True
    if limit <= 281:
        return (1, 767), True, ((4, 792 + limit), False, True)

    boundaries = [(1, 1104)]
    # These leaves are indexed by the adjacent NO,YES answers located
    # during binary search. They never require globally monotone answers.
    leaves = [((4, 980), False, True), ((4, 1272), False, True)]
    # A timely 4 may still be silent at the earliest deadline. A late
    # opening after 2 always reports 2 by 180 + limit.
    tail = earliest and limit < 528
    for a in range(1189 - limit, 709, 1092 - 2 * limit):
        if a > 180 + limit:
            tail = True
            break
        boundaries.append((1, a + 587))
        leaves.append(((4, min(deadline, a + 1175 - limit)), False, True))
    if tail:
        boundaries.append((2, 180 + limit))
        leaves.append(False)

    def build(lo, hi):
        if lo == hi:
            return leaves[lo]
        # Lower midpoint. Exclude early late rows with a ticket-1 NO
        # before treating the tail ticket-2 NO as a normal result.
        mid = (lo + hi - 1) // 2
        return boundaries[mid], build(lo, mid), build(mid + 1, hi)

    return build(0, len(boundaries))


def metrics(node):
    if type(node) is bool:
        return (), 0
    test, yes, no = node
    left, a = metrics(yes)
    right, b = metrics(no)
    return (test, *left, *right), 1 + max(a, b)


def bulletin(limit, ask, *, earliest=False):
    """The argument must answer only the requested ticket and cutoff."""
    node = tree(limit, earliest=earliest)
    while type(node) is not bool:
        test, yes, no = node
        node = yes if day.flag("test answer", ask(*test)) else no
    return node
