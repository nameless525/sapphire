"""Scalar ordering fixtures for D8, D25, D28 and D42. No native simulation."""

from fractions import Fraction
from itertools import permutations
import json
from pathlib import Path
import re
import unittest


def design(n):
    root = Path(__file__).resolve().parents[1] / "subsystems"
    return next(root.glob(f"*/m7-d{n}-*.md")).read_text(encoding="utf-8")


def restore(state):
    return json.loads(json.dumps(state))


def opening(state, carry):
    if not carry:
        return
    for key, generation in state["withdrawals"]:
        if state["ground"] == [key, generation]:
            state.update(ground=None, jump_buffer=False)
        state["blocked"].append([key, generation])
    state["withdrawals"].clear()
    # Deep liquid. Resolve the opening mode before the simultaneous press group.
    if not state["ground"] and state["mode"] == "Prone":
        state["mode"] = "Swimming"
    if state["mode"] == "Swimming":
        if "jump" in state["presses"] and state["ledge"]:
            state["mode"] = "Climbing"
        elif "dodge" in state["presses"]:
            state["mode"] = "Diving"
    state["consumed"] += len(state["presses"])
    state["presses"].clear()


class EpochTests(unittest.TestCase):
    def test_loss_before_presses(self):
        for ledge in (True, False):
            state = dict(ground=[34, 8], withdrawals=[[34, 8]], blocked=[],
                         mode="Prone", jump_buffer=True, ledge=ledge, consumed=0,
                         presses=["jump", "dodge"])
            saved = restore(state)
            opening(state, False)
            self.assertEqual(saved, state)
            state = restore(state)
            opening(state, True)
            self.assertEqual(state["mode"], "Climbing" if ledge else "Diving")
            self.assertEqual((state["ground"], state["jump_buffer"]), (None, False))
            self.assertEqual((state["blocked"], state["consumed"]), ([[34, 8]], 2))
            again = restore(state)
            opening(again, True)
            self.assertEqual(again, state)

    def test_changed_wheel_and_impulse_union(self):
        city = design(8)
        inner, outer = map(int, re.search(
            r"3 traffic rings .*?<(\d+) / \d+–(\d+) / >", city).groups())
        radii = (10, 25, 50)
        rings = [0 if r < inner else 1 if r <= outer else 2 for r in radii]
        self.assertEqual(rings, [0, 1, 2])

        # One lane per car. Coordinates are centimetres. Sweep until the first
        # unsupported wheel footprint or the first actor contact, whichever comes first.
        actors = (40, 30, 70)
        original = (50, 50, 50)
        impulse = (0, 0, 50)
        final = tuple(a + b for a, b in zip(original, impulse))
        leases = {i for i, x in enumerate(actors) if x <= max(original[i], final[i])}
        self.assertEqual(leases, {0, 1, 2})

        def contact_order(speeds, road_end):
            return sorted((Fraction(x, speeds[i]), i) for i, x in enumerate(actors)
                          if x <= min(road_end[i], speeds[i]))

        trial = contact_order(original, [120] * 3)
        self.assertEqual([i for _, i in trial], [1, 0])
        # M2 inserts a raised support. HI8 removes the road starting at x=21
        # in the shadow lane. A 10 cm footprint reaches that edge at x=11.
        roads = [[(120, 0)], [(120, 0)], [(120, 0)]]
        epoch, flat, cache = 0, set(range(3)), {}

        def wheel(i, x):
            key = i, x
            if key not in cache:
                height = max((h for end, h in roads[i] if x + 10 < end), default=None)
                cache[key] = epoch, height
            return cache[key]

        def commit(i, surfaces):
            nonlocal epoch
            epoch += 1
            roads[i] = surfaces
            flat.discard(i)
            for key in list(cache):
                if key[0] == i:
                    del cache[key]

        self.assertEqual([wheel(i, 30) for i in rings], [(0, 0)] * 3)
        commit(0, [(120, 0), (80, 5)])
        self.assertEqual(wheel(0, 30), (1, 5))
        commit(1, [(21, 0)])
        self.assertEqual(flat, {2})
        self.assertEqual(wheel(1, 30), (2, None))
        ends = [max(x for x in range(101) if wheel(i, x)[1] is not None) for i in rings]
        self.assertEqual(ends, [100, 10, 100])
        installed = contact_order(final, ends)
        self.assertEqual(installed, [(Fraction(7, 10), 2), (Fraction(4, 5), 0)])
        self.assertEqual([i for _, i in installed if rings[i] != 0], [2])
        # A callback retires the raised support before the first controller probe.
        commit(0, [(120, 0)])
        self.assertEqual(wheel(0, 30), (3, 0))
        roads = restore(roads)
        cache.clear()
        self.assertEqual(wheel(0, 30), (3, 0))
        self.assertEqual(wheel(1, 30), (3, None))
        self.assertNotIn("Use frozen preflight trajectories", city)


