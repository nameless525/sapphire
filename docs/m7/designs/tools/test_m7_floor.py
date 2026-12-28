"""Adverse thermal-floor chronology, boot costs and per-generation reservations."""
from pathlib import Path
import sys
import unittest

if __package__:
    from . import m7_floor as f
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_floor as f

s, m = f.split, f.m


class Floor(unittest.TestCase):
    def test_controls_and_effects_match_the_sustained_heat_trace(self):
        trial = f.report()
        a = trial["order"]
        self.assertEqual(a, dict(slots=108000, controls=216000, rungs=(27000,)*4,
                                 fixed=54060, floor=53940, resets=5, max_output_holds=3,
                                 last_release=2160033, covered=33_356_113_920))
        for readings, covered in ((f.RAMP, a["covered"]), ((72,)*3600, 66_355_200_000)):
            control = f.steps.replay(tuple(n/100 for n in readings), paced=False)
            self.assertEqual(control[1:], (108000, 216000, covered))
        self.assertEqual(trial["boot"]["distinct"], 45)
        self.assertEqual(trial["candidate"]["loading"]["margin"], 1_103_590)
        self.assertEqual(trial["after_receipts"]["comfort_margin"], -646_222)
        self.assertEqual(trial["second_bank"]["fit"], 57)

    def test_one_sample_boot_has_no_4x_target_and_never_switches(self):
        trial = f.report()["boot_1x"]
        q = trial["price"]
        self.assertEqual((sum(f.boot_targets().values()), q["targets"]), (14_680_064,)*2)
        # Drop the backed pair and the measured 70% bank, hold the full set.
        self.assertEqual((q["removed_pair"], q["saved"]), (37_224_448, 29_605_888))
        self.assertEqual((q["loading"]["peak"], q["loading"]["margin"], q["loading"]["fit"],
                          q["loading"]["comfortable"]), (1_579_903_258, 30_709_478, 72, 0))
        self.assertEqual((q["settled"]["peak"], q["settled"]["comfortable"]), (1_439_394_074, 72))
        self.assertEqual((trial["after_receipts"]["peak"], trial["after_receipts"]["comfort_margin"]),
                         (1_430_972_698, 28_959_666))
        switch = f.price()
        for key in ("loading", "settled"):
            self.assertEqual(switch[key]["peak"]-q[key]["peak"], q["saved"])
        for kw in (dict(extra=30_709_478), dict(pressure=1_579_903_258)):
            self.assertEqual(f.boot_price(**kw)["loading"]["fit"], 72)
        for kw in (dict(extra=30_709_479), dict(pressure=1_579_903_257)):
            self.assertLess(f.boot_price(**kw)["loading"]["fit"], 72)
        # Only a row that holds the 4x pair may give it back. Rebuild the
        # switch rows without boot_rows() and compare every placement.
        plan = m.r.Route("grid", (80, 80, 6), "window", "fixed", pins=2)
        since = m.priced_rows(plan, pressure=m.r.ml.GUARD, extra=m.r.JOINT+m.RAW)
        settled = [r.peak+8_241_152+(2-r.old)*6_291_456 for r in since]
        rows = f.boot_rows(switch)
        kept = [r.memoryless and r.old == 0 for r in since]
        self.assertEqual((len(since), any(kept), all(kept)), (288, True, False))
        for key, cost in (("loading", switch["loading"]["peak"]-switch["settled"]["peak"]),
                          ("settled", 0)):
            self.assertEqual([p.peak for p in rows[key]],
                             [n+cost+14_680_064-7_061_504-(0 if k else 37_224_448)
                              for n, k in zip(settled, kept)])
        # A full hour of heat reaches every rung with the same targets.
        self.assertEqual(trial["hour"], dict(slots=99_000, controls=216_000, allocations=0,
                                             rungs=(27_000, 27_000, 27_000, 18_000)))
        fast = f.boot_hour(f.RAMP, f.boot_commands(f.RAMP, refresh_hz=120), refresh_hz=120)
        self.assertEqual(fast["slots"], 102_600)
        rows = tuple(f.boot_commands((72, 75, 81, 88, 88)))
        self.assertEqual([p.world[1] for p in rows],
                         [f.NATIVE, (1088, 512), (1088, 512), (1088, 512), (896, 416)])
        self.assertEqual(len({p.targets for p in rows}), 1)
        self.assertNotIn("resolve", rows[0].order)
        readings = (72, 75, 81, 88, 88)
        self.assertEqual(f.boot_hour(readings, rows)["slots"], 4*30+20)
        small = tuple((r, n) for (r, _), n in zip(rows[4].targets, f.image.planes().values()))
        for i, change in ((0, dict(samples=4)), (4, dict(targets=small)), (4, dict(changes=(1, 0, 0))),
                          (3, dict(changes=(0, 0, 1))), (1, dict(order=f.SEQUENCE)),
                          (4, dict(stride=2)), (0, dict(draws=rows[0].draws[1:]))):
            bad = rows[:i]+(rows[i]._replace(**change),)+rows[i+1:]
            self.assertRaises(ValueError, f.boot_hour, readings, bad)
        for bad in (rows[:-1], rows+rows[-1:], rows[::-1]):
            self.assertRaises(ValueError, f.boot_hour, readings, bad)

    def test_two_seconds_cooling_reversal_and_missing_forecast(self):
        for heat in (80, 88):
            records = (None, heat, heat, heat, None)+(72,)*11+(88,)*3
            rows = list(f._commands(records))
            self.assertEqual([(i, p.view, p.samples) for i, (p, x) in enumerate(rows) if x],
                             [(0, 1, 4), (1, 2, 4), (3, 3, 1), (15, 4, 4),
                              (16, 5, 4), (18, 6, 1)])
            self.assertEqual(f.replay(records, f.example(records))["floor"], 13*30)
            a, b = rows[3][0], rows[15][0]
            self.assertEqual(a.world, (((896, 1), (413, 1)), (896, 416),
                                       (((1, 2560), (1791, 2560)), ((1, 1180), (165, 236)))))
            self.assertEqual(a.internal, ((896, 416), (((1, 1792), (1791, 1792)),
                                                        ((1, 832), (825, 832)))))
            self.assertEqual(b.internal, (b.display, b.world[2]))
            self.assertEqual(a.order[3:6], tuple(k[1] for k in f.views.AA))
            self.assertNotIn("resolve", a.order)
            for p, _ in rows:
                programs = f.views.programs(p.samples, aperture=True)
                self.assertTrue(all(programs[k].samples == p.samples for k, *_ in p.draws))
        for bad in (None, (), (True,), (-1,), (.8,), (1 << 32,), (72,)*3601, [81]):
            self.assertRaises(ValueError, f.replay, bad, ())
        self.assertRaises(ValueError, f.replay, (72,), (), hour=True)

    def test_no_wait_no_alias_and_no_stale_epoch(self):
        path = (88,)*3
        t = tuple(f.example(path))
        self.assertEqual(f.replay(path, t)["max_output_holds"], 3)
        for i, change in [
                (0, dict(frame=False)), (3, dict(queue=2)), (0, dict(lease=True)),
                (0, dict(success=1)), (3, dict(success=False)), (2, dict(first_control=2)),
                (3, dict(version=1)), (2, dict(output=0)), (59, dict(command=t[60].command)),
                (60, dict(command=t[59].command)), (60, dict(reset=False)),
                (60, dict(cleared=False)), (61, dict(reset=True)), (61, dict(changes=(0,0,1))),
                (60, dict(changes=(1,0,0))), (60, dict(changes=(0,1,0))),
                (2, dict(changes=(0,False,0))), (1, dict(last_pin=1 << 64))]:
            self.assertRaises(ValueError, f.replay, path, t[:i]+(t[i]._replace(**change),)+t[i+1:])
        p = t[60].command
        for change in (dict(order=p.order[1:]), dict(internal=(f.NATIVE, p.world[2])),
                       dict(draws=p.draws[::-1]), dict(view=1), dict(samples=True),
                       dict(world=(((896, True), (413, 1)), *p.world[1:])),
                       dict(display=f.RESERVE), dict(draws=list(p.draws))):
            bad = t[60]._replace(command=p._replace(**change))
            self.assertRaises(ValueError, f.replay, path, t[:60]+(bad,)+t[61:])
        for bad in (t[1:], t+(None,), t[::-1], t[:-1]):
            self.assertRaises(ValueError, f.replay, path, bad)
        for i, change in [(1, dict(gpu_begin=t[0].gpu_end)), (0, dict(released=t[3].gpu_begin)),
                          (0, dict(fence=t[0].released)), (0, dict(last_pin=t[0].released)),
                          (0, dict(fence=18)), (0, dict(last_pin=18)), (0, dict(gpu_begin=19)),
                          (59, dict(gpu_end=t[60].gpu_begin)), (58, dict(released=t[61].gpu_begin))]:
            self.assertRaises(BufferError, f.replay, path, t[:i]+(t[i]._replace(**change),)+t[i+1:])

    def test_measured_descriptors_and_upload(self):
        data = (f.image.metal.HERE/"floor.csv").read_bytes()
        self.assertEqual(f._allocations(data), f.sizes())
        for before, after in [(b"msaa_color", b"msaa_depth"), (b",416,", b",413,"),
                              (b"RenderTarget", b"ShaderRead"), (b"Memoryless", b"Private"),
                              (b",183,", b",182,"), (b"2998272", b"100000"),
                              (b"Apple M5", b"Apple M4")]:
            self.assertIn(before, data)
            self.assertRaises(ValueError, f._allocations, data.replace(before, after, 1))
        self.assertRaises(ValueError, f._allocations, data.splitlines()[0])
        self.assertEqual(sum(f.minimum()), 6_914_048)
        self.assertEqual(sum(f.sizes().values()), 40_943_616)
        self.assertEqual(f.preload(), dict(source=180224, mapped=290816, reserve=475136,
                                           serial_us=12981, distinct_traffic=1052672))
        stress = f.overlap()
        self.assertEqual((stress["start"], stress["end"], stress["residual"]), (60, 116, 418720))
        self.assertEqual((stress["plus_edges"]["missed"], stress["plus_edges"]["peak"],
                          stress["plus_upload"]["missed"], stress["late_asset_misses"]),
                         (31, 60321376, 31, 55))

    def test_all_three_outputs_across_288_controls(self):
        priced = f.price()
        self.assertEqual((priced["bank"], priced["lut"], priced["native_output"]),
                         (7061504, 327680, 6291456))
        self.assertEqual((priced["one_native_bank"], priced["three_banks"],
                          priced["three_full_sets"]), (15007744, 44367872, 63242240))
        self.assertEqual((priced["standby"], priced["device_reserve"], priced["total_addition"]),
                         (7389184, 376832, 8241152))
        plan = m.r.Route("grid", (80, 80, 6), "window", "fixed", pins=2)
        since = m.priced_rows(plan, pressure=m.r.ml.GUARD, extra=m.r.JOINT+m.RAW)
        self.assertEqual(len(since), 288)
        self.assertEqual({r.old for r in since}, {0, 1, 2})
        # Independently reconstruct each release cut and original slab size.
        starts = (0, 166667, 300000, 366667, 833334, 1433334)
        releases = m.example_releases(m.timeline())
        count = 0
        peak = 0
        for index, (cut, batch) in enumerate(zip(starts, (7, 6, 1, 18, 24, 24))):
            count += batch
            old = sum(x.released >= cut for x in releases)
            allocated = count*m.STRIDE+(1+index)*m.v.IMAGE+m.g.NARROW
            peak = max(peak, allocated+old*(2 << 20)-46_776_320)
        self.assertEqual(allocated, 46_776_320)
        for key, cost in (("loading", peak), ("settled", 0)):
            # No sharing between any two simultaneous output pins, even if
            # there are fewer retired render generations at a cut.
            rows = [r._replace(peak=r.peak+8_241_152+(3-(1+r.old))*6_291_456+cost)
                    for r in since]
            self.assertEqual(priced[key], m.r.summary(rows))
        self.assertEqual(priced["loading"]["fit"], 72)
        self.assertEqual(priced["loading"]["comfortable"], 0)
        self.assertEqual(priced["settled"]["comfortable"], 57)

    def test_marginal_pressure_and_retirements(self):
        for kw in (dict(pressure=True), dict(copies=0), dict(extra=-1), dict(copies=4)):
            self.assertRaises(ValueError, f.price, **kw)
        a = f.price()["loading"]
        for kw in (dict(extra=a["margin"]), dict(pressure=a["peak"])):
            self.assertEqual(f.price(**kw)["loading"]["fit"], 72)
        for kw in (dict(extra=a["margin"]+1), dict(pressure=a["peak"]-1)):
            self.assertLess(f.price(**kw)["loading"]["fit"], 72)
        receipts = m.example_drains()
        paid = f.price(drains=receipts)
        self.assertEqual(paid["source_credit"], 8421376)
        # The rejected live switch misses comfort even after both receipts. The
        # 1x boot meets it, to one byte.
        self.assertEqual((paid["settled"]["comfortable"], paid["settled"]["comfort_margin"]), (68, -646222))
        boot = f.boot_price(drains=receipts, extra=28_959_666)["settled"]
        self.assertEqual((boot["comfortable"], boot["comfort_margin"]), (72, 0))
        self.assertLess(f.boot_price(drains=receipts, extra=28_959_667)["settled"]["comfortable"], 72)
        tie = f.price(drains=(receipts[0], receipts[1]._replace(released=m.FINISH)))
        self.assertEqual((tie["source_credit"], tie["settled"]["peak"]-paid["settled"]["peak"]),
                         (4210688, 4210688))
        old = m.example_releases(m.timeline())
        self.assertRaises(ValueError, f.price, releases=old[:-1])
        late = old[:-1]+(old[-1]._replace(released=m.FINISH),)
        self.assertEqual(f.price(releases=late)["settled"]["peak"], 1468999962+(2 << 20))

    def test_disjoint_period_bound(self):
        for key, pair, period in (("early", 145100252, 212316476), ("fixed", 146380252, 213596476)):
            rows = s.plan(s.permit(key))
            q = s.disjoint_bound(rows)
            # 16 second reads plus 64 MiB of private writes and 64 MiB
            # staging-source reads. Separate from the aggregate A/B copies.
            self.assertEqual(q["total"], 3718914368+16*4195214+2*(64 << 20))
            self.assertEqual((q["over"], q["worst_pair"], q["worst_period"]),
                             (500255520, pair, period))
            self.assertEqual(q["pair_floor"], (pair+1)//2)
            self.assertEqual(q["maximum_equal_other"], s.HI0+s.LIMIT-q["pair_floor"])
            self.assertGreater(q["pair_floor"], q["period_floor"])
            self.assertRaises(ValueError, s.disjoint_bound, rows[:-1])
            early = rows[1]._replace(ready=rows[1].proof.verified)
            self.assertRaises(ValueError, s.disjoint_bound, (rows[0], early)+rows[2:])

    def test_example_is_single_use_iterator(self):
        readings = (88,) * 3
        stream = f.example(readings)
        self.assertIs(iter(stream), stream)
        first = next(stream)
        self.assertIsInstance(first, f.Ticket)
        self.assertEqual(first.frame, 0)
        # A partially consumed stream must not take the RLE fast path.
        self.assertRaises(ValueError, f.replay, readings, stream)
        # A fresh stream succeeds via RLE and is exhausted afterward.
        fresh = f.example(readings)
        summary = f.replay(readings, fresh)
        self.assertEqual(summary["slots"], 90)
        self.assertRaises(StopIteration, next, fresh)
        self.assertEqual(list(fresh), [])
        self.assertRaises(ValueError, f.replay, readings, fresh)


if __name__ == "__main__":
    unittest.main()
