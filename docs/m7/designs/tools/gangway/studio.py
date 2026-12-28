"""Export and verify the four-traveler Studio replay using the independent game.

From the workspace root, use python3 -ISB designs/tools/gangway/studio.py
--check, optionally adding --native PATH_TO_GATE for a Rust differential.
--write refreshes the committed file after verification.
"""
import argparse
from itertools import chain, permutations
import json
from pathlib import Path
import sys

if __package__:
    from . import oracle
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import oracle


TARGET = Path(__file__).resolve().parents[1] / "valley/studio/gangway-data.js"
QUEUES = oracle.FOUR
C = 528
PEOPLE = {ticket: (n, j, release, due, lag)
          for n, line in enumerate(QUEUES)
          for j, (ticket, release, due, lag) in enumerate(line)}


def continuation(order):
    """Lower bounds after the adversary requests at the first start + 1.

    Taking each MAX as equality is most favorable to the gate. Delaying
    any launch cannot improve a later bound. Stop at the first deadline
    violation, since there is no corresponding crossing to animate.
    """
    starts = []
    for i, ticket in enumerate(order):
        side, _, ready, due, lag = PEOPLE[ticket]
        if i == 0:
            at = ready
        elif i == 1:
            at = max(ready, starts[0] + oracle.CLEAR + C + 1)
        else:
            same = side == PEOPLE[order[i-1]][0]
            at = max(ready, starts[-1] + (oracle.H + lag if same else oracle.CLEAR))
        starts.append(at)
        if at > due:
            return starts
    raise ValueError("adversary no longer defeats this ordering")


def attacks():
    """Find the exact guarantee for every fixed merge, allowing retiming."""
    for word in sorted(set(permutations("AABB"))):
        lines = {key: iter(line) for key, line in zip("AB", QUEUES)}
        order = [next(lines[key])[0] for key in word]
        ok, bad = 0, C + 1
        # Fixed orders inherit the adaptive upper bound. Reduction of
        # the maximum closure duration can never invalidate a policy.
        while ok + 1 < bad:
            duration = (ok + bad) // 2
            if oracle.ticks(QUEUES, 1, duration, word)[1, 0, 0][0] & 1:
                ok = duration
            else:
                bad = duration
        if not ok and not oracle.ticks(QUEUES, 0, C, word)[0, 0, 0][0] & 1:
            ok = None
        yield dict(order=order, limit=ok, earliest=continuation(order))


def project(native=None):
    """Record every valid request tick, including the last possible tie."""
    cases, traces = [], []

    def case(duration):
        rows = oracle.ticks(QUEUES, 1, duration)
        args = oracle.wire(chain(map(len, QUEUES), (1, duration),
                                 chain.from_iterable(chain(*QUEUES))))
        cases.append((args, oracle.wire(oracle.latest(QUEUES, 1, rows))))
        return args, rows

    fail, impossible = case(C+1)
    args, rows = case(C)
    if impossible[1, 0, 0][0] & 1 or not rows[1, 0, 0][0] & 1:
        raise ValueError("expected a tight boundary")
    traces.append((fail + " 0", "DENY"))

    def play(requests):
        path = oracle.policy(QUEUES, 1, C, rows, requests)
        command = args + " " + oracle.wire((len(requests), *requests))
        traces.append((command, oracle.wire(chain(*path[0]))))
        return path

    plain, _ = play(())
    runs = []
    for t in range(plain[-1][1] + 1):
        launches, ((begin, end),) = play((t,))
        prefix = [(ticket, at) for ticket, at in plain if at < t]
        if ([(ticket, at) for ticket, at in launches if at < end] != prefix
                or begin != max([t] + [at + oracle.CLEAR for _, at in prefix])
                or end != begin + C or set(dict(launches)) != set(PEOPLE)):
            raise ValueError("inconsistent replay at tick %d" % t)
        # Merge only adjacent, byte-identical hold and launch outcomes.
        if runs and runs[-1]["begin"] == begin and runs[-1]["launches"] == launches:
            runs[-1]["through"] = t
        else:
            runs.append(dict(through=t, begin=begin, launches=launches))
    if play((plain[-1][1]+1,)) != (plain, []):
        raise ValueError("request accepted after final launch")
    if native:
        oracle.check(native, "--oracle", cases)
        oracle.check(native, "--trace", traces)
    # Convert the owner's launch-to-rest rule to per-ticket offsets. CLEAR
    # is earlier than rest for the first traveler of each queue.
    travel = {}
    for ticket, (side, j, *_) in PEOPLE.items():
        distance = 12 + len(QUEUES[side]) - j
        ticks = (distance + 1) * oracle.H // 2
        if not oracle.launched(ticks-1, distance) < distance == oracle.launched(ticks, distance):
            raise ValueError("arrival offset")
        travel[ticket] = ticks
    return dict(queues=QUEUES, hz=60, clear=oracle.CLEAR, duration=C, step=oracle.H,
                travel=travel, plain=plain, runs=runs, attacks=list(attacks()))


def render(data):
    body = json.dumps(data, separators=(",", ":"), allow_nan=False)
    return ("// Generated by tools/gangway/studio.py. Studio preview only.\n"
            "const sapphireGangwayData = " + body + ";\n").encode("ascii")


def check(native=None, write=False):
    data = project(native)
    out = render(data)
    if write:
        TARGET.write_bytes(out)
    if TARGET.read_bytes() != out:
        raise ValueError("gangway-data.js differs from the oracle")
    return dict(requests=data["runs"][-1]["through"] + 1, orders=len(data["attacks"]),
                native=bool(native))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--check", action="store_true", help="verify the export (default)")
    action.add_argument("--write", action="store_true", help="refresh the export")
    parser.add_argument("--native", metavar="GATE", help="also match the native Rust gate")
    options = parser.parse_args()
    print(check(options.native, options.write))
