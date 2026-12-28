"""PX5 mobile-low command and pressure experiments. No silicon measurements.

Run with python3 -ISB designs/tools/test_m7_thermal_steps.py. Synthetic
headroom readings arrive once per foreground second. Critical protection
can stop the run between samples. This is the restriction arbiter, not an
Android service, PID tuning, or a substitute for the three physical S98 runs.
"""
from dataclasses import dataclass, replace
from fractions import Fraction
from functools import lru_cache
from math import isfinite
from pathlib import Path
import sys
import unittest

if __package__:
    from . import test_m7_thermal_fixed as fixed
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_thermal_fixed as fixed


NATIVE = 1280, 590
PROFILE = (fixed.RGBA, 4), (fixed.D32, 4), (fixed.RGBA, 1)
PROGRAMS = fixed.programs(4, compact=True)
# Protected cue, four equally sized optional sparks, one cosmetic FD4
# sigil. Author certifies independence and no effect on play or disclosure.
# Only this sigil uses the existing full-rate quad variant.
PACKETS = ("cue", "spark0", "spark1", "spark2", "spark3", "sigil")
KEEP = (PACKETS, PACKETS[:4] + ("sigil",), PACKETS[:4], PACKETS[:1])


@dataclass(frozen=True)
class Policy:
    rung: int
    reserve: bool

    def __post_init__(self):
        if (type(self.rung) is not int or not 0 <= self.rung <= 3 or
                type(self.reserve) is not bool or self.reserve and self.rung < 2):
            raise ValueError("invalid thermal policy")


