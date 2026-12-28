"""Independent references for the conditional capacity candidates."""
from itertools import combinations_with_replacement, product
from pathlib import Path
import random
import sys
import unittest

if __package__:
    from . import m7_headroom as h, test_m7_locked as kernel, test_m7_locked_service as fixed
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_headroom as h
    import test_m7_locked as kernel
    import test_m7_locked_service as fixed

ml, service, work, journal = h.ml, h.service, h.locked, h.incident


def worst(**kw):
    return max((r for r in ml.placements(**kw) if r.geometry_ok and r.tier_ok),
               key=lambda r: r.peak)


class AttachmentTests(unittest.TestCase):
    def test_portal_holds_on_the_joint_thermal_profile(self):
        if __package__:
            from . import m7_grid_transfer as grid
        else:
            import m7_grid_transfer as grid
        survey = h.metal.survey(h.metal.checked(h.metal.HERE/"apple_m5.csv",
                                                h.metal.PINS["apple_m5.csv"]))
        atlas = survey["bloom_rgba16_m0"]
        parent = survey["bloom_rgba16_chain"]
        depth = survey["ml_portal_depth"]
        # They can carry the same aperture color but have different
        # immutable descriptors. A one-level view still pins its parent.
        self.assertEqual(atlas.descriptor, parent.descriptor[:6]+("1",)+parent.descriptor[7:])
        self.assertEqual((atlas.allocated, parent.allocated, depth.allocated),
                         (1654784, 2342912, 835584))
        for n in (1, 4):
            programs = grid.floor.views.programs(n, aperture=True)
            self.assertEqual(programs["17A", "portal.hero"].depth[0], depth.descriptor[1])
            for role in (("17A", "portal.hero"), ("17D", "down"), ("17D", "up")):
                self.assertEqual(programs[role].targets[0][0], parent.descriptor[1])
            # Soft particles take the full-rate path. All three private
            # soft attachments stay in the reserve on every scale.
            for projection in ("light", "mask"):
                key = programs["VX4", f"main.{projection}.soft"]
                self.assertEqual((key.samples, key.targets[0][0]), (n, parent.descriptor[1]))
            if n == 4:
                self.assertEqual(programs["17B", "main.fringe"].mask, "explicit4")
        costs = dict(zip(h.TARGETS+h.AUX, h.sizes(True)))
        self.assertEqual(sum(costs[t] for t in ("ml_near", "ml_trans", "ml_soft_depth")), 1114112)
        row = worst()
        trace = h.ordered(row, extended=True)
        ordered = h.assess(row, trace=trace, extended=True)
        # Only the first generation's final mip use extends to the next
        # clear. Reprice the entire texture object, never its M0 payload.
        stale = tuple(u._replace(last=10) if u.target == "bloom_rgba16_chain"
                      and u.generation == 0 else u for u in trace)
        self.assertEqual(h.assess(row, trace=stale, extended=True).peak-ordered.peak,
                         parent.allocated)
        # Separate sensitivities. Reserve one extra object/set in advance
        # in ALL placements. Neither a late allocation nor a waiver for an
        # invalid command. Both source drains can affect settlement only.
        receipts = grid.m.example_drains()
        for fee, fits, margin, comfortable in (
                (0, 72, 1103590, 68),
                (atlas.allocated, 68, -551194, 62),
                (parent.allocated, 66, -1239322, 60),
                (atlas.allocated+depth.allocated, 66, -1386778, 60)):
            quote = grid.floor.price(extra=fee, drains=receipts)
            self.assertEqual((quote["loading"]["fit"], quote["loading"]["margin"],
                              quote["settled"]["comfortable"]), (fits, margin, comfortable))
            packed = grid.quote(floor_banks=1, extra=fee, drains=receipts)
            self.assertEqual((packed["loading"]["fit"], packed["loading"]["margin"],
                              packed["settled"]["comfortable"]), (72, 17716966-fee, 72))

    def test_original_controls_and_all_replacements(self):
        expected = {
            "unchanged": (55, 4, 1693624602),
            "ordered": (70, 4, 1610836250),
            "lists_only": (66, 13, 1646831898),
            "both": (72, 17, 1564043546),
            "both_one_delayed": (72, 17, 1569515802),
            "both_all_wide_live": (46, 0, 1670474010),
            "extended": (72, 21, 1549494554),
            "extended_one_delayed": (72, 21, 1554966810),
        }
        rows = h.matrix()
        self.assertEqual(rows.keys(), expected.keys())
        for name, r in rows.items():
            self.assertEqual((r["total"], r["eligible"]), (288, 72))
            self.assertEqual((r["fit"], r["comfort"], r["worst"]), expected[name])
        for r in ml.placements():
            out = h.assess(r, trace=h.ordered(r))
            # The current memoryless pair cannot absorb even a single old
            # backed pair. Only additional old pairs can reuse the first.
            pairs = max(0, r.old - int(r.memoryless))
            gross = pairs * 37224448 + r.old * (3342336 + 835584)
            self.assertEqual(r.peak - out.peak, max(0, gross - ml.PAGE))
            # Two sets of bloom return targets stay private on this route. Only the
            # largest union, backed or memoryless, then misses the guard.
            largest = r.old == 2 and r.queue == "both" and r.clip_copy and not r.shared
            self.assertEqual(out.fits, r.geometry == 45 and r.textures == 400 and not largest)
            if not r.memoryless and out.fits:
                independent = h.geo.peak(old_targets=r.old, shared=r.shared,
                                         clips=r.clip_copy, queue=r.queue)
                self.assertEqual(h.assess(r, lists=h.Lists(80, 0, 0)).peak, independent)

    def test_sampled_auxiliaries_need_all_readers_and_exact_mip_lifetimes(self):
        self.assertEqual(h.sizes(True)[4:], (3342336, 2342912, 475136, 425984, 262144, 425984))
        for row in ml.placements():
            trace = h.ordered(row, extended=True)
            self.assertEqual(len(trace), 10 * (row.old+1) - 2*row.memoryless)
            self.assertEqual(sum(u.target in h.AUX for u in trace), 6*(row.old+1))
            simple = h.assess(row, trace=h.ordered(row))
            more = h.assess(row, trace=trace, extended=True)
            self.assertEqual(simple.peak-more.peak, 7274496 * row.old)
            # Every sampled target retained. The declared alternative then
            # costs the same as the four-target trial, with no new credit.
            held = [u._replace(private=False) if u.target in h.AUX else u for u in trace]
            self.assertEqual(h.assess(row, trace=held, extended=True), simple)
        extra = 2*(13008896 + 15578240)
        control = worst(extra=extra)
        trace = h.ordered(control, extended=True)
        for missing in (None, h.ordered(control), trace[:-1]):
            with self.assertRaises(ValueError):
                h.assess(control, trace=missing, extended=True, extra=extra)
        options = dict(extended=True, extra=extra)
        # A delayed source pair and wide buffer together miss the guard. The case
        # fits once that pair retires, and has more space without the wide buffer.
        refused, limit, drained = (h.Lists(80, 1, 1), h.Lists(80, 1, 0), h.Lists(80, 0, 0))
        margins = [h.assess(control, trace=trace, lists=x, **options).margin
                   for x in (refused, limit, drained)]
        self.assertEqual(margins, [-1528346, 2665958, 3943910])
        costs = dict(zip(h.AUX, h.sizes(True)[4:]))
        lost = {}
        for target in h.AUX:
            # One final copy or late mip use reaches the first clear in B.
            jobs = [u._replace(last=10) if u.target == target and u.generation == 0 else u
                    for u in trace]
            quotes = [h.assess(control, trace=jobs, lists=x, **options) for x in (refused, limit, drained)]
            self.assertEqual([q.margin for q in quotes], [m - costs[target] for m in margins])
            self.assertFalse(quotes[0].fits)
            self.assertTrue(quotes[2].fits)
            lost[target] = quotes[1].fits
        self.assertEqual([t for t in h.AUX if not lost[t]], ["ml_p03"])
        self.assertEqual(margins[2] - max(costs.values()), 601574)

    def test_inclusive_lifetimes_exhaustive_three_generations(self):
        base = worst()
        prices = (24510464, 12713984, 3342336, 835584)
        self.assertEqual(h.sizes(), prices)
        # All four resources live through the last specified read. A same
        # index write on another pass cannot discard an existing last reader.
        intervals = list(combinations_with_replacement(range(4), 2))
        for spans in product(intervals, repeat=3):
            trace = tuple(u._replace(first=spans[u.generation][0], last=spans[u.generation][1])
                          for u in h.ordered(base))
            peak = max(sum(lo <= t <= hi for lo, hi in spans) for t in range(4))
            slots, saving = h.color(base, reversed(trace))
            self.assertEqual(saving, (3-peak)*sum(prices))
            # Write a distinct token for every clear, then check every
            # subsequent observation against an independent private target.
            contents = {}
            for t in range(4):
                for u in trace:
                    if u.first == t:
                        contents[slots[u.target, u.generation]] = (u.target, u.generation)
                for u in trace:
                    if u.first <= t <= u.last:
                        self.assertEqual(contents[slots[u.target, u.generation]], (u.target, u.generation))

    def test_missing_and_unsafe_leases_have_no_credit(self):
        base = worst()
        trace = h.ordered(base)
        for flag in (dict(queue=2), dict(device_epoch=2), dict(fresh=False),
                     dict(private=False), dict(last=10)):
            jobs = (trace[0]._replace(**flag), *trace[1:])
            broken = h.assess(base, trace=jobs)
            self.assertFalse(broken.fits)
            self.assertEqual(broken.peak - h.assess(base, trace=trace).peak, h.sizes()[0])
        for change in (dict(first=10), dict(last=1 << 64), dict(fresh=1),
                       dict(generation=True), dict(target="resolve"), dict(queue=1.0)):
            with self.assertRaises(ValueError):
                h.assess(base, trace=(trace[0]._replace(**change), *trace[1:]))
        for missing in ((), trace[:-1], trace[1:]+trace[1:2], trace*2):
            with self.assertRaises(ValueError):
                h.assess(base, trace=missing)
        for bad in (h.Lists(True, 0, 0), h.Lists(0, 1, 0), h.Lists(81, 0, 0), h.Lists(80, 0, 3)):
            with self.assertRaises(ValueError):
                h.assess(base, lists=bad)
        for repeated in (h.assess(base, trace=trace), h.assess(base, lists=h.Lists(0, 0, 1))):
            with self.assertRaises(ValueError):
                h.assess(repeated, trace=trace)

    def test_direct_helpers_validate_before_expanding_generations(self):
        base = worst()

        def unread():
            self.fail("invalid control consumed its attachment trace")
            yield

        for change in (dict(old=True), dict(old=-1), dict(old=3), dict(memoryless=0),
                       dict(queue="unknown"), dict(geometry=0), dict(peak=base.peak-1)):
            bad = base._replace(**change)
            with self.assertRaises(ValueError):
                tuple(h.required(bad))
            with self.assertRaises(ValueError):
                h.ordered(bad)
            with self.assertRaises(ValueError):
                h.color(bad, unread())
        for invalid in (0, 1, 1.0, None, []):
            with self.assertRaises(ValueError):
                h.sizes(invalid)
            with self.assertRaises(ValueError):
                h.color(base, unread(), extended=invalid)
        with self.assertRaises(ValueError):
            h.color(base, None)

    def test_bounded_reader_and_no_second_credit_after_serialization(self):
        extra = 80*ml.MIB
        row = worst(extra=extra)
        trace = h.ordered(row)
        def infinite():
            yield from trace
            yield trace[-1]
            self.fail("trace parser crossed its limit")
        with self.assertRaises(ValueError):
            h.assess(row, trace=infinite(), extra=extra)
        out = h.assess(row, trace=trace, extra=extra)
        self.assertFalse(out.fits)
        for charge in (0, extra, True, extra+1):
            with self.assertRaises(ValueError):
                h.assess(ml.Placement(*out), trace=trace, extra=charge)

    def test_exact_pressure_and_old_resources(self):
        # Four shared targets alone miss the guard in the largest case. Narrow
        # lists close it, up to exactly one byte.
        row = worst()
        self.assertEqual(h.assess(row, trace=h.ordered(row)).margin, -223514)
        for extra, pressure, ok in ((46569190, ml.GUARD, True), (46569191, ml.GUARD, False),
                                    (0, 1564043546, True), (0, 1564043545, False)):
            row = worst(pressure=pressure, extra=extra)
            self.assertIs(h.assess(row, trace=h.ordered(row), lists=h.Lists(80, 0, 0), extra=extra).fits, ok)
        for tails in (13008896, 15578240, 13008896 + 15578240):
            row = worst(extra=2*tails)
            self.assertFalse(h.assess(row, trace=h.ordered(row), extra=2*tails).fits)
            self.assertIs(h.assess(row, trace=h.ordered(row), lists=h.Lists(80, 1, 1), extra=2*tails).fits,
                          tails * 2 <= 41096934)
        self.assertEqual(h.matrix(pressure=0)["both"]["fit"], 0)

    def test_conversion_cannot_finance_its_own_first_write(self):
        receipt = h.transition()
        self.assertEqual(receipt, dict(loading_peak=1607559450, loading_margin=3053286,
                                      max_retained=29, launch_peak=1609492762,
                                      launch_margin=1119974, all_retained_margin=-64055578))
        active = worst()
        self.assertFalse(h.assess(active, trace=h.ordered(active), lists=h.Lists(1, 1, 0)).fits)
        self.assertFalse(h.assess(active, trace=h.ordered(active), lists=h.Lists(80, 30, 2)).fits)
        self.assertEqual(h.transition(extra=1119975)["max_retained"], 28)
        self.assertIsNone(h.transition(extra=3053287)["max_retained"])
        self.assertIsNone(h.transition(pressure=1607559449)["launch_peak"])
        thermal = h.transition(extra=57174272)
        self.assertEqual(thermal["loading_margin"], -54120986)
        self.assertIsNone(thermal["max_retained"])
        for invalid in (dict(extra=-1), dict(extra=False), dict(pressure=True), dict(pins=1.0)):
            with self.assertRaises(ValueError):
                h.transition(**invalid)


