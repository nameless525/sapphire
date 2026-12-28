"""Finite native life design oracles. No release or device evidence."""
from bisect import insort
from collections import Counter
from dataclasses import dataclass, replace
from hashlib import sha256
import itertools
from pathlib import Path
import re
import sys
import unittest

if __package__:
    from . import m7_campaign
    from . import test_m7_campaign_capacity as capacity
    from . import test_m7_culture_discovery as culture
    from . import test_m7_regional_ecology as eco
    from . import test_m7_services as service
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_campaign
    import test_m7_campaign_capacity as capacity
    import test_m7_culture_discovery as culture
    import test_m7_regional_ecology as eco
    import test_m7_services as service


DESIGNS = Path(__file__).resolve().parents[1]
SERVICES = ("healing", "lighting", "travel", "storage", "water", "enchantment", "flight", "divination")
REGIONS = ("river", "cedar", "foundry")
ENTRY = ("resident", "born_here", "restore", "succession")
WORLD_YEAR = 365 * 86400 * 60   # Fixture calendar, no intercalation.


def heir_eligible(at, birth, history, retained, current):
    """Only the age predicate. Independent history covers inherited and prior forms."""
    if (type(history) is not tuple or not history or
            any(type(x) is not int or x < 0 for x in (at, birth, retained, current, *history))
            or retained != max(history)):
        return False
    return (at - birth) // WORLD_YEAR >= max(18, retained, current)


def local(root, graph, enabled, cut, realm):
    """Resolved owner bindings on one admitted cut, including delayed consequences."""
    enabled = frozenset(enabled)
    if (not enabled.issubset(SERVICES) or type(realm) is not int or type(cut) is not tuple
            or tuple(map(type, cut)) != (str, str, int, int)):
        return False
    pending, active, seen = [(root, False)], set(), set()
    while pending:
        key, finish = pending.pop()
        if finish:
            active.remove(key)
            seen.add(key)
            continue
        if key in seen:
            continue
        if key in active:
            return False  # A recursive dispatch has no finite resolution.
        node = graph.get(key)
        if type(node) is not tuple or len(node) != 5:
            return False
        kind, binding, target, requires, children = node
        # The graph is reused at dispatch, delivery and reload. Consuming an
        # iterator here could erase a permission or destination on retry.
        if (type(requires) not in (tuple, frozenset) or type(children) not in (tuple, frozenset)
                or type(binding) is not tuple or binding != cut
                or tuple(map(type, binding)) != (str, str, int, int)
                or type(target) is not int or target != realm or not enabled.issuperset(requires)):
            return False
        if kind in SERVICES:
            # The native operation contributes its own permission even if omitted by a caller.
            if kind not in enabled:
                return False
        elif kind not in ENTRY + ("door", "dispatch"):
            return False
        if (kind in ENTRY and key != root) or (kind == "dispatch" and not children):
            return False
        active.add(key)
        pending.append((key, True))
        for child in children:
            pending.append((child, False))
    return True


def sample(seed, census):
    """A sealed draw over eligible residents, independent of row order and employment."""
    groups = {r: [] for r in REGIONS}
    seen = set()
    for person, region, employed in census:
        if type(person) is not int or not 0 < person < 2**32 or person in seen or region not in groups:
            raise ValueError("ambiguous resident")
        seen.add(person)
        key = f"S110/{seed}/{region}/{person}".encode("ascii")
        row = sha256(key).digest(), person
        ranked = groups[region]
        if len(ranked) < 4 or row < ranked[-1]:
            if len(ranked) == 4:
                ranked.pop()
            insort(ranked, row)
    if min(map(len, groups.values())) < 4:
        raise ValueError("missing residents")
    return tuple(person for rows in groups.values() for _, person in rows)


def known(person, key, evidence, audience, live):
    """Distinguish a valid recollection from a newly available action."""
    recipients = {person, *audience}
    return any(k == key and person in witnesses and recipients <= allowed and root in live
               for k, root, witnesses, allowed in evidence)


