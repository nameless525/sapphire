"""Synthetic S98 arithmetic only. Run python3 -ISB designs/tools/test_m7_thermal_receipts.py."""
from dataclasses import replace
from fractions import Fraction
from hashlib import sha256
from pathlib import Path
import sys
import unittest

if __package__:
    from . import m7_thermal as m
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_thermal as m


def key(label):
    return sha256(label.encode("ascii")).digest()


def tape():
    data = bytearray(m.CONTROLS*m.STAMP.size)
    for i in range(m.CONTROLS):
        # Fake digests distinguish indices without a simulated game.
        m.STAMP.pack_into(data, i*m.STAMP.size, i*m.NS//60, (i+1).to_bytes(32, "little"))
    return bytes(data)


def synthetic(controls, hot, chip="SD8G2", hz=60, env=None, steady=False, panel=120, changes=None):
    name = env or ("adaptive" if hot else "native")
    native = panel//hz
    # Hand-written PX5 strides: MH on 120 Hz, then the two ML strides per panel.
    strides = (2, 3, 4) if chip in ("SD8G2", "A17P") else {60: (2, 3), 90: (3, 4), 120: (4, 5), 144: (4, 6)}[panel]
    r = m.Registration(key("frozen-"+chip), chip, panel, native, strides, 38 if hot else 25,
                       env or ("breeze" if hot else "native"), "synthetic",
                       *(key(name+tag) for tag in ("clock", "run", "replay", "policy", "sensors")))
    if changes is None:
        changes = (m.Change(0, panel, native, 0, 10000, False, key("normal")),)
        if hot and not steady:
            middle, low = (3, 4) if len(strides) == 3 else (native, native)
            changes += (m.Change(900*m.NS, panel, middle, 1, 8500, False, key("reduced")),
                        m.Change(1800*m.NS, panel, low, 3, 7000, True, key("reserve")))
    # Independent generator from whole-second starts, no use of the auditor's slots.
    work, displays = bytearray(), bytearray()
    sequence = 0
    ends = [c.at_ns//m.NS for c in changes[1:]]+[3600]
    for change, end in zip(changes, ends):
        second = change.at_ns//m.NS
        frames, rest = divmod((end-second)*panel, change.stride)
        assert not rest
        for i in range(frames):
            due = second*m.NS + i*change.stride*m.NS//panel
            count = second*60 + (i+1)*change.stride*60//panel
            sequence += 1
            work.extend(m.STAMP.pack(due, change.features))
            displays.extend(m.DISPLAY.pack(due, count, sequence, due+1000, 10, 2))
    def channel(boundary, *rows):
        return m.Stream(r.sensor_run, boundary, key("fixture-"+boundary),
                        tuple(m.Interval(a*m.NS, b*m.NS, x, y) for a, b, x, y in rows))

    sensors = m.Sensors(r.run, r.sensor_run, r.clock,
                        channel("soc", (0, 2700, 1000, 10), (2700, 3600, 3000, 10)),
                        channel("battery", (0, 3600, 2500, 30)),
                        channel("hotspot", (0, 900, 40000, 100), (900, 1800, 42000, 100),
                                (1800, 3600, 43700, 100)),
                        channel("throttle", (0, 3600, 0, 0)), False)
    expected = m.Expected(r, r.replay_run, r.policy_run, r.sensor_run, m.sensor_digest(r, sensors),
                          changes, controls, bytes(work))
    capture = m.Capture(r.run, r.clock, r.profile, changes, controls, expected.workload, bytes(displays), 0, 0)
    return r, expected, capture, sensors


def reuse(trial, name, value):
    """The same valid trial with one run id changed in every receipt that holds it."""
    r, e, c, s = trial
    r = replace(r, **{name: value})
    s = replace(s, run=r.run, sensor_run=r.sensor_run,
                **{k: replace(getattr(s, k), sensor_run=r.sensor_run)
                   for k in ("soc", "battery", "hotspot", "throttle")})
    e = replace(e, registration=r, replay_run=r.replay_run, policy_run=r.policy_run,
                sensor_run=r.sensor_run, sensor_digest=m.sensor_digest(r, s))
    return r, e, replace(c, run=r.run), s


def alter(raw, layout, index, **fields):
    values = list(layout.unpack_from(raw, index*layout.size))
    for n, value in fields.items():
        values[int(n[1:])] = value
    return raw[:index*layout.size]+layout.pack(*values)+raw[(index+1)*layout.size:]


class JoinedReceipts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.controls = tape()
        cls.hot = synthetic(cls.controls, True)

    def test_full_and_mixed_rates_keep_control_and_power_boundaries(self):
        a, b = m.pair(synthetic(self.controls, False), self.hot)
        self.assertEqual((a.scheduled, b.scheduled), (216000, 54000+36000+54000))
        self.assertEqual((a.issues, b.issues, b.model_target), ((), (), "n/a"))
        self.assertEqual(b.checkpoints_mc, (40100, 42100, 43800))
        self.assertEqual(b.soc, m.Energy(5400, 36, Fraction(3, 2), 1, 3, Fraction(5400, 144000)))
        self.assertEqual(b.battery, m.Energy(9000, 108, Fraction(5, 2), Fraction(5, 2),
                                           Fraction(5, 2), Fraction(9000, 144000)))
        self.assertEqual(a.soc.joules_per_display, Fraction(5400, 216000))
        self.assertEqual(m.audit(*synthetic(self.controls, False, "A17P", 40)).scheduled, 144000)
        low = m.audit(*synthetic(self.controls, True, "SD865", 30))
        self.assertEqual((low.scheduled, low.model_target, low.overall_target, low.hard_limit),
                         (108000, "open", "within", "within"))

    def test_three_trials(self):
        native, still = synthetic(self.controls, False), synthetic(self.controls, True, env="still")
        self.assertEqual(len(m.trio(native, self.hot, still)), 3)
        # A breeze run offered as the still-air run is refused.
        for bad in ((native, still, self.hot), (native, self.hot, self.hot)):
            self.assertRaises(ValueError, m.trio, *bad)
        # A run id of the breeze trial cannot return in a complete still-air trial.
        for name in ("run", "sensor_run", "replay_run", "policy_run"):
            again = reuse(still, name, getattr(self.hot[0], name))
            m.audit(*again)
            self.assertRaisesRegex(ValueError, "reused run", m.trio, native, self.hot, again)
        relabeled = replace(self.hot[0], environment="still")
        self.assertRaises(ValueError, m.trio, native, self.hot, (relabeled,)+self.hot[1:])
        for ambient, environment in ((25, "still"), (38, "native"), (38, None), (38, "Breeze")):
            bad = replace(self.hot[0], ambient=ambient, environment=environment)
            self.assertRaises(ValueError, m._profile, bad)

    def test_design_point_and_breeze_targets(self):
        still = synthetic(self.controls, True, "A14", 30, env="still")
        breeze = synthetic(self.controls, True, "A14", 30)
        # 38 C + 2.6 K/W of air path. ML takes 0.75 W SoC in the sun, MH 0.560 W.
        for chips, soc in ((("SD865", "A14"), Fraction(75, 100)), (("SD8G2", "A17P"), Fraction(56, 100))):
            point = 38 + Fraction(26, 10)*(soc + Fraction(145, 100))
            self.assertEqual({m.BREEZE[c] for c in chips}, {round(point, 2)*1000})
        # The model target needs one rate for the whole hour.
        high = [synthetic(self.controls, True, chip, 60, steady=True) for chip in ("SD8G2", "A17P")]
        for (r, e, c, s), value, error, wanted in (
                (still, 43850, 0, ("within", "within")), (still, 43850, 100, ("open", "open")),
                (still, 43951, 100, ("exceeded", "exceeded")), (breeze, 43720, 0, ("within", "within")),
                (breeze, 43721, 0, ("within", "exceeded")),
                *((x, 43230, 0, ("within", "within")) for x in high),
                *((x, 43231, 0, ("within", "exceeded")) for x in high)):
            rows = (m.Interval(0, m.HOUR, value, error),)
            new = replace(s, hotspot=replace(s.hotspot, rows=rows))
            result = m.audit(r, replace(e, sensor_digest=m.sensor_digest(r, new)), c, new)
            self.assertEqual((result.overall_target, result.model_target), wanted)

    def test_reserve_rates_owe_whole_refreshes_on_each_panel(self):
        # 45 minutes at the normal stride, then 15 in the last heat step: 20 fps
        # on 60 Hz panels, 22.5 on 90 Hz, 24 on 120 and 144 Hz.
        base = synthetic(self.controls, True, "A14", 30, env="still")[0]
        for panel, native, low, first, owed in ((60, 2, 3, 81000, 18000), (90, 3, 4, 81000, 20250),
                                                (120, 4, 5, 81000, 21600), (144, 4, 6, 97200, 21600)):
            r = replace(base, refresh_hz=panel, native_stride=native, strides=(native, low))
            at = 2700*m.NS
            steps = (m.Change(0, panel, native, 0, 10000, False, key("normal")),
                     m.Change(at, panel, low, 3, 7000, True, key("reserve")))
            m._profile(r)
            self.assertEqual([(b-a)//n for a, b, n in m._schedule(r, steps)], [first, owed])
            for patch in (dict(reserve=False, scale_bp=8500), dict(rung=2), dict(stride=low+1),
                          dict(refresh_hz=60 if panel != 60 else 120), dict(stride=float(low))):
                self.assertRaises(ValueError, m._schedule, r, (steps[0], replace(steps[1], **patch)))
            self.assertRaises(ValueError, m._schedule, replace(r, strides=(native,)), steps)
            for patch in (dict(strides=(native, low+1)), dict(native_stride=low), dict(strides=(low,)),
                          dict(refresh_hz=75), dict(refresh_hz=0), dict(strides=(native, native)),
                          dict(native_stride=float(native)), dict(chip="SD8G2")):
                self.assertRaises(ValueError, m._profile, replace(r, **patch))
        # MH shows 60, 40 and 30 fps on 120 Hz, 60 and 30 on 60 Hz, never 24 or 20.
        # It has no rate on a 90 or 144 Hz panel mode, so every stride is refused.
        mh = replace(base, chip="SD8G2", refresh_hz=120, native_stride=2, strides=(2, 3, 4))
        m._profile(mh)
        m._profile(replace(mh, refresh_hz=60, native_stride=1, strides=(1, 2)))
        for patch in (dict(strides=(2, 3, 4, 5)), dict(native_stride=4), dict(refresh_hz=60, native_stride=2),
                      *(dict(refresh_hz=hz, native_stride=n, strides=(n,)) for hz in (90, 144) for n in range(1, 7))):
            self.assertRaises(ValueError, m._profile, replace(mh, **patch))

    def test_a_90_hz_hour_at_22_5_fps_is_audited(self):
        whole = (m.Change(0, 90, 4, 3, 7000, True, key("reserve")),)
        late = (m.Change(0, 90, 3, 0, 10000, False, key("normal")),
                replace(whole[0], at_ns=2700*m.NS))
        for changes, slots in ((whole, 81000), (late, 81000+20250)):
            r, e, c, s = synthetic(self.controls, True, "A14", 30, env="still", panel=90, changes=changes)
            result = m.audit(r, e, c, s)
            self.assertEqual((result.scheduled, result.delivered, result.missed, result.issues),
                             (slots, slots, 0, ()))
            self.assertEqual((result.overall_target, result.model_target), ("within", "n/a"))
            self.assertEqual(result.soc.joules_per_display, Fraction(5400, slots))
            self.assertRaises(ValueError, m.audit, r, e, replace(c, displays=c.displays[:-1]), s)
            # The last frame but one ends at control 215,997. Same rate, wrong phase.
            wrong = alter(c.displays, m.DISPLAY, slots-2, f1=216000)
            self.assertRaises(ValueError, m.audit, r, e, replace(c, displays=wrong), s)
            for patch in (dict(refresh_hz=120), dict(stride=3)):
                other = c.changes[:-1]+(replace(c.changes[-1], **patch),)
                self.assertRaises(ValueError, m.audit, r, e, replace(c, changes=other), s)
        # 36 fps on 144 Hz has no modeled 30 fps point.
        fast = m.audit(*synthetic(self.controls, True, "A14", 36, panel=144, steady=True))
        self.assertEqual((fast.scheduled, fast.missed, fast.model_target), (129600, 0, "n/a"))

    def test_wrong_time_policy_or_work_at_identical_counts(self):
        r, e, c, s = self.hot
        for patch in (dict(at_ns=900*m.NS+50000000), dict(scale_bp=8600), dict(rung=True),
                      dict(features=key("foreign-policy")), dict(reserve=0)):
            changed = (c.changes[0], replace(c.changes[1], **patch), c.changes[2])
            self.assertRaises(ValueError, m.audit, r, e, replace(c, changes=changed), s)
        for field in ("workload", "controls"):
            other = alter(getattr(c, field), m.STAMP, 54000, f1=key("other"))
            self.assertRaises(ValueError, m.audit, r, e, replace(c, **{field: other}), s)
            wrong = alter(getattr(c, field), m.STAMP, 54000, f0=123)
            self.assertRaises(ValueError, m.audit, r, replace(e, **{field: wrong}),
                              replace(c, **{field: wrong}), s)
        # Same total control count with the wrong first 40 Hz phase.
        wrong = alter(c.displays, m.DISPLAY, 54000, f1=54002)
        self.assertRaises(ValueError, m.audit, r, e, replace(c, displays=wrong), s)
        self.assertRaises(ValueError, m.audit, r, e, replace(c, displays=c.displays[:-1]), s)

    def test_repeats_and_misses_stay_in_energy_denominator_accounting(self):
        r, e, c, s = self.hot
        data = alter(c.displays, m.DISPLAY, 1, f2=1)
        data = alter(data, m.DISPLAY, 2, f2=0, f3=0, f4=0)
        result = m.audit(r, e, replace(c, displays=data), s)
        self.assertEqual((result.scheduled, result.delivered, result.repeats, result.missed),
                         (144000, 143998, 1, 2))
        self.assertIn("missed presents", result.issues)
        self.assertEqual(result.soc.joules_per_display, Fraction(5400, 143998))
        self.assertEqual(result.soc.joules, 5400)
        self.assertIsNone(m._energy(s.soc.rows, 0).joules_per_display)
        late = alter(data, m.DISPLAY, 3, f2=3)
        old = m.audit(r, e, replace(c, displays=late), s)
        self.assertEqual((old.late, old.missed, old.delivered), (1, 3, 143998))
        self.assertEqual(old.battery, result.battery)
        for fields in (dict(f2=1), dict(f2=0), dict(f4=1001), dict(f3=0), dict(f0=0),
                       dict(f2=5), dict(f2=2**64-1)):
            wrong = alter(c.displays, m.DISPLAY, 3, **fields)
            self.assertRaises(ValueError, m.audit, r, e, replace(c, displays=wrong), s)

    def test_forged_or_unmatched_sources_and_missing_coverage(self):
        r, e, c, s = self.hot
        for patch in (dict(policy_run=r.run), dict(replay_run=r.sensor_run),
                      dict(sensor_run=r.replay_run), dict(replay_run=bytearray(r.replay_run))):
            self.assertRaises(ValueError, m.audit, r, replace(e, **patch), c, s)
        for patch in (dict(run=r.policy_run), dict(profile=m.ZERO), dict(clock=r.sensor_run),
                      dict(violations=False), dict(dropped=1)):
            self.assertRaises(ValueError, m.audit, r, e, replace(c, **patch), s)
        for patch in (dict(run=r.replay_run), dict(sensor_run=r.policy_run), dict(clock=m.ZERO),
                      dict(critical=0), dict(battery=s.soc)):
            self.assertRaises(ValueError, m.audit, r, e, c, replace(s, **patch))
        for k in ("hotspot", "battery", "soc", "throttle"):
            stream = getattr(s, k)
            a = stream.rows[0]
            for broken in (replace(stream, calibration=m.ZERO), replace(stream, sensor_run=r.policy_run),
                           replace(stream, rows=()), replace(stream, rows=(a,)+stream.rows),
                           replace(stream, rows=(replace(a, start=1),)+stream.rows[1:]),
                           replace(stream, rows=(replace(a, uncertainty=False),)+stream.rows[1:])):
                self.assertRaises(ValueError, m.audit, r, e, c, replace(s, **{k: broken}))
        self.assertRaises(ValueError, m.pair, self.hot, self.hot)
        self.assertRaises(ValueError, m.pair,
                          (replace(r, ambient=25, environment="native"), e, c, s), self.hot)

    def test_same_run_and_count_but_different_sensor_tape(self):
        r, e, c, s = self.hot
        x, y = s.soc.rows
        for rows in ((replace(x, value=x.value+1), y),
                     (replace(x, stop=x.stop+1), replace(y, start=y.start+1))):
            other = replace(s, soc=replace(s.soc, rows=rows))
            self.assertRaisesRegex(ValueError, "different sensor samples", m.audit, r, e, c, other)

    def test_critical_unknown_and_native_throttle(self):
        r, e, c, s = self.hot
        hot = s.hotspot
        for temp, status in ((44900, "within"), (45000, "open"), (45101, "exceeded")):
            rows = hot.rows[:2]+(replace(hot.rows[-1], value=temp),)
            new = replace(s, hotspot=replace(hot, rows=rows))
            result = m.audit(r, replace(e, sensor_digest=m.sensor_digest(r, new)), c, new)
            self.assertEqual(result.hard_limit, status)
            self.assertEqual(bool(result.issues), status != "within")
            self.assertEqual(result.overall_target, "exceeded")
        new = replace(s, critical=True)
        result = m.audit(r, replace(e, sensor_digest=m.sensor_digest(r, new)), replace(c, violations=1), new)
        self.assertEqual(result.issues, ("critical protection", "renderer violation"))
        r, e, c, s = synthetic(self.controls, False, "A14", 30)
        t = replace(s.throttle, rows=(m.Interval(0, m.HOUR, 1, 0),))
        new = replace(s, throttle=t)
        self.assertEqual(m.audit(r, replace(e, sensor_digest=m.sensor_digest(r, new)), c, new).issues,
                         ("native throttle",))
        changed = (replace(e.changes[0], scale_bp=9999),)
        self.assertRaises(ValueError, m.audit, r, replace(e, changes=changed),
                          replace(c, changes=changed), s)


if __name__ == "__main__":
    unittest.main()