class WorkTests(unittest.TestCase):
    def setUp(self):
        self.a = work.Path("A", kernel.PACKET, 1, 0, 0, 0, 0)
        self.b = self.a._replace(target="B")
        self.wide = dict(A=(1, 1), B=(1, 1))

    def solve(self, a=None, b=None, **kw):
        return work.common(journal.IMAGE, journal.READER, "MC", ("A", "B"),
                           (a or self.a, b or self.b), **kw)

    def test_new_width_requires_both_prices_and_shared_boundaries(self):
        self.assertEqual(self.solve()[2], {"A": 46, "B": 46})
        self.assertEqual(self.solve(octets=self.wide), ((8, 2), (8, 2), {"A": 44, "B": 44}))
        self.assertEqual(self.solve(octets=dict(A=(1, 1), B=(1, None)))[1], (4, 4, 2))
        self.assertEqual(self.solve(octets=dict(A=(1, 1), B=(3, 3)))[0], (4, 4, 2))
        for bad in ({}, dict(A=(1, 1), C=(1, 1)), dict(A=(0, 1), B=(1, 1)),
                    dict(A=[1, 1], B=(1, 1)), dict(A=(True, 1), B=(1, 1))):
            with self.assertRaises(ValueError):
                self.solve(octets=bad)
        a = self.a._replace(breaks=((1, 2), ()))
        b = self.b._replace(breaks=((3, 4), ()))
        self.assertEqual(work.shared_native(iter((a, b))), ((32, 32), ((1, 2, 3, 4), ())))
        self.assertIsNone(self.solve(a, b))
        self.assertEqual(self.solve(a, b, native_known=True)[2]["A"], 48)
        self.assertEqual(self.solve(a, b, octets=self.wide)[2]["A"], 48)
        self.assertIsNone(self.solve(a, b._replace(extra=1), octets=self.wide))
        with self.assertRaises(ValueError):
            self.solve(native_known=1)

    def test_every_wide_mask_and_independent_cost_tie(self):
        all_shapes = []
        for mask in range(512):
            points = [0] + [n for n in range(1, 10) if mask & (1 << (n-1))] + [10]
            spans = tuple(b-a for a, b in zip(points, points[1:]))
            if set(spans) <= {1, 2, 3, 4, 8}:
                all_shapes.append((mask, spans))
        self.assertEqual(len(all_shapes), 406)
        rng = random.Random(7908)
        for mandatory in range(512):
            price = tuple(tuple(rng.choice((None, 1, 1, 2, 3)) for _ in range(5)) for _ in range(3))
            raw = {}
            for mask, lengths in all_shapes:
                if mandatory & mask != mandatory:
                    continue
                indices = [n-1 if n < 8 else 4 for n in lengths]
                if any(table[k] is None for k in indices for table in price):
                    continue
                totals = tuple(sum(table[k] for k in indices) for table in price)
                score = (len(lengths), tuple(-n for n in lengths)), lengths
                raw[totals] = min(raw.get(totals, score), score)
            self.assertEqual(work._choices(mandatory, price, wide=True), raw)

    def test_staging_and_post_growth_for_every_eight_row_start(self):
        source = tuple(fixed.rows())
        scalar = tuple(fixed.eco.sweep(r, True) for r in source)
        pins = fixed.eco.pin_routes({r.key:r for r in source}, ((9, 128, 129, 5*fixed.Q),), True)
        def blocks(n):
            cuts = (0, n, n+8, 10)
            return tuple(work.Block(a, b, 1) for a, b in zip(cuts, cuts[1:]) if a < b)
        for a, b in product(range(3), repeat=2):
            plans = blocks(a), blocks(b)
            with self.assertRaises(ValueError):
                kernel.bloom(source, plans)
            for at in (0, *(p.stop for p in plans[0])):
                actual = kernel.bloom(source, plans, staged_at=at, wide=True)
                self.assertEqual(actual, scalar)
                for allow in (True, False):
                    self.assertEqual(fixed.settlement(pins, actual, allow), fixed.settlement(pins, scalar, allow))
            with self.assertRaises(ValueError):
                kernel.bloom(source, plans, staged_at=a+1, wide=True)

    def test_prior_booking_layout_preserves_each_decision(self):
        # Compare canonical per-citizen outcomes independently of grouping.
        for offset, joined in ((0, 10), (4, 11)):
            old = service._wave(offset)
            alternative = h.authored_wave(offset, joined)
            short = h.authored_wave(offset, joined-1)
            self.assertEqual(alternative.cursor, old.cursor)
            self.assertEqual(alternative.runs[25-joined:], old.runs[25:])
            for seats in range(801):
                staged, decisions, left, cost = alternative.quote(seats)
                self.assertEqual((left, staged.cursor), (0, old.cursor))
                i = 0
                for part, accepted in decisions:
                    if isinstance(part, service._Rider):
                        self.assertEqual((part.ticket, part.cit, part.venue, accepted), (i, i+1, 1, i < seats))
                        i += 1
                    else:
                        self.assertEqual((part.ticket + part.holes, part.first + part.holes, part.venue),
                                         (i, i+1, 1))
                        self.assertIn(part.holes, (0, 1))
                        i += part.size - part.holes
                        self.assertIs(accepted, i <= seats)
                        if not accepted:
                            self.assertGreaterEqual(part.ticket + part.holes, seats)
                self.assertEqual(i, 800)
                self.assertIn(cost + journal.LOAD.ws1, (47, 48))
                self.assertGreater(short.quote(seats)[3] + journal.LOAD.ws1, 48)

    def test_joint_trial_requires_all_changes_on_same_step(self):
        report = h.joint_trials()
        for key in report:
            self.assertEqual(report[key], 801 if key.endswith("/combined_trial") else 0)
        self.assertEqual(sum(report.values()), 1602)
        self.assertEqual(sum(h.joint_trials(extra=14276326).values()), 1602)
        self.assertEqual(sum(h.joint_trials(extra=14276327).values()), 0)
        # The three mandatory pages cannot be paid by negative input or a
        # boolean that becomes an integer when added to the fixed charge.
        for invalid in (-3*ml.PAGE, -1, False, True, 0.0):
            with self.assertRaises(ValueError):
                h.joint_trials(extra=invalid, pressure=1596287258)

    def test_concurrent_step_and_independent_failures(self):
        # A quote covers this exact sizing projection. No one green axis
        # can authorize a missing lane, command, event, or private stripe.
        prices = h.workload()
        self.assertEqual([r["units"] for r in prices.values()], [46, 45, 44, 46])
        self.assertEqual(tuple((r["low"], r["high"]) for r in h.simultaneous()),
                         ((67, 68), (56, 57), (68, 69), (70, 72), (59, 61), (71, 73)))
        full = self.a._replace(consumed=2, extra=2)
        self.assertIsNone(self.solve(full))
        self.assertEqual(self.solve(full, octets=self.wide)[2]["A"], 48)
        self.assertIsNone(self.solve(full._replace(consumed=3), octets=self.wide))
        cut = service.FUNDED._replace(other=service.Load(32, 15, 0), commands=32)
        self.assertTrue(service.fits(("ML",), 12, journal.LOAD, cut))
        for over in ((33, 15, 0), (32, 16, 0), (32, 15, 1)):
            self.assertFalse(service.fits(("ML",), 12, journal.LOAD, cut._replace(other=service.Load(*over))))
        self.assertFalse(journal.Incident(paid=3).resume())


if __name__ == "__main__":
    unittest.main()