def consecutive_dates(log, day):
    """Elapsed local quanta and witnessed activity on one confirmed history."""
    if type(day) is not int or day <= 0:
        raise ValueError("invalid day length")
    last, streak, longest, previous = None, 0, 0, -1
    for at, active in log:
        if type(at) is not int or at < 0 or type(active) is not bool:
            raise ValueError("invalid activity")
        if at < previous:
            raise ValueError("restore the complete cut first")
        previous = at
        date = at // day
        if not active or date == last:
            continue
        streak = streak + 1 if last == date - 1 else 1
        longest = max(longest, streak)
        last = date
    return longest


def workshop(events, funds=6, materials=2, staff=True, land=True, route=True, walkable=True):
    """One market/product/site. The second closing period identifies the motion."""
    reports, claims = {}, {}
    missed, motion, reserved, opened, paid = 0, None, 0, False, 0
    for ident, kind, period in events:
        if ident in claims:
            if claims[ident] != (kind, period):
                raise ValueError("changed event")
            continue
        claims[ident] = (kind, period)
        if kind in ("met", "short"):
            if period in reports:
                if reports[period] != kind:
                    raise ValueError("changed final report")
                continue
            if period != len(reports) + 1:
                raise ValueError("missing final report")
            reports[period] = kind
            missed = missed + 1 if kind == "short" else 0
            if missed >= 2 and not opened and motion is None:
                motion = period
            continue
        if motion is None or period != motion:
            continue
        if kind == "no":
            missed, motion, reserved = 0, None, 0
        elif kind == "approve" and not reserved and funds >= 6 and staff and land:
            # A hold against the balance survives suspended delivery. Cancellation releases it.
            reserved = 6
        elif kind == "deliver" and reserved and materials >= 2 and staff and land and route and walkable:
            opened, paid, funds, materials = True, reserved, funds - reserved, materials - 2
            reserved, motion = 0, None
    return opened, paid, funds, materials


@dataclass(frozen=True)
class Stop:
    """One dated stop on the small walking circuit, with a fixed service duration."""
    key: str
    activity: tuple
    opens: int
    closes: int
    cost: int = 0
    tool: str = ""
    allowed: bool = True
    consumes: tuple = ()


def itinerary(stops, quiet, travel, tools, coins, supplies=()):
    """Try every order, spending one time unit at each stop, including the free rest."""
    if quiet.cost or quiet.consumes or type(coins) is not int or coins < 0:
        return False
    # Inventory and offer metadata belong to the opening. No failed route
    # spends them. Only leg times and opening windows depend on visit order.
    tools, stock = frozenset(tools), Counter(supplies)

    def feasible(stop):
        return (type(stop.activity) is tuple and len(stop.activity) == 4 and all(stop.activity)
                and type(stop.consumes) is tuple and stop.allowed is True
                and type(stop.cost) is int and 0 <= stop.cost <= coins
                and type(stop.opens) is int and type(stop.closes) is int
                and (not stop.tool or stop.tool in tools))

    if not feasible(quiet):
        return False
    for pair in itertools.combinations(filter(feasible, stops), 2):
        selected = (*pair, quiet)
        if (len({s.key for s in selected}) != 3 or len({s.activity for s in selected}) != 3
                or pair[0].cost + pair[1].cost > coins):
            continue
        needed = Counter(pair[0].consumes + pair[1].consumes)
        if any(n > stock[item] for item, n in needed.items()):
            continue
        for order in itertools.permutations(selected):
            start, time = "public", 0
            for stop in order:
                leg = travel.get((start, stop.key))
                if type(leg) is not int or leg < 0:
                    break
                time = max(time + leg, stop.opens) + 1
                if time > stop.closes:
                    break
                start = stop.key
            else:
                return True
    return False


