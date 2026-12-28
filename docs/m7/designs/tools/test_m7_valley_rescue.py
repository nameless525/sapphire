"""The Bronze Watch. Independent assignment and full-trajectory controls.

Run with python3 -ISB. Add --hearing-witness PATH to compare a compiled
WorldRenderCore v2 fixture. No live booking, motion or device trial.
"""
from dataclasses import replace
from functools import lru_cache
from itertools import combinations, product
import json
from pathlib import Path
from random import Random
import subprocess
import sys
import unittest

if __package__:
    from .valley import rescue as r
    from .test_m7_listener_timing import Cut
    from .test_m7_narrative_capture import MINIMUM, OPEN, Session, admits
    from .test_m7_runtime import Row, State
    from .test_m7_session_claims import select
    from .test_m7_support_transfer import Inputs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from valley import rescue as r
    from test_m7_listener_timing import Cut
    from test_m7_narrative_capture import MINIMUM, OPEN, Session, admits
    from test_m7_runtime import Row, State
    from test_m7_session_claims import select
    from test_m7_support_transfer import Inputs


def itineraries(route, world):
    """Enumerate complete individual walks, then test every pair.

    The reference uses a physical kilogram at a time on the small maps,
    no solver occupancy, matching, load, conflict or partition helpers.
    """
    def tracks(start):
        rows = [(start,)]
        for _ in world[1:]:
            rows = [p + (v,) for p in rows for v in route.exits[p[-1]]]
        return [p for p in rows if p[-1] == route.shelter]

    def safe(path):
        for t, frame in enumerate(world):
            used = [0] * len(frame.capacity)
            mass = [0] * len(frame.limits)
            for person, v in enumerate(path[t]):
                used[v] += 1
                if used[v] > frame.capacity[v] or frame.permits[person] >> v & 1 == 0:
                    return False
                tiles = sorted(set(route.supports[v]))
                if tiles:
                    for j in range(Inputs(route.cargo[person]).mass()):
                        mass[tiles[j % len(tiles)]] += 1
            if any(a > b for a, b in zip(mass, frame.limits)):
                return False
            if t + 1 < len(path):
                a, b = path[t]
                x, y = path[t + 1]
                if (a == y and b == x and x != y or (a, x, b, y) in frame.sweeps
                        or (a, x) in frame.blocked or (b, y) in frame.blocked):
                    return False
        return True

    for moves in product(*(tracks(start) for start in route.start)):
        path = tuple(zip(*moves))
        if safe(path):
            yield path


def compatible(paths, worlds):
    # A pair of itineraries can first differ one position AFTER a cue differs.
    for i, j in combinations(range(len(worlds)), 2):
        for t in range(len(worlds[i]) - 1):
            if worlds[i][t].observation != worlds[j][t].observation:
                break
            if paths[i][t + 1] != paths[j][t + 1]:
                return False
    return True


def oracle(route, worlds):
    return any(compatible(paths, worlds)
               for paths in product(*(itineraries(route, w) for w in worlds)))


