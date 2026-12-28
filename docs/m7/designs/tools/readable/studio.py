"""Generate read-only Bronze Watch diagnostics for the Valley lab."""
from dataclasses import replace
from fractions import Fraction
from itertools import product
import json
from math import lcm
from pathlib import Path
import sys

if __package__:
    from . import blackout, owner, reference
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent.parent))
    from readable import blackout, owner, reference

DATA = Path(__file__).resolve().parent.parent / "valley" / "studio" / "bronze-data.js"
COLUMNS = ("u127 durationN durationD entryN entryD exitN exitD entrySlit exitSlit "
           "g0 g1 g2 nominalEntryN nominalEntryD nominalExitN nominalExitD "
           "nominalEntrySlit nominalExitSlit").split()
BASE = reference.CASE


def ratio(x):
    return [x.numerator, x.denominator]


def _slits(scene):
    return [[x, *p] for x, p in scene.slits]


def _room(name, scene):
    """These four rooms have only lateral motion. Keep exact times while
    selecting the limiting jambs, even if the two clear intervals miss.
    """
    panel = scene.board
    den = lcm(*((x-2000)*panel.vz for x, _ in scene.slits))
    tick = 127 * den
    plays = sorted(product((0, -1, 1), repeat=3), key=lambda g: sum(map(abs, g)))

    def interval(u, gear):
        low, high, entry, exit = 0, scene.horizon * tick, 0, 0
        for k, (x, slit) in enumerate(scene.slits, 1):
            d = x - 2000
            gap = 127 * (8000*(slit.z + gear[k]*slit.gz) - d*(panel.z + gear[0]*panel.gz))
            gap -= (8000-d)*(127*2000 + u)
            half = 127 * (8000*slit.hz - d*panel.hz)
            scale = den // (d*panel.vz)
            if (gap-half)*scale >= low:
                low, entry = (gap-half)*scale, k
            if (gap+half)*scale <= high:
                high, exit = (gap+half)*scale, k
        return high-low, low, high, entry, exit

    def edges(window):
        _, low, high, i, j = window
        return [*ratio(Fraction(low, tick)), *ratio(Fraction(high, tick)), i, j]

    poses = []
    for q in range(-127, 128):
        u = int(127 * (reference.eye(q, scene) - 2000))
        nominal = interval(u, plays[0])
        # Report a particularly simple worst witness. A play of zero can
        # stand in for a variable which cancels between the two bounds.
        best, play = min(((interval(u, g), g) for g in plays), key=lambda p: p[0][0])
        duration = Fraction(max(0, best[0]), tick)
        poses.append([u, *ratio(duration), *edges(best), *play, *edges(nominal)])
    fixed = scene._replace(board=panel._replace(gz=0),
                           slits=tuple((x, p._replace(gz=0)) for x, p in scene.slits))
    return dict(id=name, left=scene.left, right=scene.right, slits=_slits(scene), poses=poses,
                bands=list(map(list, blackout.guaranteed(scene))),
                nominal=list(map(list, blackout.guaranteed(fixed))))


def _shutter():
    scene = blackout.shutter()
    dark = ((30, 31),)
    gear = blackout.counterexample(scene, 0, dark)
    start, stop, _, _ = reference.span(scene, 0, gear)
    views = []
    for half in (155, 156):
        test = blackout.shutter(half)
        for play in (Fraction(-1), Fraction(-67, 1000), gear[0], Fraction(-66, 1000), Fraction(1)):
            window = reference.span(test, 0, (play, 0))
            stamp = (owner.intersect(window, 0, 30, test)
                     or owner.intersect(window, 31, test.horizon, test))
            views.append(dict(half=half, gear=ratio(play), entry=ratio(window[0]),
                              exit=ratio(window[1]), read=stamp is not None,
                              witness=None if stamp is None else list(map(ratio, stamp))))
    return dict(slits=_slits(scene), dark=[[30, 31]], q=0, gear=ratio(gear[0]),
                entry=int(start), exit=int(stop), samples=2001, repair=156, views=views,
                bands=list(map(list, blackout.guaranteed(scene, dark))),
                repaired=list(map(list, blackout.guaranteed(blackout.shutter(156), dark))))


