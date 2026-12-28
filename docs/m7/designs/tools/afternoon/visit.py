#!/usr/bin/env python3
"""An afternoon of your own. Offline authoring test with a late change of plan."""
import argparse
from dataclasses import dataclass
from functools import lru_cache
import json
from pathlib import Path
import sys

if __package__:
    from . import day, signals
else:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from afternoon import day, signals


BITS = len(day.NAMES)
SIZE = 1 << BITS


def pop(mask):
    return bin(mask).count("1")


def subsets(mask):
    """All submasks as a 32-bit truth table, including the empty request."""
    return sum(1 << wanted for wanted in range(SIZE) if wanted & mask == wanted)


def names(mask):
    return [name for i, name in enumerate(day.NAMES) if mask >> i & 1]


@dataclass(frozen=True)
class Value:
    accepted: int
    width: int

    def maxima(self):
        return tuple(m for m in range(SIZE) if self.accepted >> m & 1
                     and not any(self.accepted >> (m | (1 << i)) & 1
                                 for i in range(BITS) if not m >> i & 1))

    def summary(self):
        return dict(menu_after_receipts=self.width, promises=[names(m) for m in self.maxima()])


def lost(prior, trial):
    """Smallest previously offerable set with no single supporting policy now."""
    missing = prior.accepted & ~trial.accepted
    return min((m for m in range(SIZE) if missing >> m & 1), key=lambda m: (pop(m), m), default=None)


class Program:
    """Finite DAG of promises. P selects one plan, A covers every observation."""
    def __init__(self):
        self.nodes = {}
        self.values = {}

    def add(self, op, *children):
        if op == "E" and len(children) == 1:
            m = day.integer("choice", children[0], 0, SIZE - 1)
            value = Value(subsets(m), pop(m))
        elif op == "X" and not children:
            value = Value(0, -1)
        elif op in ("P", "A") and children:
            if any(type(i) is not int or i not in self.values for i in children):
                raise ValueError("forward edge")
            children = tuple(sorted(set(children)))
            v = self.values[children[0]]
            bits, n = v.accepted, v.width
            for index in children[1:]:
                w = self.values[index]
                if op == "P":
                    bits, n = bits | w.accepted, max(n, w.width)
                else:
                    bits, n = bits & w.accepted, min(n, w.width)
            value = Value(bits, n)
        else:
            raise ValueError("unknown decision or empty branch")
        i = self.nodes.setdefault((op, *children), len(self.nodes) + 1)
        self.values[i] = value
        return i

    def cases(self):
        lines = [f"m7-menu 1 {BITS} {len(self.nodes)}"]
        lines.extend(" ".join(map(str, node)) for node in self.nodes)
        return ("\n".join(lines) + "\n").encode("ascii")

    def expected(self):
        result = []
        for i, value in self.values.items():
            masks = value.maxima()
            result.append(" ".join(map(str, (i, value.width, len(masks), *masks))))
        return ("\n".join(result) + "\n").encode("ascii")


def observe(what):
    """Only these public crossing facts may condition packing."""
    if what == "none" or what == "late":
        return lambda row: None
    if what == "early":
        return day.Landing.light
    if type(what) is int:
        day.integer("glance", what, 0, 2400)
        return lambda row: row.lamps(what)
    raise ValueError("public signal")


@lru_cache(maxsize=256)
def partition(what, grace):
    """Possible later stocks conditional on one public reading.

    Within a cell only the observed stock at the square can affect later
    actions. Multiplicities matter for explanation, never for guarantees.
    """
    read = observe(what)
    groups = {}
    for row in signals.landings():
        groups.setdefault(read(row), set()).add(row.stock(grace))
    return tuple(sorted({tuple(sorted(stocks)) for stocks in groups.values()}))


