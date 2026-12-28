"""Join five prepared FD1 openings to the existing two-tide Bronze Watch replay."""
import argparse
from dataclasses import replace
from itertools import chain
from pathlib import Path
from struct import Struct
import subprocess
import sys

if __package__ and "." in __package__:
    from ..readable import owner
    from .forecast import leak
else:
    if not __package__:
        sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from readable import owner
    from field_transport.forecast import leak


def worlds(planes, **options):
    """The survey uses ticks 0..59 and the relay uses ticks 60..119.

    Realm slot zero, channel pair zero. Folds at 0/32/64/96 become
    readable at the following openings. Use the same inputs on both tides.
    """
    history = tuple(planes)
    if len(history) != 5 or any(len(p) != 1024 for p in history):
        raise ValueError("five complete field planes required")

    def join(signal, base, runs):
        initial, = signal.runs
        records = []
        for generation, end in runs:
            samples = tuple(((7, i), history[generation][i]) for i in range(base, base+3))
            for _, q in samples:
                if type(q) is not int or not -127 <= q <= 127:
                    raise ValueError("noncanonical field sample")
            smoke = owner.field.Effect(owner.field.SMOKE, samples)
            records.append(replace(initial, end=end, smoke=smoke))
        return replace(signal, runs=tuple(records))

    def tide(weak):
        sign, relay = owner.opening(weak, **options)
        return (join(sign, 0, ((0, 1), (1, 33), (2, 60))),
                join(relay, 32, ((2, 5), (3, 37), (4, 60))))

    return tuple(tide(w) for w in (owner.rescue.WEST, owner.rescue.EAST))


def frames(binary, cases):
    """Run an already built, trusted main.rs. Return every full plane including the opening."""
    plane, wind = Struct("<1024b"), Struct("<512b")
    data = bytearray()
    headers = []
    for initial, winds in cases:
        first = tuple(initial)
        visits = tuple(winds)
        if not 1 <= len(visits) <= 255:
            raise ValueError("visit count")
        data.append(len(visits))
        data += plane.pack(*first)
        for visit in visits:
            if len(visit) != 256 or any(len(v) != 2 for v in visit):
                raise ValueError("16x16 wind pairs required")
            data += wind.pack(*chain.from_iterable(visit))
        headers.append((tuple(max(-127, v) for v in first), len(visits)))
    raw = subprocess.run([str(binary), "--cases"], input=data, stdout=subprocess.PIPE,
                         check=True, timeout=30).stdout
    if len(raw) != plane.size * sum(n for _, n in headers):
        raise ValueError("wrong output length")
    stream = plane.iter_unpack(raw)
    return [(first,) + tuple(next(stream) for _ in range(n)) for first, n in headers]


def step(plane, wind):
    """Move integer packets once from each nontrivial donor. Retain the rest."""
    result = list(plane)

    def velocity(x, y, axis):
        return max(-127, wind[(y//2)*16 + x//2][axis])

    for cell, value in enumerate(plane):
        amount = abs(value)
        if amount < 2:
            continue
        y, x = divmod(cell, 32)
        requests = {}
        for dx, dy in ((1, 0), (0, 1), (-1, 0), (0, -1)):
            a, b = (x+dx) % 32, (y+dy) % 32
            axis = abs(dy)
            mean = (velocity(x, y, axis) + velocity(a, b, axis))//2
            speed = min(64, max(0, mean*(dx+dy)))
            requests[32*b+a] = amount * speed // 128
        total = sum(requests.values())
        sign = 1 if value > 0 else -1
        for dest, units in requests.items():
            grant = units*amount//total if total > amount else units
            packet = sign * min(grant, (127-sign*plane[dest])//4)
            result[cell] -= packet
            result[dest] += packet
    return tuple(result)


def trace(plane, winds):
    history = [tuple(max(-127, q) for q in plane)]
    for wind in winds:
        history.append(step(history[-1], wind))
    return tuple(history)


def seed(smoke):
    values = [0]*1024
    values[0], values[2], values[32] = 127, smoke, 124
    return values


def replay(raw, *, suppression=0, flow=(64, 64), lean=47, stair=False, binary=None):
    """One extra vent beside the survey, constant wind, nominal gear play."""
    if len(flow) != 2 or any(type(v) is not int or abs(v) > 64 for v in flow):
        raise ValueError("two signed Q7 wind components in -64..64 required")
    opening = seed(leak(raw, suppression))
    case = (opening, ((tuple(flow),)*256,)*4)
    history = trace(*case) if binary is None else frames(binary, [case])[0]
    logs, plan = owner.replay(worlds(history, lean=lean), stair=stair)
    return history, logs, plan


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Can Kit warn both carriers before they choose a ramp?")
    parser.add_argument("raw", type=int, help="third vent release, 0..127")
    parser.add_argument("--suppress", type=int, default=0, help="third vent suppression, 0..95 percent")
    parser.add_argument("--lean", type=int, default=47, help="Kit's held command, -127..127")
    parser.add_argument("--wind", type=int, nargs=2, default=(64, 64), metavar=("EAST", "SOUTH"),
                        help="Q7 components, -64..64")
    parser.add_argument("--stair", action="store_true", help="allow the high stair with a lighter load")
    parser.add_argument("--native", type=Path, help="trusted field_transport/main.rs build")
    args = parser.parse_args()
    try:
        history, logs, plan = replay(args.raw, suppression=args.suppress, flow=args.wind,
                                     lean=args.lean, stair=args.stair, binary=args.native)
    except ValueError as e:
        parser.error(str(e))
    print(f"Third vent releases {history[0][2]} after {args.suppress}% suppression. Dose 128 blocks.")
    print("Opening   Survey   Relay")
    for tick, plane in zip((0, 1, 33, 65, 97), history):
        print(f"{tick:>7}   {sum(plane[:3]):>6}   {sum(plane[32:35]):>5}")
    for bit, name in ((owner.KIT, "Kit"), (owner.SELA, "Sela"), (owner.OREN, "Oren")):
        signal = "sign" if bit == owner.KIT else "relay"
        if all(bit in log for log in logs):
            print(f"{name} read the {signal} on both tides.")
        else:
            print(f"{name} has no confirmed reading of the {signal} across both tides.")
    print(plan["reason"])
    for order in plan["orders"]:
        condition = f'If {order["observed"]} is weak' if order["observed"] else "Without a shared warning"
        print(f'{condition}, Sela takes {order["Sela"]} and Oren takes {order["Oren"]}.')