def traces(key):
    """Return both directed histories, with no changed action packets."""
    worlds = []
    density = dict(smoke127=(64, 63, 0), smoke128=(64, 64, 0)).get(key, (0, 0, 0))
    smoke = owner.field.Effect(owner.field.SMOKE, tuple(zip(sorted(owner.SAMPLES), density)))
    off = dict(snuff=31, early=21, stair=31).get(key)
    for tide in (owner.rescue.WEST, owner.rescue.EAST):
        sign, relay = owner.opening(tide)
        run = replace(sign.runs[0], smoke=smoke)
        if off is not None:
            runs = (replace(run, end=off), replace(run, end=off+1, lamp_q16=0), run)
        else:
            runs = (run,)
        if key == "miss":
            relay = replace(relay, runs=(replace(relay.runs[0], attending=owner.SELA),))
        worlds.append((replace(sign, runs=runs), relay))
    return tuple(worlds), dict(stair=key == "stair", heard_at=2 if key == "late" else 1)


def _case(key, title, detail):
    worlds, args = traces(key)
    logs, plan = owner.replay(worlds, **args)
    if logs[0] != logs[1]:
        raise ValueError("tides do not share an exposure history")
    sign = worlds[0][0]
    smoke = [v for _, v in sign.runs[0].smoke.samples]
    dark = [[prior.end, run.end] for prior, run in zip(sign.runs, sign.runs[1:]) if not run.lamp_q16]
    receipts = []
    for bit, name in ((owner.KIT, "Kit"), (owner.SELA, "Sela"), (owner.OREN, "Oren")):
        if bit in logs[0]:
            q, begin, end = logs[0][bit]
            receipts.append(dict(name=name, q=q, start=ratio(begin), end=ratio(end)))
    return dict(id=key, title=title, detail=detail, q=47, gear=[0, 0, 0], smoke=smoke, dark=dark,
                readers=[entry["name"] for entry in receipts], receipts=receipts,
                guaranteed=plan["guaranteed"], reason=plan["reason"], orders=plan["orders"],
                stair=plan["stair"], heardAt=plan["heard_at"])


def summary():
    (x, near), far = BASE.slits
    rooms = [_room("watch", BASE), _room("rail92", BASE._replace(right=92)),
             _room("rail93", BASE._replace(right=93)),
             _room("half157", BASE._replace(slits=((x, near._replace(hz=157)), far)))]
    cases = [
        _case("clear", "Clear view", "Kit reads Ren’s sign and raises the same warning for both carriers."),
        _case("smoke127", "Smoke at 127", "Smoke in the first two cells adds up to 127. The sign remains visible."),
        _case("smoke128", "Smoke at 128", "One more unit in the middle cell blocks the sign."),
        _case("snuff", "Lamp goes out", "One dark tick splits Kit’s view into two glimpses. Neither lasts 12 ticks."),
        _case("early", "Earlier outage", "The lamp returns at tick 22. Kit has time for a fresh read."),
        _case("miss", "Oren misses it", "Sela sees Kit’s warning. Oren has no view of the raised board."),
        _case("late", "Late report", "Both carriers get the warning at beat 2. They committed at beat 1."),
        _case("stair", "High stair", "The lamp fails again. A permitted stair and Oren’s lighter load suffice."),
    ]
    return dict(schema="sapphire.bronze.v1", ticks=BASE.horizon, dwell=BASE.dwell,
                eye=[2000, 1650, 2000], board=[10000, *BASE.board], radius=180, reach=380,
                columns=list(COLUMNS), rooms=rooms, cases=cases, shutter=_shutter())


def javascript(record):
    text = json.dumps(record, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    return ("// Generated by readable/studio.py --write. Offline authoring only.\n"
            "window.sapphireBronze = " + text.replace("],[", "],\n[") + ";\n")


if __name__ == "__main__":
    if sys.argv[1:] == ["--write"]:
        DATA.write_bytes(javascript(summary()).encode("utf-8"))
    elif not sys.argv[1:]:
        print(json.dumps(summary(), ensure_ascii=False, separators=(",", ":")))
    else:
        raise SystemExit("expected --write or no arguments")