def publish(census):
    """Single species, one source. Route keys double as destination IDs."""
    if census["done"]:
        return []
    status, eligible = {}, {}
    for key, count, owner in sorted(census["frozen"]):
        current, state, revision = census["routes"][key]
        if current != owner or state == "closed":
            status[key] = "Refused"
        elif state == "pending" or revision != census["revision"]:
            status[key] = "Expired"
        elif state == "disconnected":
            status[key] = "Unreachable"
        else:
            eligible[key] = count
    total = sum(eligible.values())
    limit = min(census["stock"]["origin"], total)
    shares = {k: divmod(n * limit, total) for k, n in eligible.items()}
    remainder = limit - sum(q for q, _ in shares.values())
    events = []
    for key, (share, fraction) in shares.items():
        if fraction and remainder:
            share += 1
            remainder -= 1
        take = min(share, census["capacity"][key] - census["stock"][key])
        status[key] = "Accepted" if take else "Refused"
        if take:
            census["stock"]["origin"] -= take
            census["stock"][key] += take
            events.append([key, take])
    amounts = dict(events)
    refused = {k: n - amounts.get(k, 0) for k, n, _ in census["frozen"]}
    census.update(done=True, status=status, accepted=events, refused=refused)
    return events


class MigrationTests(unittest.TestCase):
    def test_phase_4_8_12(self):
        doc = design(28)
        source, bridge, safe = map(int, re.search(
            r"source with (\d+) surviving units requests (\d+) across a bridge and (\d+) on a safe route",
            doc).groups())
        for rows in permutations([["a", bridge, 13], ["b", safe, 20]]):
            start = dict(frozen=list(rows), routes={"a": [13, "open", 1], "b": [20, "open", 1]},
                         revision=1, stock={"origin": source, "a": 0, "b": 0},
                         capacity={"a": 10, "b": 10}, done=False)
            control = restore(start)
            self.assertEqual(publish(control), [["a", 4], ["b", 3]])
            # Preserve both proposals. The earlier safe path needs fresh proof too.
            collapse = restore(start)
            collapse["revision"] = 2
            collapse["routes"]["a"] = [13, "closed", 2]
            waiting = restore(collapse)
            self.assertEqual(publish(waiting), [])
            self.assertEqual(waiting["status"], {"a": "Refused", "b": "Expired"})
            collapse["routes"]["b"][2] = 2
            resumed = restore(collapse)
            for branch in (collapse, resumed):
                self.assertEqual(publish(branch), [["b", 6]])
                self.assertEqual(branch["stock"], {"origin": 1, "a": 0, "b": 6})
                self.assertEqual(branch["status"], {"a": "Refused", "b": "Accepted"})
                self.assertEqual(branch["refused"], {"a": 6, "b": 0})
                self.assertEqual(branch["frozen"], list(rows))
                again = restore(branch)
                self.assertEqual(publish(again), [])
                self.assertEqual(branch, again)
            self.assertEqual(collapse, resumed)
            for edge, status in (([14, "open", 2], "Refused"), ([13, "pending", 2], "Expired"),
                                 ([13, "disconnected", 2], "Unreachable")):
                limited = restore(start)
                limited.update(revision=2, routes={"a": edge, "b": [20, "open", 2]})
                limited["capacity"]["b"] = 3
                self.assertEqual(publish(limited), [["b", 3]])
                self.assertEqual(limited["status"]["a"], status)
                self.assertEqual(limited["refused"], {"a": 6, "b": 3})
                self.assertEqual(sum(limited["stock"].values()), source)


if __name__ == "__main__":
    unittest.main()