class Crew(unittest.TestCase):
    def test_every_small_board_with_withdrawals_and_lessons(self):
        @lru_cache(None)
        def place(rows, hands):
            if not rows:
                return 0
            best = place(rows[1:], hands)
            for bit in (1, 2, 4, 8):
                if rows[0] & hands & bit:
                    best = max(best, 1 + place(rows[1:], hands ^ bit))
            return best

        for roles, expected in ((3, 3125), (4, 37823)):
            full = robust = 0
            for rows in product(range(16), repeat=roles):
                board = r.hall(rows, 15)
                used = {v for v in board.matching if v >= 0}
                expected_size = place(rows, 15)
                self.assertEqual(expected_size, roles + min(0, board.margin))
                self.assertEqual(len(used), expected_size)
                self.assertEqual(board.matching.count(-1), roles - expected_size)
                self.assertTrue(all(v == -1 or row >> v & 1
                                    for row, v in zip(rows, board.matching)))
                full += board.margin >= 0
                if roles != 3:
                    continue
                survives = [True] * 5
                critical = 0
                for gone in range(16):
                    left = place(rows, 15 ^ gone)
                    lost = bin(gone).count("1")
                    survives[lost] &= left == roles
                    if lost == 1 and expected_size == roles and left < roles:
                        critical |= gone
                self.assertEqual(board.critical, critical)
                self.assertEqual(survives, [board.margin >= k for k in range(5)])
                robust += survives[1]
                repairs = []
                for job, hand in product(range(3), range(4)):
                    trial = list(rows)
                    trial[job] |= 1 << hand
                    repaired = place(tuple(trial), 15) == roles
                    if repaired and expected_size < roles:
                        repairs.append((job, hand))
                self.assertEqual(board.repairs, tuple(repairs))
            self.assertEqual(full, expected)
            if roles == 3:
                self.assertEqual(robust, 1009)
            place.cache_clear()

    def test_eight_roles_and_private_rows(self):
        self.assertEqual(r.hall((255,) * 8, 255).margin, 0)
        self.assertEqual(r.hall((0,) * 8, 255).margin, -8)
        self.assertEqual(r.hall((1,), 255).margin, 0)
        self.assertEqual(r.hall((255,), 255).margin, 7)
        self.assertEqual(r.hall((3, 3, 255), 13), r.hall((1, 1, 13), 13))
        for rows, present in (((), 1), ((1,) * 9, 1), ((256,), 1), ((1,), True)):
            self.assertRaises(ValueError, r.hall, rows, present)

    def test_practice_and_still_voluntary_venue_order(self):
        self.assertEqual([r.watch(lessons=i)["margin"] for i in range(3)], [-1, 0, 1])
        for bad in (r.Shift(renewed=1), r.Shift(practice=1), r.Shift(grants=(15, 0, 15, 15)),
                    r.Shift(grants=(15, 15, 15, 0)), r.Shift(absent=8)):
            self.assertFalse(r.watch(shift=bad)["guaranteed"])
        self.assertTrue(r.watch(player=False, stair=True)["guaranteed"])
        # An older offer from Iva can win the bell before the winch draws.
        # An available re-matching does not reorder D25's existing queues.
        bell = ((3, "Kit"), (1, "Iva"))
        winch = ((4, "Iva"), (2, "Ren"))
        tickets = ((7, winch), (1, bell))
        self.assertTrue(r.watch()["guaranteed"])
        self.assertEqual(select(tickets, {"Ren"}, False), ((1, (1, "Iva")), (7, None)))
        self.assertFalse(r.watch(shift=r.Shift(absent=1))["guaranteed"])