class NativeLifeTests(unittest.TestCase):
    def test_dispatch_requires_repeatable_edges_and_finite_resolution(self):
        cut = ("a", "main", 9, 5)
        graph = {"start": ("resident", cut, 1, (), ("gate",)),
                 "end": ("door", cut, 1, (), ())}
        for requires, children in (((), iter(())), (iter(("travel",)), ("end",)),
                                   (["travel"], ("end",)), ((), ["end"]), ((), ("gate",))):
            graph["gate"] = ("dispatch", cut, 1, requires, children)
            for _ in range(2):
                self.assertFalse(local("start", graph, set(), cut, 1))
        graph["gate"] = ("dispatch", cut, 1, ("travel",), ("end", "later"))
        graph["later"] = ("dispatch", cut, 1, (), ("end",))
        self.assertTrue(local("start", graph, {"travel"}, cut, 1))
        self.assertFalse(local("start", graph, set(), cut, 1))
        self.assertFalse(local("start", graph, {"travel"}, cut, True))
        graph["later"] = ("door", ("a", "main", 9.0, 5), 1, (), ())
        self.assertFalse(local("start", graph, {"travel"}, cut, 1))

    def test_single_world_is_independent_of_services(self):
        # World, branch, owner, generation. A seed is never part of this comparison.
        cut = ("a", "main", 9, 5)
        graph = {"start": ("resident", cut, 1, (), ("gate",)),
                 "gate": ("door", cut, 1, (), ())}
        for mask in range(256):
            services = {s for n, s in enumerate(SERVICES) if mask & (1 << n)}
            self.assertTrue(local("start", graph, services, cut, 1))
            for kind in ("restore", "born_here", "succession"):
                self.assertTrue(local("ok", {**graph, "ok": (kind, cut, 1, (), ())}, services, cut, 1))
            for service in SERVICES:
                use = {"gate": (service, cut, 1, (), ())}
                self.assertEqual(local("start", {**graph, **use}, services, cut, 1), service in services)
            script = {**graph, "gate": ("dispatch", cut, 1, (), ("later",))}
            self.assertFalse(local("start", script, services, cut, 1))
            self.assertFalse(local("start", {**graph, "gate": ("dispatch", cut, 1, (), ())},
                                   services, cut, 1))
            for entry in ENTRY:
                script["later"] = (entry, cut, 1, (), ())
                self.assertFalse(local("start", script, services, cut, 1))
            script["later"] = ("healing", cut, 1, ("travel",), ())
            self.assertEqual(local("start", script, services, cut, 1), {"healing", "travel"} <= services)
            for forbidden in (("restore", ("b", "main", 9, 5), 1), ("door", cut, 2), ("door", cut, True),
                              ("storage", ("a", "fork", 9, 5), 1), ("travel", ("a", "main", 8, 5), 1),
                              ("divination", ("a", "main", 9, 4), 1), ("pawn", cut, 1),
                              ("rewind", cut, 1), ("possess", cut, 1), ("unknown", cut, 1),
                              ("ReincarnateIntoBakedCitizen", cut, 1), ("SpawnFresh", cut, 1)):
                script["later"] = (*forbidden, (), ())
                self.assertFalse(local("start", script, services, cut, 1))

    def test_local_household_ordinary_care_rent_and_pilgrimage_in_every_world(self):
        # Compare by names. A position in a local fixture is not a cross-owner ID.
        self.assertCountEqual(SERVICES, service.ALL)
        self.assertCountEqual(SERVICES, culture.SERVICES)
        for bits in range(256):
            selected = {s for i, s in enumerate(SERVICES) if bits & (1 << i)}
            clinic = replace(service.Clinic.stocked(service.policy(list(selected))),
                             balances=(("Ada", 8),))
            order = clinic.quote("Ada", 1, 0, "ordinary care")
            paid, receipt = clinic.fill(order)
            self.assertEqual(receipt.paid, 4)
            self.assertEqual(paid.balances, (("Ada", 4),))  # Rent remains due.
            self.assertEqual(paid.fill(order), (paid, receipt))
            self.assertEqual((paid.pr1, paid.catalysts), (clinic.pr1, clinic.catalysts))
            self.assertEqual(bool(clinic.quote("Ada", 1, 0, "healing")), "healing" in selected)
            routes, left = culture.pilgrimage(selected, road=True, waystone=True, lodging=True,
                                              lanterns=1, chosen="road")
            self.assertIn("road", routes)
            self.assertEqual("waystone" in routes, "travel" in selected)
            self.assertEqual(left, 0)

    def test_world_anniversary_controls_succession(self):
        # All other SO6 checks pass.
        birth = 3599
        for retained, current, floor in ((15, 15, 18), (30, 20, 30), (20, 30, 30)):
            def eligible(world_time):
                return heir_eligible(world_time, birth, (retained,), retained, current)
            anniversary = birth + floor * WORLD_YEAR
            self.assertFalse(eligible(anniversary - 1))
            self.assertTrue(eligible(anniversary))
            # A year in the shared world can span 365 years in the realm.
            self.assertFalse(eligible(birth + WORLD_YEAR))

    def test_recheck_heir_after_form_change_and_restore(self):
        birth = 3599
        request = birth + 20 * WORLD_YEAR
        self.assertTrue(heir_eligible(request, birth, (18,), 18, 20))
        # A stricter form becomes active during the control drain. The
        # original decision cannot carry its proof into the confirmed cut.
        self.assertFalse(heir_eligible(request + 19, birth, (18, 20), 20, 30))
        # Restoring a later, less restrictive form keeps that floor. A
        # stricter inherited requirement has the same effect.
        for history in ((18, 20, 30), (30, 18, 20)):
            anniversary = birth + 30 * WORLD_YEAR
            self.assertFalse(heir_eligible(anniversary - 1, birth, history, 30, 18))
            self.assertTrue(heir_eligible(anniversary, birth, history, 30, 18))
            for missing in (None, 18, 20, 30.0):
                self.assertFalse(heir_eligible(anniversary, birth, history, missing, 18))
            self.assertFalse(heir_eligible(anniversary, birth, (), 30, 18))

    def test_resident_draw_is_complete_and_stable(self):
        residents = [(10*i+j, region, True) for i, region in enumerate(REGIONS) for j in range(1, 8)]
        draw = sample(42, residents)
        self.assertEqual(len(set(draw)), 12)
        self.assertEqual([person//10 for person in draw], [0]*4 + [1]*4 + [2]*4)
        self.assertEqual(sample(42, [(p, r, False) for p, r, _ in reversed(residents)]), draw)
        with self.assertRaisesRegex(ValueError, "missing residents"):
            sample(42, residents[4:])
        with self.assertRaisesRegex(ValueError, "ambiguous resident"):
            sample(42, residents + [(1, "cedar", False)])
        for person in (True, 0, -1, 2**32, 5.0):
            with self.assertRaisesRegex(ValueError, "ambiguous"):
                sample(42, residents + [(person, "river", False)])

    def test_streamed_draw_matches_the_full_sealed_ranking(self):
        rows = [(i, REGIONS[i % 3], i % 5 == 0) for i in range(1, 12289)]
        for seed in (0, 42, 2**64 - 1):
            ranked = {r: [] for r in REGIONS}
            for person, region, _ in rows:
                key = f"S110/{seed}/{region}/{person}".encode("ascii")
                ranked[region].append((sha256(key).digest(), person))
            expected = tuple(p for group in ranked.values() for _, p in sorted(group)[:4])
            self.assertEqual(sample(seed, reversed(rows)), expected)
            self.assertEqual(sample(seed, rows[1::2] + rows[::2]), expected)

    def test_quiet_month_needs_real_activity_on_consecutive_local_dates(self):
        day = 86400 * 60  # local quanta per 24-hour date
        elapsed = 15 * 3600 * 60 * 30  # fastest continuous flow, realm rate one
        self.assertEqual(elapsed // (3600 * 60), 450)
        # Even starting just before midnight these settings reach only 20 dates.
        self.assertEqual((day - 1 + elapsed) // day + 1, 20)
        log = [(d * day, True) for d in range(350, 380)]
        self.assertEqual(consecutive_dates(log, day), 30)
        overnight = [(365 * day - 1, True), (365 * day, False)]
        gap = log[:15] + overnight + log[16:]
        self.assertEqual(consecutive_dates(gap, day), 15)
        self.assertEqual(consecutive_dates(gap + [(380 * day, True)], day), 15)
        with self.assertRaisesRegex(ValueError, "restore"):
            consecutive_dates(gap + log, day)
        for row in ((-1, True), (False, True), (0, "inactive"), (0, 1)):
            with self.assertRaises(ValueError):
                consecutive_dates([row], day)

    def test_recognition_and_resumed_topic_are_audience_scoped(self):
        memories = [("path", 1, {"friend", "me"}, {"me", "friend"}),
                    ("letter", 2, {"me"}, {"me"})]
        self.assertTrue(known("me", "path", memories, ["friend"], {1, 2}))
        self.assertFalse(known("me", "path", memories, ["friend", "guest"], {1, 2}))
        self.assertFalse(known("heir", "path", memories, ["me"], {1, 2}))
        self.assertFalse(known("me", "path", memories, ["friend"], {2}))
        self.assertFalse(known("me", "letter", memories, ["friend"], {1, 2}))
        revoked = [("path", 1, {"friend", "me"}, {"friend"})]
        self.assertFalse(known("me", "path", revoked, ["friend"], {1}))
        self.assertFalse(known("me", "path", revoked, [], {1}))

    def test_corridor_scalar_and_full_release(self):
        for a, b, open_route in itertools.product(range(9), range(9), (True, False)):
            def region(k, n):
                return eco.Habitat(k, cover=k, lanes=((0, 0, n*eco.Q, 0),) + (eco.EMPTY,)*3)
            before = {0: region(0, a), 1: region(1, b)}
            after, moved, paid = eco.migrate(before, [(1, 0, 1, open_route)], {},
                                             (4*eco.Q, 3*eco.Q, eco.CAP))
            amount = max(0, min(a-4, 3-b)) if open_route else 0
            self.assertEqual(moved, {1: amount*eco.Q})
            self.assertEqual([after[k].lanes[0][eco.FA] for k in (0, 1)],
                             [(a-amount)*eco.Q, (b+amount)*eco.Q])
            self.assertFalse(paid)
        after, _, paid = eco.migrate({1: region(1, 2)}, (), {1: 2*eco.Q},
                                     (4*eco.Q, 3*eco.Q, eco.CAP), releases={1})
        self.assertEqual(paid, {1: 0})
        self.assertEqual(after[1], region(1, 2))

    def test_growth_needs_law_and_stock(self):
        events = [(1, "short", 1), (2, "short", 2), (3, "approve", 2), (4, "deliver", 2)]
        self.assertEqual(workshop(events + events), (True, 6, 0, 0))
        self.assertEqual(workshop(events[:2] + [(5, "no", 2)] + events[2:]), (False, 0, 6, 2))
        self.assertEqual(workshop(events[:1] + [(5, "met", 2), (6, "short", 3),
                                  (7, "approve", 3), (8, "deliver", 3)]), (False, 0, 6, 2))
        self.assertFalse(workshop(events, funds=5)[0])
        self.assertEqual(workshop(events, materials=1), (False, 0, 6, 1))
        for need in ("staff", "land", "route", "walkable"):
            self.assertEqual(workshop(events, **{need: False}), (False, 0, 6, 2))
        self.assertEqual(workshop(events[:3] + [(5, "no", 2)] + events[3:]), (False, 0, 6, 2))
        again = [(i+10, kind, period+2) for i, kind, period in events]
        self.assertEqual(workshop(events[:3] + again + events[3:], 12, 4), (True, 6, 6, 2))
        replacement = events[:3] + [(5, "no", 2)] + again[:3] + events[3:]
        self.assertEqual(workshop(replacement), (False, 0, 6, 2))
        self.assertEqual(workshop(replacement + again[3:]), (True, 6, 0, 0))
        self.assertFalse(workshop([(1, "short", 1), (2, "short", 1),
                                   (3, "approve", 1), (4, "deliver", 1)])[0])
        with self.assertRaisesRegex(ValueError, "missing final report"):
            workshop(events[:1] + [(2, "short", 3)])
        with self.assertRaisesRegex(ValueError, "changed final report"):
            workshop(events[:1] + [(2, "met", 1)])
        with self.assertRaisesRegex(ValueError, "changed event"):
            workshop(events[:1] + [(1, "short", 2)])

    def test_same_day_equipment_budget_and_access(self):
        bake = Stop("bake", ("feed travelers", "flatbread", "baking", "ration"), 1, 2, 2, "peel")
        sew = Stop("sew", ("mend coat", "patch", "sewing", "warmth"), 2, 5, 1, "needle")
        rest = Stop("rest", ("rest", "sit", "none", "comfort"), 1, 8)
        travel = {("public", "bake"): 1, ("public", "sew"): 1,
                  ("bake", "sew"): 2, ("sew", "rest"): 2}
        def day(a=bake, b=sew, routes=travel, coins=3, tools=("peel", "needle"), supplies=()):
            return itinerary([a, b], rest, routes, tools, coins, supplies)
        self.assertTrue(day())
        self.assertFalse(day(coins=2))
        self.assertFalse(day(b=replace(sew, closes=4)))
        self.assertFalse(day(b=replace(sew, allowed=False)))
        self.assertFalse(day(routes={**travel, ("sew", "rest"): None}))
        self.assertFalse(day(tools=("needle", "pan")))
        self.assertTrue(day(a=replace(bake, tool="pan"), tools=("needle", "pan")))
        # A renamed, cheaper ration at another stall still counts only once.
        twin = replace(bake, key="second stall", cost=1, closes=5)
        routes = {("public", "bake"): 1, ("bake", twin.key): 2, (twin.key, "rest"): 2}
        self.assertFalse(day(b=twin, routes=routes))
        # Keep the other offer if only that stall is reachable.
        detour = {("public", twin.key): 1, (twin.key, "sew"): 2, ("sew", "rest"): 2}
        self.assertTrue(itinerary([bake, twin, sew], rest, detour, ("peel", "needle"), 2))
        self.assertFalse(day(b=replace(sew, activity=())))
        # One piece of cloth cannot both wrap a loaf for sale and patch a coat.
        wrap = replace(bake, consumes=("linen",))
        patch = replace(sew, consumes=("linen",))
        self.assertFalse(day(wrap, patch, supplies=("linen",)))
        self.assertTrue(day(wrap, patch, supplies=("linen", "linen")))
        for tools in (("needle", "peel"), ("peel", "needle")):
            self.assertTrue(itinerary(iter((bake, twin, patch)), rest, detour,
                                      iter(tools), 2, iter(("linen",))))
        self.assertFalse(day(wrap, patch, supplies=iter(("linen",))))
        self.assertFalse(day(replace(wrap, consumes=iter(("linen",))), patch, supplies=("linen",)))

    def test_incremental_pressure_uses_original_model(self):
        text = capacity.CAMPAIGN.split('id="native-life-capacity">', 1)[1].split('id="campaign-replay">')[0]
        rows = [tuple(map(int, line.split("|")[2:6])) for line in text.splitlines()
                if line.startswith(("| LC", "| Increment", "| With the six"))]
        self.assertEqual(len(rows), 9)
        extra = tuple(map(sum, zip(*rows[:7])))
        self.assertEqual(extra, (16, 6, 16, 4))
        self.assertEqual(rows[7], extra)
        original = (41, 10, 33, 10)
        self.assertEqual(rows[8], tuple(map(sum, zip(original, extra))))
        self.assertEqual(rows[8], (57, 16, 49, 14))
        self.assertEqual(14, rows[8][-1])
        self.assertEqual(capacity.early_count(10, 10, 5, 7, 48), 10)
        for limit in (48, 56):
            self.assertIsNone(capacity.early_count(10, 10, 5, 7+extra[0], limit))
        loads = [r[0] for r in rows]
        self.assertEqual([13+sum(loads[:3])+7, 17+loads[3]+7, loads[6]+7,
                          11+sum(loads[4:6])+7], [26, 27, 11, 21])

    def test_coverage_and_repetition_controls(self):
        text = (DESIGNS / "m7-native-life.md").read_text()
        pairs = re.findall(r"^\| (\d+) · .*?\| .*?\| .*?\| \[S(\d+)\]", text, re.M)
        self.assertEqual(pairs, [(str(i), str(s)) for i, s in enumerate(
            (109, 109, 110, 111, 111, 112, 113, 114, 110, 115, 112, 116), 1)])
        routes = text.split("| Pursuit |", 1)[1].split("\n\n", 1)[0]
        self.assertCountEqual(re.findall(r"^\| (\w+) \|", routes.lower(), re.M), m7_campaign.ROUTES)
        def opportunities(trials):
            return {key for title, key, authorized, reachable in trials if authorized and reachable}
        bread = ("feed travelers", "flatbread", "baking", "same ration")
        original = [("Loaf", bread, True, True)]
        hidden = [("Other loaf", bread, True, True), ("Study", ("study",), False, True),
                  ("Go fishing", ("fish",), True, False)]
        self.assertEqual(len(opportunities(original+hidden)), 1)
        self.assertEqual(len(opportunities(original+hidden+[("Walk", ("walk",), True, True)])), 2)


if __name__ == "__main__":
    unittest.main()