class Governor:
    """Trial mapping. Two continuous seconds of serious heat unlock 70%.

    Load pressure alone descends one step per two seconds. Require ten
    continuous cool seconds per upward step, sixty when lifting a power
    restriction, with inherited 30 s redescents and bounded 8x backoff.
    ML never changes tier or the 60 Hz simulation clock. It shows 30 fps
    (36 on a 144 Hz panel) except in the 70% reserve at the last rung.
    See present_stride().
    """
    def __init__(self):
        self.state = Policy(0, False)
        self.second = -1
        self.hot = self.over = self.cool = self.restored = None
        self.reserve_cool = None
        self.backoff = 1
        self.power_hold = False
        self.stopped_at_ms = None

    def present_stride(self, refresh_hz):
        """Whole panel refreshes per frame. The reserve shows at most 24 fps,
        so 60 Hz panels show 20 and 120 Hz panels show 24, both evenly paced.
        Heat alone unlocks the reserve. Battery or load keeps the normal rate:
        30 fps on 60, 90 and 120 Hz panels. 144 Hz has no even 30 fps stride,
        so it shows 36 fps and never less than 30. The app asks for a 120 Hz
        mode first.
        """
        if type(refresh_hz) is not int or refresh_hz not in (60, 90, 120, 144):
            raise ValueError("unregistered panel")
        if self.state == Policy(3, True):
            return -(-refresh_hz // 24)
        return refresh_hz // 30

    def stop(self, at_ms):
        if type(at_ms) is not int or at_ms < max(0, self.second * 1000):
            raise ValueError("invalid protection timestamp")
        if self.stopped_at_ms is None:
            self.stopped_at_ms = at_ms

    def step(self, forecast, *, os=0, low_power=False, battery=100, over=False,
             room=True, fresh=True, skin_mc=38000):
        if self.stopped_at_ms is not None:
            raise RuntimeError("trial stopped")
        if (type(os) is not int or not 0 <= os <= 3 or type(battery) is not int
                or not 0 <= battery <= 100 or type(skin_mc) is not int
                or any(type(x) is not bool for x in (over, low_power, room, fresh))):
            raise ValueError("invalid platform signal")
        self.second += 1
        t = self.second
        if os == 3 or skin_mc > 45000:
            self.stop(t * 1000)
            raise RuntimeError("trial stopped")
        valid = fresh and (type(forecast) is int or
                           type(forecast) is float and isfinite(forecast)) and forecast >= 0
        heat = os
        if valid:
            heat = max(os, 3 if forecast >= .88 else 2 if forecast >= .80 else int(forecast > .72))
        power = 3 if battery < 10 else int(low_power)
        self.power_hold |= bool(power)
        self.hot = None if heat < 2 else t if self.hot is None else self.hot
        self.over = None if not over else t if self.over is None else self.over
        rung = self.state.rung
        demand = max(heat, power)
        if self.over is not None and t - self.over >= 2:
            demand = max(demand, min(3, rung + 1))
            self.over = t
        if demand > rung:
            if self.restored is not None and t - self.restored < 30:
                self.backoff = min(8, 2 * self.backoff)
                # M6 Ladder::go retains rose_at. Every further descent in
                # the same 30 s window doubles the hold, up to the cap.
            self.cool = None
            self.over = t if over else None
            rung = demand
        elif valid and not over and room and (demand < rung or rung == 0):
            if self.cool is None:
                self.cool = t
            elapsed = t - self.cool
            if rung and elapsed >= self.backoff * (60 if self.power_hold else 10):
                rung -= 1
                self.restored = self.cool = t
                self.power_hold = bool(power)
            elif not rung and elapsed >= 300:
                self.backoff = 1
        else:
            self.cool = None
        # A battery-only or load-only request can never enter the reserve.
        # Hold an already active thermal restriction until recovery.
        reserve = rung >= 2 and (self.state.reserve or
                                 (self.hot is not None and t - self.hot >= 2))
        # A continuing battery restriction may keep effects off at rung
        # three. Release the thermal scale reserve independently after cooling.
        if reserve and heat < 2 and valid and room and not over:
            if self.reserve_cool is None:
                self.reserve_cool = t
            if t - self.reserve_cool >= 10 * self.backoff:
                reserve = False
        else:
            self.reserve_cool = None
        self.state = Policy(rung, reserve)
        return self.state


@lru_cache(maxsize=16)
def _viewport_cached(policy, full):
    scale = 100 if full or not policy.rung else 70 if policy.reserve else 85
    logical = tuple(Fraction(n * scale, 100) for n in NATIVE)
    scissor = tuple(min(n, ((n * scale + 3199) // 3200) * 32) for n in NATIVE)
    # Clamp the bilinear footprint to fully covered texels. Border outside
    # these bounds is initialized independently on every resize.
    uv = tuple((Fraction(1, 2*n), Fraction(2*int(x)-1, 2*n)) for x, n in zip(logical, NATIVE))
    return logical, scissor, uv


def viewport(policy, *, full=False):
    """Unrounded world dimensions, outward scissor, clamped texel centers."""
    if type(policy) is not Policy or type(full) is not bool:
        raise ValueError("invalid viewport")
    return _viewport_cached(policy, full)


@lru_cache(maxsize=16)
def _draws_cached(policy, full):
    view = _viewport_cached(policy, full)
    # Same normalized screen bounds. Integral even widths at 85% and 70%.
    width = int(view[0][0] / 4)
    height = int(view[0][1] * 160 / NATIVE[1])
    draws = tuple((("VX4", "main." + projection + ".quad"), name, width, height)
                  for projection in ("light", "mask") for name in KEEP[policy.rung])
    return view, draws, sum(w * h for _, _, w, h in draws)


@dataclass(frozen=True)
class Frame:
    policy: Policy
    world: tuple
    display: tuple
    profile: tuple
    refresh: bool
    view_epoch: int
    draws: tuple
    lease: int
    # RT allocations, surface recreations and post-seal pipeline builds.
    changes: tuple = (0, 0, 0)

    @property
    def covered(self):
        return sum(width * height for _, _, width, height in self.draws)


def frame(policy, previous=None, *, full=False, lease=1):
    """Representative ordered subset of VX4 commands. Every quad is fully
    inside the world view, drawn once for RGB and once for world share.
    Measure raster positions, before tests. No MSAA multiplier, fill-time
    conversion or credit for work outside these draws.
    """
    if type(policy) is not Policy or type(full) is not bool:
        raise ValueError("invalid viewport")
    if (type(lease) is not int or lease < 1 or
            previous is not None and (type(previous) is not Frame or lease < previous.lease)):
        raise ValueError("missing or stale device lease")
    view, draws, _ = _draws_cached(policy, full)
    # Refresh means invalidate stale history and initialize borders. A
    # changed restriction also dirties any held view, even at unchanged size.
    refresh = (previous is None or previous.lease != lease
               or previous.world != view or previous.policy != policy)
    epoch = 1 if previous is None else previous.view_epoch + int(refresh)
    return Frame(policy, view, NATIVE, PROFILE, refresh, epoch, draws, lease)


def validate(packet, policy, previous=None, *, full=False, lease=1):
    expected = frame(policy, previous, full=full, lease=lease)
    if type(packet) is not Frame or any(
            not fixed.identical(getattr(packet, key), getattr(expected, key))
            for key in Frame.__dataclass_fields__):
        raise ValueError("changed attachment, output, ownership, coverage or command")
    if packet.changes != (0, 0, 0):
        raise ValueError("unsealed transition")
    for key, _, _, _ in packet.draws:
        if key not in PROGRAMS or PROGRAMS[key].samples != 4:
            raise ValueError("unsealed draw")


def photo(snapshot, current, *, drained, live=False, dirty=False, lease=1):
    """Within one device and lease. Caller invalidates on scene/camera edit.

    A changed epoch cancels an old snapshot even after a viewport reversal.
    """
    if (type(current) is not Frame or type(lease) is not int or lease < 1
            or type(current.lease) is not int or current.lease != lease
            or any(type(x) is not bool for x in (drained, live, dirty))
            or not fixed.identical(current.profile, PROFILE)
            or not fixed.identical(current.display, NATIVE)
            or not fixed.identical(current.changes, (0, 0, 0))
            or type(current.view_epoch) is not int or current.view_epoch < 1):
        raise ValueError("unqualified frame or missing photo evidence")
    canonical = frame(current.policy, full=current.world == viewport(current.policy, full=True),
                      lease=lease)
    if (not fixed.identical(current.world, canonical.world)
            or not fixed.identical(current.draws, canonical.draws)
            or type(current.refresh) is not bool):
        raise ValueError("invalid world viewport or command projection")
    if (not live and not dirty and type(snapshot) is Frame
            and all(fixed.identical(getattr(snapshot, key), getattr(current, key))
                    for key in Frame.__dataclass_fields__ if key != "refresh")):
        return "overlay"
    return "redraw" if drained else "defer"


def energy(intervals, *, seconds, delivered):
    """Single rail, consecutive (start ms, stop ms, mean mW) samples."""
    if type(seconds) is not int or seconds <= 0 or type(delivered) is not int or not 0 <= delivered <= seconds*30:
        raise ValueError("invalid elapsed time or delivered count")
    cursor = microjoules = 0
    for first, stop, mw in intervals:
        if (any(type(x) is not int for x in (first, stop, mw))
                or first != cursor or stop <= first or mw < 0):
            raise ValueError("missing or overlapping rail sample")
        microjoules += (stop-first) * mw
        cursor = stop
    if cursor != seconds * 1000:
        raise ValueError("incomplete rail")
    joules = Fraction(microjoules, 1000000)
    return joules, joules/seconds, joules/delivered if delivered else None


def replay(forecasts, *, native=False, refresh_hz=60, paced=True):
    """Scheduled slots at the panel stride and 60 controls per input second.

    Compare the exact control sequence, including ordered control IDs.
    This fixture never infers actual delivery, simulation hashes or watts.
    paced=False is the control without the reserve rate, 30 slots every second.
    """
    if refresh_hz not in (60, 120):
        raise ValueError("no whole slots in one second")
    clock = Governor()
    previous = None
    counts = [0] * 4
    slots = ticks = covered = 0
    verified = {}
    for forecast in forecasts:
        policy = clock.step(forecast)
        if native and policy.rung:
            raise ValueError("adaptive restriction in native trial")
        if previous is not None and previous.policy == policy:
            # Unchanged policy within the same lease: refresh=False, epoch unchanged.
            cov = verified[policy]
            if previous.refresh:
                previous = Frame(policy, previous.world, NATIVE, PROFILE, False,
                                 previous.view_epoch, previous.draws, 1)
        else:
            packet = frame(policy, previous)
            validate(packet, policy, previous)
            cov = verified.get(policy)
            if cov is None:
                cov = _draws_cached(policy, False)[2]
                verified[policy] = cov
            previous = packet
        # No configuration change within this constant second. The panel shows
        # whole slots and the 60 sequential controls never follow the display.
        shown = refresh_hz // clock.present_stride(refresh_hz) if paced else 30
        slots += shown
        ticks += 60
        counts[policy.rung] += shown
        covered += shown * cov
    if ticks != 216000 or native and slots != 108000:
        raise ValueError("incomplete hour")
    return counts, slots, ticks, covered


class ThermalSteps(unittest.TestCase):
    def test_frozen_boot_and_both_command_projections(self):
        self.assertEqual(fixed.audit(PROGRAMS, 4, compact=True), 45)
        self.assertEqual(len(set(PROGRAMS.values()) | set(fixed.programs(1, compact=True).values())), 61)
        for full, expected in ((True, (614400, 512000, 409600, 102400)),
                               (False, (614400, 369920, 200704, 50176))):
            previous = None
            for rung in range(4):
                p = Policy(rung, rung >= 2)
                packet = frame(p, previous, full=full)
                validate(packet, p, previous, full=full)
                self.assertEqual(packet.covered, expected[rung])
                self.assertEqual(packet.display, (1280, 590))
                self.assertEqual(packet.world[0][0]*590, packet.world[0][1]*1280)
                self.assertEqual(packet.world[1], NATIVE if full else
                                 (NATIVE, (1088, 512), (896, 416), (896, 416))[rung])
                self.assertEqual([key for _, key, _, _ in packet.draws].count("cue"), 2)
                previous = packet
        for change in (dict(changes=(1,0,0)), dict(changes=(0,1,0)), dict(changes=(0,0,1)),
                       dict(profile=((fixed.RGBA, 1),)), dict(display=(896, 416)),
                       dict(draws=packet.draws[:-1]), dict(refresh=False)):
            with self.assertRaises(ValueError):
                validate(replace(packet, **change), p, full=full)

    def test_hour_schedule_keeps_native_and_adaptive_separate(self):
        native = replay([.72]*3600, native=True)
        forecasts = [.72]*900 + [.75]*900 + [.81]*900 + [.88]*900
        adaptive = replay(forecasts)
        self.assertEqual(native, ([108000, 0, 0, 0], 108000, 216000, 614400*108000))
        # Fifteen minutes in the last rung owe 20 fps on 60 Hz and 24 on 120 Hz.
        self.assertEqual(adaptive[:3], ([27000]*3 + [18000], 99000, 216000))
        fast = replay(forecasts, refresh_hz=120)
        self.assertEqual(fast[:3], ([27000]*3 + [21600], 102600, 216000))
        # Two seconds of serious heat before the 70% reserve is available.
        for result, reserve in ((adaptive, 18000), (fast, 21600)):
            self.assertEqual(result[3], 27000*(614400+369920+200704) + reserve*50176 +
                             60*(8*272*136 - 200704))
        self.assertRaises(ValueError, replay, forecasts, refresh_hz=90)
        for series in ([.72]*3599, [.73]*3600):
            with self.assertRaises(ValueError):
                replay(series, native=True)

    def test_reserve_paces_whole_refreshes_and_only_heat_reaches_it(self):
        g = Governor()
        cool = [g.present_stride(hz) for hz in (60, 90, 120, 144)]
        for _ in range(3):
            g.step(.88)
        self.assertEqual(g.state, Policy(3, True))
        hot = [g.present_stride(hz) for hz in (60, 90, 120, 144)]
        self.assertEqual((cool, hot), ([2, 3, 4, 4], [3, 4, 5, 6]))
        self.assertEqual([Fraction(hz, k) for hz, k in zip((60, 90, 120, 144), cool)], [30, 30, 30, 36])
        rates = [Fraction(hz, k) for hz, k in zip((60, 90, 120, 144), hot)]
        self.assertEqual(rates, [20, Fraction(45, 2), 24, 24])
        # An hour at one rate owes these slots in S98.
        self.assertEqual([3600*x for x in rates], [72000, 81000, 86400, 86400])
        battery, load, serious = Governor(), Governor(), Governor()
        for _ in range(9):
            battery.step(.1, battery=9)
            load.step(.1, over=True)
            serious.step(.81)
        self.assertEqual((battery.state, load.state, serious.state),
                         (Policy(3, False), Policy(3, False), Policy(2, True)))
        for g in (battery, load, serious):
            self.assertEqual([g.present_stride(hz) for hz in (60, 90, 120, 144)], cool)
        for bad in (59, 0, 60., True):
            self.assertRaises(ValueError, serious.present_stride, bad)

    def test_polarity_load_battery_and_missing_forecast(self):
        g = Governor()
        self.assertEqual([g.step(x).rung for x in (.72, .721, .8, .88, 1.13)], [0,1,2,3,3])
        self.assertTrue(g.state.reserve)
        for value in (float("nan"), float("inf"), None, -1):
            for _ in range(65):
                self.assertEqual(g.step(value), Policy(3, True))
        g = Governor()
        self.assertEqual([g.step(.1, over=True).rung for _ in range(7)], [0,0,1,1,2,2,3])
        self.assertFalse(g.state.reserve)
        g = Governor()
        self.assertEqual(g.step(.1, battery=10), Policy(0, False))
        self.assertEqual(g.step(.1, battery=9), Policy(3, False))
        for _ in range(60):
            self.assertEqual(g.step(.1), Policy(3, False))
        self.assertEqual(g.step(.1), Policy(2, False))
        self.assertEqual(g.step(None, os=2), Policy(2, False))
        g = Governor()
        for _ in range(3):
            g.step(.88)
        for _ in range(11):
            g.step(.1, battery=9)
        self.assertEqual(g.state, Policy(3, False))

    def test_sustained_and_recovery_with_backoff(self):
        g = Governor()
        self.assertEqual([g.step(.8).reserve for _ in range(3)], [False, False, True])
        for _ in range(30):
            g.step(.1, fresh=False)
            g.step(.1, room=False)
        for _ in range(10):
            self.assertEqual(g.step(.1), Policy(2, True))
        self.assertEqual(g.step(.1), Policy(1, False))
        g.step(.8)
        self.assertEqual(g.backoff, 2)
        for _ in range(20):
            self.assertEqual(g.step(.1).rung, 2)
        self.assertEqual(g.step(.1).rung, 1)
        for _ in range(320):
            g.step(.1)
        self.assertEqual((g.state.rung, g.backoff), (0, 1))

    def test_interrupted_photo_and_critical_stop(self):
        g = Governor()
        a = frame(g.step(.1))
        held = frame(g.step(.1), a)
        hot = frame(g.step(.81), held)
        self.assertFalse(held.refresh)
        self.assertTrue(hot.refresh)
        self.assertEqual(photo(a, held, drained=False), "overlay")
        self.assertEqual(photo(held, hot, drained=False), "defer")
        self.assertEqual(photo(held, hot, drained=True), "redraw")
        restored = frame(a.policy, hot)
        self.assertEqual(restored.world, a.world)
        self.assertEqual(photo(a, restored, drained=False), "defer")
        self.assertEqual(photo(held, held, drained=True, live=True), "redraw")
        self.assertEqual(photo(held, held, drained=False, dirty=True), "defer")
        # A restored device may restart the local view counter at one.
        resumed = frame(a.policy, lease=2)
        self.assertEqual(a.view_epoch, resumed.view_epoch)
        self.assertEqual(photo(a, resumed, drained=False, lease=2), "defer")
        self.assertTrue(frame(a.policy, a, lease=2).refresh)
        self.assertRaises(ValueError, photo, a, a, drained=True, lease=2)
        self.assertRaises(ValueError, validate, resumed, a.policy, lease=1)
        invalid = replace(a, draws=a.draws[:-1])
        self.assertRaises(ValueError, photo, invalid, invalid, drained=True)
        g.stop(2001)
        with self.assertRaises(RuntimeError):
            g.step(.1)
        self.assertEqual(g.stopped_at_ms, 2001)
        for signal in (dict(os=3), dict(skin_mc=45001)):
            with self.assertRaises(RuntimeError):
                Governor().step(.1, **signal)

    def test_repeated_descents_within_last_restoration_window(self):
        for gap, expected in ((29, (2, 2, 2)), (30, (1, 1, 1)), (1, (2, 4, 8))):
            g = Governor()
            g.step(.75)
            for _ in range(11 + gap - 1):
                g.step(.1)
            self.assertEqual(g.state, Policy(0, False))
            for heat, factor in zip((.75, .8, .88), expected):
                g.step(heat)
                self.assertEqual(g.backoff, factor)

    def test_photo_requires_matching_profile_and_verified_drain(self):
        active = frame(Policy(0, False))
        for kw in (dict(view_epoch=True), dict(display=(1280, 591)), dict(changes=(0, 0, 1)),
                   dict(profile=((fixed.RGBA, 1),)), dict(draws=())):
            self.assertEqual(photo(replace(active, **kw), active, drained=False), "defer")
        for value in (1, "pending", None):
            with self.assertRaises(ValueError):
                photo(None, active, drained=value)
        with self.assertRaises(ValueError):
            photo(active, replace(active, view_epoch=True), drained=True)

    def test_separate_rail_and_guard_controls(self):
        self.assertEqual(energy([(0, 500, 1000), (500, 2000, 2000)], seconds=2, delivered=50),
                         (Fraction(7,2), Fraction(7,4), Fraction(7,100)))
        self.assertIsNone(energy([(0, 1000, 1200)], seconds=1, delivered=0)[2])
        with self.assertRaises(ValueError):
            energy([(0, 999, 1)], seconds=1, delivered=30)
        # A standby target is still charged even when no draw references it.
        plans = dict(reuse=True, lists=fixed.h.Lists(80,1,1))
        self.assertEqual(fixed.pressure(**plans), 1596827930)
        self.assertEqual(fixed.pressure(**plans, switch=True), 1640425754)
        self.assertLess(fixed.pressure(**plans), fixed.h.ml.GUARD)
        self.assertGreater(fixed.pressure(**plans, switch=True), fixed.h.ml.GUARD)

    def test_thermal_straddling_checkpoint_intervals(self):
        if __package__:
            from . import m7_thermal as thermal
        else:
            import m7_thermal as thermal
        key = lambda s: bytes([s]) * 32
        reg = thermal.Registration(
            key(1), "SD8G2", 120, 2, (2, 3, 4), 38, "breeze", "synthetic",
            key(2), key(3), key(4), key(5), key(6),
        )
        ns = thermal.NS
        # Sensor intervals straddling both 900 s and 1800 s checkpoints.
        rows = (
            thermal.Interval(0, 899 * ns + 700_000_000, 40000, 100),
            thermal.Interval(899 * ns + 700_000_000, 900 * ns + 800_000_000, 41500, 100),
            thermal.Interval(900 * ns + 800_000_000, 1799 * ns + 500_000_000, 42000, 100),
            thermal.Interval(1799 * ns + 500_000_000, 1800 * ns + 500_000_000, 43000, 100),
            thermal.Interval(1800 * ns + 500_000_000, thermal.HOUR, 43600, 100),
        )
        peaks, hard, overall, model = thermal._temperatures(reg, rows, {60, 40, 30})
        self.assertEqual(peaks, (41600, 43100, 43700))
        self.assertEqual((hard, overall, model), ("within", "within", "n/a"))
        # Single interval spanning the entire hour straddles both 900 s and 1800 s.
        single = (thermal.Interval(0, thermal.HOUR, 42500, 50),)
        self.assertEqual(thermal._temperatures(reg, single, {60})[0], (42550, 42550, 42550))
        # Incomplete stream still raises missing checkpoint boundary.
        with self.assertRaisesRegex(ValueError, "missing checkpoint boundary"):
            thermal._temperatures(reg, rows[:-1], {60})


if __name__ == "__main__":
    unittest.main()