class Routes(unittest.TestCase):
    def compare(self, route, worlds):
        proof = r.solve(route, worlds)
        self.assertEqual(bool(proof.paths), oracle(route, worlds))
        self.assertEqual(proof.failure is None, bool(proof.paths))
        if proof.paths:
            self.assertEqual(len(proof.paths), len(worlds))
            self.assertTrue(compatible(proof.paths, worlds))
            for path, world in zip(proof.paths, worlds):
                self.assertIn(path, tuple(itineraries(route, world)))
        self.assertLessEqual(proof.checks, (len(worlds[0]) - 1) * len(route.exits)**2
                             * max(map(len, route.exits))**2 * len(worlds))
        return proof

    def test_two_of_three_derived_from_supports_and_paths(self):
        for reveal, stair, light in product((1, 2, 3, None), (False, True), (False, True)):
            route, worlds = r.tide(stair, light, reveal)
            result = self.compare(route, worlds)
            self.assertEqual(bool(result.paths), stair + light + (reveal == 1) >= 2)
        route, worlds = r.tide(True, False, 2)
        self.assertTrue(all(oracle(route, (w,)) for w in worlds))
        failure = self.compare(route, worlds).failure
        fork = failure.choices[0][1]
        self.assertEqual((fork.beat, fork.worlds), (1, (0, 1)))
        self.assertEqual({tuple(dest) for dest, _ in fork.choices}, set(product(r.RAMPS, repeat=2)))
        self.assertEqual({loss.worlds for _, loss in fork.choices}, {(0,), (1,)})

    def test_perfect_recall_false_and_missing_reports(self):
        route, worlds = r.tide(False, True, 1)
        left, right = worlds
        prior = tuple((replace(w[0], observation=w[1].observation),
                       replace(w[1], observation=""), *w[2:]) for w in worlds)
        self.assertTrue(self.compare(route, prior).paths)
        for bad in ("West", ""):
            # A third possible history has the same apparent report despite
            # the opposite tide. There is no action safe for that history.
            wrong = (right[0], replace(right[1], observation=bad), *right[2:])
            known = (left[0], replace(left[1], observation=bad), *left[2:])
            self.assertFalse(self.compare(route, (known, right, wrong)).paths)

    def test_three_way_obstruction_has_no_bad_pair(self):
        route = r.Crossing(exits=((1, 2, 3), (4,), (4,), (4,), (4,)), supports=((),) * 5,
                           start=(0, 4), shelter=4)
        base = r.Beat((1, 1, 1, 1, 2), (31, 31), ())
        worlds = tuple((replace(base, blocked=((0, v),)), base, base) for v in (1, 2, 3))
        for pair in combinations(worlds, 2):
            self.assertTrue(self.compare(route, pair).paths)
        self.assertFalse(self.compare(route, worlds).paths)

    def test_stair_withdrawal_sweeps_swaps_and_safe_waits(self):
        route, worlds = r.tide(True, True)
        for change in (dict(permits=(191, 255)), dict(permits=(255, 191), limits=(0, 0, 80)),
                       dict(capacity=(1, 1, 1, 1, 1, 1, 0, 2))):
            left, right = worlds
            left = (*left[:2], replace(left[2], **change), left[3])
            self.assertFalse(self.compare(route, (left, right)).paths)
        for t, change in ((1, dict(blocked=((2, 6),))),
                          (1, dict(sweeps=((2, 6, 3, 4), (2, 6, 3, 5)))),
                          (3, dict(capacity=(1,) * 8))):
            changed = tuple(w[:t] + (replace(w[t], **change),) + w[t + 1:] for w in worlds)
            self.assertFalse(self.compare(route, changed).paths)
        safe = worlds[0]
        self.assertTrue(self.compare(route, (safe + (safe[-1],),)).paths)
        closed = replace(safe[-1], capacity=(1,) * 8)
        self.assertFalse(self.compare(route, (safe + (closed,),)).paths)
        swap = replace(route, exits=((1,), (0,), *r.EXITS[2:]))
        loss = self.compare(swap, worlds).failure
        self.assertEqual(loss.choices[0][1].reason, "narrow crossing swap")

    def test_mass_split_shared_support_and_unique_lots(self):
        route, worlds = r.tide(False, True, 1)
        route = replace(route, supports=((),) * 4 + ((1, 0, 1), (0,), (2,), ()),
                        cargo=(((201, 19),), ((202, 8),)))
        self.assertEqual(route.loads((4, 5)), ((0, 108), (1, 39)))
        self.assertFalse(self.compare(route, worlds).paths)
        self.assertRaisesRegex(ValueError, "lot", replace, route, cargo=(((1, 7),), ((1, 8),)))
        route = replace(route, cargo=(((1, 131071),), ()))
        self.assertGreater(route.loads((4, 5))[0][1], 65535)
        self.assertIsNotNone(r.solve(route, worlds).failure)

    def test_generated_closed_worlds_against_trajectory_search(self):
        rng = Random(0xD42)
        wins = 0
        for _ in range(220):
            route, worlds = r.tide(True, bool(rng.randrange(2)), rng.choice((None, 1, 2)))
            # Offer a real wait before committing, or forbid one transition.
            route = replace(route, exits=(*route.exits[:2], (2, *r.RAMPS), (3, *r.RAMPS),
                                          *route.exits[4:]))
            cases = []
            for w in worlds:
                rows = [*w[:3], w[2], w[3]]
                for t in (1, 2, 3):
                    a, b = rng.choices(r.RAMPS, k=2)
                    rows[t] = replace(rows[t], blocked=((2, a),), sweeps=((2, b, 3, a),),
                                      capacity=(1, 1, 1, 1, 1, 1, rng.randrange(2), 2))
                cases.append(tuple(rows))
            wins += bool(self.compare(route, tuple(cases)).paths)
        self.assertTrue(0 < wins < 220)

    def test_no_vacuous_success_or_partial_domain(self):
        route, worlds = r.tide(True, True)
        for malformed in ((), ((),), worlds * 2, (worlds[0] * 9,), (worlds[0][:-1], worlds[1])):
            self.assertRaises(ValueError, r.solve, route, malformed)
        for change in (dict(permits=(-1, 1)), dict(limits=(68,)), dict(capacity=(1,) * 9),
                       dict(sweeps=((1, 2, 3, 8),)), dict(observation=None)):
            self.assertRaises(ValueError, r.solve, route, ((replace(r.Beat(), **change),),))
        self.assertRaises(ValueError, replace, route, exits=((1, 1), *route.exits[1:]))
        self.assertRaises(ValueError, replace, route, exits=((0, 1, 2, 3, 4), *route.exits[1:]))
        self.assertRaises(ValueError, replace, route, start=(True, 1))
        self.assertRaises(ValueError, r.watch, stair=1)
        self.assertRaises(ValueError, r.watch, lessons=-1)

    def test_full_horizon_failure_dag_and_work_bound(self):
        # A 15-station one-way ring with four choices and an isolated refuge.
        # After t departures each carrier reaches min(1 + 3t, 15) stations.
        moves = tuple(tuple((v + j) % 15 for j in range(4)) for v in range(15)) + ((15,),)
        route = r.Crossing(exits=moves, supports=((),) * 16, shelter=15)
        beat = r.Beat((2,) * 16, (65535, 65535), ())
        result = r.solve(route, ((beat,) * 33,) * 3)
        visits = sum(min(1 + 3*t, 15)**2 for t in range(32))
        self.assertEqual(result.checks, visits * 16 * 3)
        stack = [result.failure]
        visited = set()
        while stack:
            loss = stack.pop()
            if id(loss) in visited:
                continue
            visited.add(id(loss))
            if loss.beat == 32:
                self.assertEqual(loss.reason, "deadline")
                continue
            self.assertEqual(len(loss.choices), 16)
            for dest, child in loss.choices:
                self.assertEqual((child.beat, child.position), (loss.beat + 1, dest))
                stack.append(child)
        self.assertEqual(len(visited), visits + 15**2)


