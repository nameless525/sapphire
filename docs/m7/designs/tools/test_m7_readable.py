"""D42. Direct Bronze Watch sightings, gear tolerance and the shared route.

Python 3.9+. --native PATH additionally checks an already built Rust control.
"""
from dataclasses import replace
from fractions import Fraction as F
from itertools import product
import json
from pathlib import Path
import sys
import unittest

if __package__:
    from .readable import owner as o, reference as ref, studio, summary
    from .readable.blackout import guaranteed
    from .readable.test_blackout import InterruptedExposure
    from .test_m7_lean_focus import Gameplay
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from readable import owner as o, reference as ref, studio, summary
    from readable.blackout import guaranteed
    from readable.test_blackout import InterruptedExposure
    from test_m7_lean_focus import Gameplay

r = o.rescue
C = ref.CASE
KIT, SELA, OREN = o.KIT, o.SELA, o.OREN


def worlds(**options):
    return tuple(o.opening(w, **options) for w in (r.WEST, r.EAST))


def edit(pair, index, **fields):
    signals = list(pair)
    signals[index] = replace(signals[index], **fields)
    return tuple(signals)


def interrupt(pair, start, stop, **fields):
    active, = pair[0].runs
    return edit(pair, 0, runs=(replace(active, end=start), replace(active, end=stop, **fields), active))


def first(**edits):
    (x, slit), far = C.slits
    return C._replace(slits=((x, slit._replace(**edits)), far))


def duration(scene, q, gear):
    window = ref.span(scene, q, gear)
    if not window:
        return F(0)
    a, b, _, _ = window
    return b - a


class PhysicalReads(unittest.TestCase):
    def test_whole_board_not_center_ray(self):
        point = C._replace(board=C.board._replace(hy=0, hz=0))
        corners = tuple(product((-1, 1), repeat=3))
        worst = [min(duration(room, 20, g) for g in corners) for room in (point, C)]
        self.assertEqual(worst, [F(1733, 127), F(971, 127)])
        self.assertGreater(worst[0], 12)
        self.assertLess(worst[1], 12)
        self.assertEqual(ref.brute(C), tuple(range(31, 63)))
        self.assertEqual(guaranteed(C), ((31, 62),))

    def test_move_the_start_but_hold_the_pose(self):
        g = (0, 1, -1)
        a, b, ca, cb = ref.span(C, 31, g)
        self.assertEqual((a, b, ca, cb), (F(3567, 127), F(15286, 381), False, False))
        self.assertGreater(b-a, 12)
        self.assertFalse(any(a < t and t+12 < b for t in range(49)))
        # Both extremes work. No common start works even at this one pose.
        earlier, later = [ref.span(C, 31, (board, 1, -1)) for board in (1, -1)]
        self.assertLess(earlier[1] - 12, later[0])
        logs, plan = o.replay(worlds(lean=31, gear=(0, 1000, -1000)))
        self.assertTrue(plan["guaranteed"])
        for log in logs:
            q, start, end = log[KIT]
            self.assertEqual((q, end-start), (31, 12))
            self.assertTrue(a < start < end < b)

    def test_author_boundaries(self):
        self.assertEqual(guaranteed(first(hz=156)), ((1, 127),))
        self.assertEqual(guaranteed(first(hz=157)), ((0, 127),))
        self.assertEqual(guaranteed(first(gz=61)), ((47, 47),))
        self.assertEqual(guaranteed(first(gz=62)), ())
        self.assertEqual(guaranteed(C._replace(dwell=18)), ((46, 47),))
        self.assertEqual(guaranteed(C._replace(dwell=19)), ())
        # A different lean at each observed corner would solve the wrong problem.
        adaptive = first(gz=70)._replace(right=260)
        self.assertEqual(guaranteed(adaptive), ())
        for g in product((-1, 1), repeat=3):
            pos = 140 + 105*g[1] - 10*g[2]
            q = round(F(pos*127, 380))
            self.assertTrue(ref.read(adaptive, q, g))

    def test_actual_play_can_surprise_in_both_directions(self):
        self.assertFalse(o.replay(worlds(lean=0))[1]["guaranteed"])
        self.assertTrue(o.replay(worlds(lean=0, gear=(0, -1000, 1000)))[1]["guaranteed"])
        self.assertFalse(o.replay(worlds(lean=0, gear=(0, 1000, -1000)))[1]["guaranteed"])
        # One tide with no shared sight cannot be decoded from silence.
        a = worlds(lean=0, gear=(0, -1000, 1000))[0]
        b = worlds(lean=0, gear=(0, 1000, -1000))[1]
        logs, plan = o.replay((a, b), notice=r.Notice(readable=15))
        self.assertEqual([sum(log) for log in logs], [14, 0])
        self.assertFalse(plan["guaranteed"])
        self.assertEqual(plan["orders"], [])
        self.assertRaisesRegex(o.Retry, "hidden tide", o.replay, (a, worlds(lean=31)[1]))

    def test_px1_action_canonicality_and_clipped_plateau(self):
        cut = o.Cut()
        for q in range(-127, 128):
            data = o.packet(cut, {KIT: q / 127})
            self.assertEqual(data, o.capture(q / 127))
            self.assertEqual(o.Run(60, data).controls(cut, KIT), {81: q})
            # Replay the same right rail as the existing PX1 wall control.
            self.assertAlmostEqual(Gameplay().step(data).head_mm, float(
                ref.eye(q, C._replace(left=380, right=120)) - 2000))
        for n in (92, 93):
            logs, plan = o.replay(worlds(lean=127, rails=n, gear=(0, 1000, -1000)))
            self.assertEqual(plan["guaranteed"], n == 93)
            self.assertEqual(sum(logs[0]), 14 if n == 93 else 0)
        pkt = o.capture(1)
        for malformed in (b"", pkt[:-1]+b"\x80", pkt[:-1], pkt[:10]+b"\1"+pkt[11:],
                          o.packet(replace(cut, generations=(5, 13, 1, 1)), {KIT: 1})):
            self.assertRaises(ValueError, o.Run(60, malformed).controls, cut, KIT)
        self.assertRaises(ValueError, o.opening, r.WEST, lean=-128)

    def test_raw_changes_merge_only_at_the_same_swept_pose(self):
        # Both poses stop at 120 mm. The valid exposure straddles the edit.
        pair = worlds(lean=127, rails=120)[0]
        run, = pair[0].runs
        def change(q):
            return edit(pair, 0, runs=(replace(run, end=31), replace(run, actions=o.capture(q/127))))
        self.assertIn(KIT, o.observe(change(43)[0], o.Cut(), KIT))
        self.assertNotIn(KIT, o.observe(change(39)[0], o.Cut(), KIT))