@lru_cache(maxsize=64)
def circuit(step_free, close):
    allowed = day.choices(day.routes(step_free, close))
    path = day.PATHS if step_free else day.PATHS + (day.STAIR,)
    rest = day.distance(path, "square", "garden")
    return allowed, rest is not None and 7 + day.FOLD + rest + day.REST <= close


def compile_visit(program, *, what="none", slots=2, grace=0, order=None,
                  step_free=False, close=day.CLOSE):
    """Compile only after validating a complete, nonempty original scenario.

    Decisions run from the root in the reverse of the construction order.
    P(order) -> A(noon receipt, public sign) -> P(pack) -> A(stock) -> E.
    The pack is fixed on each receipt/sign class BEFORE resolving stock.
    """
    day.flag("step free", step_free)
    day.integer("garden closes", close, 0, 1440)
    day.integer("setup grace", grace, 0, 648)
    observe(what)
    bags = signals.packs(slots)
    orders = (False, True) if order is None else (day.flag("order", order),)
    allowed, quiet = circuit(step_free, close)
    if not quiet:
        return program.add("X")
    cells = partition(what, grace)
    offers = []
    choices = []
    for buy in orders:
        branches = []
        for earlier in (0, 2):
            receipt = day.market()[int(buy) + earlier]
            # After the market, receipt and sign are public to the visitor.
            # Supply cases and the other buyer's order vary independently.
            for stocks in cells:
                offers.clear()
                for pack in bags:
                    leaves = [program.add("E", (pack | receipt.options() | stock) & allowed)
                              for stock in stocks]
                    offers.append(program.add("A", *leaves))
                branches.append(program.add("P", *offers))
        choices.append(program.add("A", *branches))
    return program.add("P", *choices)


def evaluate(**options):
    game = Program()
    return game.values[compile_visit(game, **options)]


def answer():
    cases = {"ordinary": {}, "early_flag": dict(what="early"), "after_packing": dict(what="late"),
             "longer_setup": dict(grace=84), "ordered": dict(order=True),
             "step_free": dict(step_free=True), "step_free_flag": dict(step_free=True, what="early"),
             "glance_before": dict(slots=1, what=1752), "glance_after": dict(slots=1, what=1753)}
    return dict(visit={name: evaluate(**kw).summary() for name, kw in cases.items()},
                town=signals.report())


def corpus():
    """All distinct observable partitions over this town's four stop lights.

    Between two stops every lamp is constant. Keep one representative of
    each distinct answer family for the unextended deadlines. Also include
    both sides of the earliest useful sail extension with a blind rack.
    """
    program = Program()
    program.add("P", program.add("X"), program.add("E", 0))
    ticks = {0} | {t for row in signals.landings() for t in row.stop}
    examples = {}
    for t in sorted(ticks):
        examples.setdefault(partition(t, 0), t)
    modes = [(w, 0) for w in (*examples.values(), "none", "early", "late")]
    modes.extend([("none", 83), ("none", 84)])
    for mode, grace in modes:
        for slots in range(4):
            for close in (33, 61, 62, 63, 69, 71, 75):
                for step_free in (False, True):
                    compile_visit(program, what=mode, slots=slots, grace=grace,
                                  step_free=step_free, close=close)
    return program


def main():
    cmd = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    out = cmd.add_mutually_exclusive_group()
    out.add_argument("--cases", action="store_true", help="native test program")
    out.add_argument("--check", action="store_true", help="reproduce and compare the Studio export")
    out.add_argument("--write", action="store_true", help="refresh day.js from both owner replays")
    run = cmd.parse_args()
    if run.cases:
        sys.stdout.buffer.write(corpus().cases())
    elif run.write:
        day.DATA.write_bytes(day.script())
    elif run.check:
        if day.script() != day.DATA.read_bytes():
            cmd.exit(1, "Afternoon data differs from the owner replays.\n")
        print("Verified four market receipts and 854 crossing policies with five routes.")
    else:
        print(json.dumps(answer(), indent=2))


if __name__ == "__main__":
    main()