class Relay(unittest.TestCase):
    def test_g13_fixture_and_accessible_equivalence(self):
        self.assertEqual(r.hearing_witness(), {
            "open": dict(band="clear", distance_q2=24, loss_q1=10, route=4097),
            "muffled": dict(band="muffled", distance_q2=16, loss_q1=16, route=4098),
            "closed": dict(band="inaudible", distance_q2=None, loss_q1=None, route=None)})
        for channel in ("speech", "visual", "tactile"):
            self.assertEqual(r.watch(channel=channel), dict(r.watch(), channel=channel))
            self.assertFalse(r.watch(channel=channel, heard_at=2)["guaranteed"])
        for channel in ("visual", "tactile"):
            self.assertTrue(r.watch(channel=channel, notice=r.Notice(hatch=False))["guaranteed"])
            self.assertFalse(r.watch(channel=channel, notice=r.Notice(readable=7))["guaranteed"])
        for channel in ("muffled", "private", "bell"):
            self.assertFalse(r.watch(channel=channel)["guaranteed"])
            self.assertTrue(r.watch(channel=channel, stair=True)["guaranteed"])

    def test_each_directed_grant_and_last_frozen_interval(self):
        for index, denied in product(range(3), range(16)):
            grants = [65535] * 3
            grants[index] ^= 1 << denied
            notice = r.Notice(grants=tuple(grants))
            eligible = denied != 1 and (index == 0 or denied not in (6, 7))
            self.assertEqual(notice.shared_at("speech", 1), 1 if eligible else None)
        frozen, _ = Cut(0, 0, ((1, 8),)).opening(15, 15)
        self.assertFalse(frozen.volumes)
        self.assertFalse(r.watch(notice=r.Notice(frozen=(0, frozen.frozen)))["guaranteed"])
        self.assertTrue(r.watch(notice=r.Notice(frozen=(0, frozen.opening(15, 15)[0].frozen)))
                        ["guaranteed"])

    def test_no_private_or_revoked_readback_changes_output(self):
        denied = r.watch(notice=r.Notice(verified=False))
        for change in (dict(live=7), dict(understood=11), dict(frozen=(2, 0)), dict(hatch=False),
                       dict(root=79), dict(parent=82), dict(forward=81), dict(willing=False),
                       dict(clear=4), dict(keeper="Iva"), dict(epochs=(1, 1 + 2**32, 1)),
                       dict(sent=0), dict(grants=(65535, 65535, 0))):
            self.assertEqual(r.watch(notice=r.Notice(**change)), denied)
        shifted = r.Shift(epoch=1 + 2**32)
        self.assertEqual(r.watch(shift=shifted), denied)
        self.assertEqual(r.watch(shift=shifted, notice=r.Notice(epochs=(shifted.epoch,) * 3)), r.watch())
        for hidden in (r.Notice(), r.Notice(root=77, parent=77), r.Notice(verified=False)):
            self.assertEqual(r.watch(channel="private", notice=hidden), r.watch(channel="private"))
        self.assertEqual(r.watch(stair=True), r.watch(stair=True, notice=r.Notice(live=0)))
        # Replaying the cutoff after an urgent revocation during CB6 pause.
        at = State(0, 19)
        for vote in (None, None, 1):
            at = at.apply(Row(vote=vote))
            self.assertEqual((at.phase, at.steps), (19, 0))
        saved = r.Notice(grants=(65535, 65535, 65535 ^ 128))
        self.assertEqual(at.apply(Row()).steps, 1)
        self.assertEqual(r.watch(notice=replace(saved)), denied)
        self.assertEqual(r.Notice(repeated=1).shared_at("speech", 1), 2)
        self.assertFalse(r.watch(notice=r.Notice(repeated=1))["guaranteed"])

    def test_no_capture_assumed_for_an_untimed_choice(self):
        # Pre-agreement on a contingent plan is the only input here.
        # None of these D37 timing envelopes qualifies an extra prompt.
        for fps, frame in ((30, 3), (60, 5), (120, 9)):
            session = Session()
            session.through(OPEN + MINIMUM)
            first_unsealed = OPEN + len(session.rows)
            first_usable = first_unsealed + 60 * frame // fps
            self.assertFalse(admits(first_usable - (OPEN + MINIMUM) - 1))
            session.capture(first_usable - first_unsealed + 8)
            session.report(True)
            session.capture()
            session.through(first_usable + 8)
            self.assertEqual(session.menu.events, [(119, None)])
            self.assertEqual(session.outcomes[-1], (first_usable + 8, "refuse"))
        self.assertEqual(len(r.watch()["orders"]), 2)
        blind = r.watch(stair=True, channel="bell")
        self.assertEqual(blind["orders"], [{"observed": "", "Sela": "High stair", "Oren": "West"}])
        self.assertEqual(*[row["Sela"] for row in blind["routes"]])
        self.assertEqual(*[row["Oren"] for row in blind["routes"]])