class OwnerBridge(unittest.TestCase):
    def test_lamp_field_and_freeze_do_not_sum_glimpses(self):
        def smoke(x):
            return o.field.Effect(o.field.SMOKE, (((7, 0), 64), ((7, 1), x), ((7, 2), -128)))
        self.assertTrue(o.optical(smoke(63)))
        self.assertFalse(o.optical(smoke(64)))
        for atom in (dict(lamp_q16=0), dict(smoke=smoke(64)), dict(frozen=KIT), dict(attending=12)):
            for tick, success in ((31, False), (21, True)):
                with self.subTest(tick=tick, atom=atom):
                    traces = tuple(interrupt(pair, tick, tick+1, **atom) for pair in worlds())
                    logs, plan = o.replay(traces, notice=r.Notice(readable=15))
                    self.assertEqual(plan["guaranteed"], success)
                    self.assertEqual(sum(logs[0]), 14 if success else 0)
        self.assertFalse(o.lit(C, 50267))
        self.assertTrue(o.lit(C, 50268))
        self.assertRaises(ValueError, o.field.Effect, o.field.SMOKE, (o.CLEAR.samples[0],)*2)
        self.assertRaises(o.Retry, o.optical, o.field.Effect(o.field.SMOKE, o.CLEAR.samples[:-1]))
        self.assertRaises(o.Retry, o.optical, o.field.Effect(o.field.FIELD, o.CLEAR.samples))
        self.assertRaises(o.Retry, o.optical, o.CLEAR, SELA | OREN)
        self.assertRaises(o.Retry, o.optical, o.RELAY_CLEAR, KIT)
        # A pending source on a no-carry control leaves the visible version
        # untouched. Publishing invalidates both proofs even at fixed poses.
        cut = o.Cut()
        revisions = (0, cut.optics, 0, 0, 0, cut.field)
        pending = o.field.opening(smoke(63), smoke(64), revisions, carry=False)
        self.assertEqual(pending, (smoke(63), smoke(64), revisions, set()))
        cloud, next_, revs, dirty = o.field.opening(*pending[:3])
        self.assertIsNone(next_)
        self.assertEqual(dirty, o.SAMPLES)
        self.assertEqual(revs, (0, cut.optics+1, 0, 0, 0, cut.field+1))
        new = replace(cut, optics=revs[1], field=revs[5])
        self.assertRaises(o.Retry, o.replay, worlds(), cut=new)
        covered = tuple(edit(pair, 0, runs=(replace(pair[0].runs[0], smoke=cloud),))
                        for pair in worlds(cut=new))
        self.assertFalse(o.replay(covered, cut=new)[1]["guaranteed"])

    def test_blackout_needs_an_interior_gear_check(self):
        for gear in product((-1000, 1000), repeat=3):
            sample = tuple(interrupt(pair, 31, 32, lamp_q16=0) for pair in worlds(gear=gear))
            self.assertTrue(o.replay(sample)[1]["guaranteed"])
        mid = tuple(interrupt(pair, 31, 32, lamp_q16=0) for pair in worlds())
        self.assertFalse(o.replay(mid)[1]["guaranteed"])
        self.assertEqual(guaranteed(C, ((31, 32),)), ())

    def test_both_carriers_need_current_local_readings(self):
        source = worlds()
        logs, plan = o.replay(source, notice=r.Notice(readable=0))
        self.assertEqual(plan["load_kg"], [80, 68])
        self.assertEqual(plan["assignment"], {"bell": "Kit", "winch": "Iva",
                                               "shelter": "Player", "survey": "Ren"})
        self.assertEqual(plan["orders"], [dict(observed="West", Sela="East", Oren="West"),
                                          dict(observed="East", Sela="West", Oren="East")])
        self.assertEqual([logs[0][i][0] for i in (KIT, SELA, OREN)], [47, 40, -40])
        for bit in (SELA, OREN):
            q = 33 if bit == SELA else -33  # below the relay's 100 mm threshold
            levels = {SELA: 40/127, OREN: -40/127, bit: q/127}
            missed = o.Run(60, o.packet(o.Cut(), levels), smoke=o.RELAY_CLEAR)
            traces = tuple(edit(pair, 1, runs=(missed,)) for pair in source)
            logs, plan = o.replay(traces)
            self.assertEqual(sum(logs[0]), 14 ^ bit)
            self.assertFalse(plan["guaranteed"])
        self.assertFalse(o.replay(source, heard_at=2)[1]["guaranteed"])
        for policy in (r.Notice(grants=(65535, 65535, 65535 ^ (1 << 7))),
                       r.Notice(understood=7), r.Notice(willing=False), r.Notice(verified=False),
                       r.Notice(epochs=(1, 1, 2)), r.Notice(frozen=(0, 4))):
            self.assertFalse(o.replay(source, notice=policy)[1]["guaranteed"])
        self.assertFalse(o.replay(source, shift=r.Shift(absent=4))[1]["guaranteed"])
        for cut, edge in product(range(3), (1, 6, 7)):
            grants = [65535]*3
            grants[cut] ^= 1 << edge
            # Ren → Kit must stay authorized at all cuts. Kit → Sela or
            # Kit → Oren is required on the second cut and at use.
            schedule = o.replay(source, notice=r.Notice(grants=tuple(grants)))[1]
            self.assertEqual(schedule["guaranteed"], cut == 0 and edge != 1)

    def test_tide_by_tide_receipts_and_independent_stair(self):
        def restrict(pair, mask):
            return tuple(replace(s, runs=(replace(s.runs[0], attending=mask),)) for s in pair)
        source = worlds()
        for a, b, light, stair in product(range(0, 16, 2), range(0, 16, 2), (False, True), (False, True)):
            traces = (restrict(source[0], a), restrict(source[1], b))
            _, plan = o.replay(traces, stair=stair, light=light)
            self.assertEqual(plan["guaranteed"], int(light) + int(stair) + int((a & b) == 14) >= 2)

    def test_no_partial_publish_and_rewind(self):
        source = worlds()
        prior = o.replay(source)
        west, east = source
        run, = west[0].runs
        for fault in (dict(carry=False), dict(confirmed=False), dict(smoke=o.field.Effect())):
            malformed = edit(west, 0, runs=(replace(run, end=59), replace(run, **fault)))
            self.assertRaises(o.Retry, o.replay, (malformed, east))
        self.assertRaises(o.Retry, o.replay, (edit(west, 0, runs=(replace(run, end=59),)), east))
        for key in ("branch", "epoch", "optics", "lamp", "field", "clip"):
            now = replace(o.Cut(), **{key: 300})
            self.assertRaises(o.Retry, o.replay, source, cut=now)
        self.assertRaises(o.Retry, o.replay, source, cut=replace(o.Cut(), generations=(5, 12, 2, 1)))
        for field in (dict(weak=r.EAST), dict(root=95), dict(occurrence=83), dict(beat=-1)):
            self.assertRaises(o.Retry, o.replay, (edit(west, 1, **field), east))
        rebased = replace(o.Cut(), branch=48)
        self.assertEqual(o.replay(worlds(cut=rebased), cut=rebased), prior)
        self.assertEqual(o.replay(source), prior)


class ReadableStudio(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.record = summary()

    def test_data_is_current_and_receipts_replay(self):
        data = studio.DATA.read_bytes()
        self.assertLess(len(data), 180*1024)
        self.assertEqual(data, studio.javascript(self.record).encode("utf-8"))
        self.assertEqual(json.loads(data.split(b"window.sapphireBronze = ", 1)[1][:-2]), self.record)
        for case in self.record["cases"]:
            episodes, args = studio.traces(case["id"])
            logs, plan = o.replay(episodes, **args)
            for key in ("orders", "guaranteed", "reason", "stair"):
                self.assertEqual(case[key], plan[key])
            for log in logs:
                self.assertEqual(len(log), len(case["receipts"]))
                for receipt in case["receipts"]:
                    bit = {"Kit": KIT, "Sela": SELA, "Oren": OREN}[receipt["name"]]
                    self.assertEqual(log[bit], (receipt["q"], F(*receipt["start"]), F(*receipt["end"])))
        self.assertEqual([c["id"] for c in self.record["cases"] if c["guaranteed"]],
                         ["clear", "smoke127", "early", "stair"])
        views = self.record["shutter"]["views"]
        self.assertEqual(len(views), 10)
        self.assertEqual([(v["half"], v["gear"]) for v in views if not v["read"]],
                         [(155, [-1, 15])])
        for v in views:
            scene = studio.blackout.shutter(v["half"])
            a, b, _, _ = ref.span(scene, 0, (F(*v["gear"]), 0))
            self.assertEqual((F(*v["entry"]), F(*v["exit"])), (a, b))
            if v["read"]:
                first, last = (F(*pair) for pair in v["witness"])
                self.assertEqual(last-first, 12)
                self.assertTrue(a < first < last < b and (last < 30 or first >= 31))

    def test_all_slider_poses_and_actual_limiting_edges(self):
        for room in self.record["rooms"]:
            scene = C._replace(left=room["left"], right=room["right"], slits=tuple(
                (x, ref.Panel(*panel)) for x, *panel in room["slits"]))
            self.assertEqual(len(room["poses"]), 255)
            for q, row in enumerate(room["poses"], -127):
                self.assertEqual(F(row[0], 127), ref.eye(q, scene) - 2000)
                self.assertEqual(F(*row[1:3]), min(duration(scene, q, g)
                                                    for g in product((-1, 1), repeat=3)))
                for start, gear, key in ((3, row[9:12], "bands"), (12, [0]*3, "nominal")):
                    a, b = F(*row[start:start+2]), F(*row[start+2:start+4])
                    i, j = row[start+4:start+6]
                    window = ref.span(scene, q, gear)
                    self.assertEqual(window, None if a >= b else (a, b, i == 0, j == 0))
                    if window:
                        for side, slot in enumerate((i, j)):
                            if slot:
                                target = scene._replace(slits=(scene.slits[slot-1],))
                                self.assertEqual(ref.span(target, q, (gear[0], gear[slot]))[side],
                                                 (a, b)[side])
                    self.assertEqual(any(l <= q <= h for l, h in room[key]), b-a > 12)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--native":
        if __package__:
            from .readable.native import verify
        else:
            from readable.native import verify
        verify(Path(sys.argv[2]).resolve())
    else:
        unittest.main()