class JointWatch(unittest.TestCase):
    def test_all_public_cases_and_omitted_volunteers(self):
        data = r.summary()
        self.assertEqual(json.loads(json.dumps(data)), data)
        self.assertEqual((len(data["cases"]), sum(c["guaranteed"] for c in data["cases"])), (144, 30))
        for info in data["cases"]:
            m, p, h, l, c = (info[k] for k in ("lessons", "player", "stair", "light", "channel"))
            clear = c in ("speech", "visual", "tactile")
            self.assertEqual(info["guaranteed"],
                             m >= 1 and ((h and l) or (m == 2 and p and clear and (h or l))))
            self.assertEqual(len(info["routes"]), 2 * info["guaranteed"])
            if info["guaranteed"]:
                posted = info["assignment"]
                self.assertEqual(len(set(posted.values())), len(posted))
                self.assertTrue(set(r.ROLES) <= posted.keys())
                self.assertTrue(p or "Player" not in posted.values())
            else:
                self.assertFalse(info["assignment"] or info["orders"])
                self.assertIsNone(info["withdrawals"])

        for m, h, l, gone in product(range(3), (False, True), (False, True), range(16)):
            result = r.watch(lessons=m, stair=h, light=l, shift=r.Shift(absent=gone))
            jobs = ((1, 2) if m == 2 else (1,), (1, 4) if m else (1,), (2, 4, 8))
            possible = any(len(set(people)) == 3 and not any(hand & gone for hand in people)
                           and oracle(*r.tide(h, l, 1 if not gone & 4 and 4 not in people else None))
                           for people in product(*jobs))
            self.assertEqual(result["guaranteed"], possible)

    def test_joint_margin_and_every_critical_volunteer(self):
        for m, h, l, p in product((1, 2), (False, True), (False, True), (False, True)):
            cases = {mask: r.watch(lessons=m, stair=h, light=l, player=p,
                                   shift=r.Shift(absent=mask)) for mask in range(16)}
            if cases[0]["guaranteed"]:
                failure = [mask for mask, case in cases.items() if not case["guaranteed"]]
                critical = [name for idx, name in enumerate(r.VOLUNTEERS) if 1 << idx in failure]
                self.assertEqual(cases[0]["critical"], critical)
                self.assertEqual(cases[0]["withdrawals"], min(bin(i).count("1") for i in failure) - 1)
        self.assertEqual((r.watch()["margin"], r.watch()["withdrawals"]), (1, 0))
        self.assertEqual(r.watch(stair=True)["withdrawals"], 1)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--hearing-witness":
        raw = subprocess.check_output([sys.argv[2], "--hearing-witness"], timeout=30)
        if json.loads(raw) != r.hearing_witness():
            raise SystemExit("G13 hearing witness mismatch")
        del sys.argv[1:]
        print("G13 hearing witness matches all three cases.")
    unittest.main()
