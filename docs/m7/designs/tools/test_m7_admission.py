"""Recheck the decision points independently of the published tables."""
from itertools import combinations, product
from pathlib import Path
from random import Random
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_admission as model
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_admission as model


class Admission(unittest.TestCase):
    def test_unshared_fresh_control_and_original_limits(self):
        paid = model.finished()
        q = model.cold(receipts=paid)
        self.assertEqual(q["combined"]["peak"], 1450256666)
        self.assertEqual(q["combined"]["comfortable"], 72)
        self.assertEqual(q["preload"]["peak"], 1358997786)
        self.assertEqual(q["released"], model.a.SOURCES)
        self.assertEqual(q["private"]["peak"] - q["combined"]["peak"],
                         model.a.LOGICAL+model.a.W20-model.a.KEYS_RESIDENT-model.a.WORK)
        self.assertEqual(model.cold()["combined"], q["all_maps_held"])
        self.assertEqual(q["all_maps_held"]["comfortable"], 60)
        self.assertLess(model.cold(receipts=paid, extra=9675699)["combined"]["comfortable"], 72)
        self.assertLess(model.cold(receipts=paid, pressure=1450256665)["combined"]["fit"], 72)
        with self.assertRaises(ValueError):
            model.cold(fresh=False)
        with self.assertRaises(BufferError):
            model.cold(unused=10248)
        with self.assertRaises(BufferError):
            model.prefetch(frames=119)
        for n in (True, -1, 0.0):
            with self.assertRaises(ValueError):
                model.cold(extra=n)
        row = model.conservative(extra=0, pressure=model.r.ml.GUARD)
        self.assertEqual((row["peak"], row["fit"], row["comfortable"]), (1601480986, 72, 6))
        self.assertEqual(model.private_vertex(extra=0, pressure=model.r.ml.GUARD)["peak"], 1449503002)

    def test_source_alias_partial_and_late_receipts(self):
        paid = model.finished()
        row = paid[-1]
        for bad in (dict(generation=1), dict(epoch=True), dict(unmap=row.io),
                    dict(io=0), dict(last=row.released), dict(name="Z")):
            with self.assertRaises(ValueError):
                model.cold(receipts=paid[:-1]+(row._replace(**bad),))
        end = row._replace(released=model.HANDOFF)
        partial = model.cold(receipts=paid[:-1])
        self.assertEqual(model.cold(receipts=paid[:-1]+(end,)), partial)
        self.assertEqual(model.a.SOURCES-partial["released"], 40*49152+65536)
        self.assertEqual(model.cold(receipts=paid[::-1]), model.cold(receipts=paid))

    def test_new_work_does_not_change_original_charges(self):
        report = model.workload()
        self.assertEqual(report["original"], (79, 59))
        self.assertEqual(sum(report["early_and_loads"][1]), 79)
        self.assertEqual(sum(report["care"][1]), 81)
        self.assertEqual(report["steps"], (35, 36, 40, 44))
        self.assertEqual(report["interrupted"], (10, (20, 16, 1, 48)))
        for key, masks, extra, losses in (("interrupted", 56, 1, 2), ("uncut", 176, 0, 3)):
            quote = report["shared_prefix"][key]
            self.assertEqual((quote["masks"], quote["branches"]), (masks, 4*masks))
            self.assertEqual(quote["MC"], dict(first=10, last=10, first_peak=(20, 15+extra, 1, 48),
                                                max_rebuilds=losses, max_branch_wu=81+2*extra+losses))
            self.assertEqual(quote["DA"], dict(first=0, last=10, first_peak=(20, 5+extra, 1, 55+extra),
                                                max_rebuilds=0, max_branch_wu=81+2*extra))
        for limit, result in zip((48,56), report["fixed_recovery"].values()):
            self.assertIsNone(result["unbound"]["max_prior_walks"])
            self.assertEqual(result["scan"], dict(start_cost=47, max_prior_walks=1 if limit == 48 else 12))
            for label, floor in (("full",42), ("mixed",44)):
                self.assertEqual(result[label]["start_cost"], floor)
                self.assertEqual(result[label]["max_prior_walks"], limit-floor)

    def check_window(self, cases, profile="MC", widths=(32, 32), breaks=((), ())):
        d = model.d
        kw = dict(profile=profile, widths=widths, breaks=breaks)
        window = model.shared_prefix(iter(cases), **kw)
        self.assertEqual(window and (window.first, window.first_peak), d.solve(cases, **kw))
        background = d.model.background(widths, breaks)
        cap = 48 if profile == "MC" else 56
        admissible = [n for n in range(11)
                      if all(max(d.demand(n, case, background)) <= cap for case in cases)]
        self.assertEqual(admissible, list(range(window.first, window.last+1)) if window else [])
        return window

    def test_full_dated_products_and_rebuild_debits(self):
        d = model.d
        for losses, breaks in ((2, ((1,), (1,))), (3, ((), ()))):
            masks = {sum(1 << bit for bit in bits)
                     for n in range(losses+1) for bits in combinations(range(10), n)}
            cases = model.loss_branches(losses)
            self.assertCountEqual(cases, product(masks, (False, True), (False, True), ((0,)*4,)))
            window = self.check_window(cases, breaks=breaks)
            self.assertEqual((window.first, window.last), (10, 10))
            self.assertIsNone(self.check_window(model.loss_branches(losses+1), breaks=breaks))
            self.assertEqual(self.check_window(cases, "DA", breaks=breaks)[:2], (0, 10))
            # Match exact occurrences on their authorized dates. No loss
            # refunds step 36 or moves any fold or payment off step 44.
            for case in cases:
                dates = d.approved_dates(10, case, breaks=breaks)
                ids = [[job.occurrences[0] for job in jobs] for jobs in dates]
                self.assertEqual(ids[0], [("lookup", k) for k in range(20)])
                self.assertEqual(ids[1][-10:], [("prepare", k) for k in range(10)])
                self.assertEqual(ids[2], [("four leads", 0)])
                rebuilt = [k for k in range(10) if case.lost >> k & 1]
                self.assertEqual([k for name, k in ids[3] if name == "prepare"], rebuilt)
                self.assertEqual([k for name, k in ids[3] if name == "fold"], list(range(10)))
                self.assertEqual(sum(job.price for jobs in dates for job in jobs),
                                 79 + sum(map(len, breaks)) + 2*case.care + len(rebuilt))
            # Issue a worst branch under the complete coverage, with the
            # original source pin and independent service checks intact.
            actual = d.Branch(1 << 9 | ((1 << (losses-1))-1), True, True)
            _, prep, *rest = d.run(window.first, cases, actual, breaks=breaks,
                                    reader=d.ScalarLease(d.service.IMAGE))
            self.assertEqual(prep, [(36, k) for k in range(128, 138)] +
                             [(44, 128+k) for k in range(10) if actual.lost >> k & 1])

    def test_prefix_bounds_and_disjoint_extra_work(self):
        branch = model.d.Branch
        # The need for seven survivors comes from one branch and the
        # remaining eight slots at step 36 from a different branch.
        cap = branch(other=(0, 35, 0, 0))
        self.assertEqual(self.check_window([branch(1, True), cap])[:2], (8, 8))
        self.assertIsNone(self.check_window([branch(3, True), cap]))
        self.assertIsNone(self.check_window([branch(other=(29, 0, 0, 0))]))
        self.assertIsNone(self.check_window([branch(other=(0, 0, 48, 0))]))
        self.assertEqual(self.check_window([branch(1 << 9, True)])[:2], (7, 10))
        rng = Random(25)
        for _ in range(200):
            cases = [branch(rng.randrange(1024), bool(rng.randrange(2)), bool(rng.randrange(2)),
                            (rng.randrange(32), rng.randrange(40), rng.randrange(50), rng.randrange(5)))
                     for _ in range(rng.randrange(1, 5))]
            self.check_window(cases, rng.choice(("MC", "DA")),
                              tuple(rng.choice((1, 16, 24, 32, 64, 128)) for _ in range(2)),
                              tuple(tuple(sorted(rng.sample(range(1, 128), rng.randrange(3))))
                                    for _ in range(2)))

    def test_invalid_coverage_after_an_impossible_branch(self):
        d = model.d
        impossible = d.Branch(1023)
        for bad in (d.Branch(True), d.Branch(-1), d.Branch(1024), d.Branch(care=1),
                    d.Branch(permit=0), d.Branch(other=(0, 0, 0, False)),
                    d.Branch(other=[0]*4), d.Branch(other=()), tuple(impossible)):
            with self.assertRaises(ValueError):
                model.shared_prefix([impossible, bad])
        for index, due in enumerate((20, 15, 1, 53)):
            other = [0]*4
            other[index] = (1 << 64) - 1 - due
            self.assertIsNone(model.shared_prefix([d.Branch(other=tuple(other))]))
            other[index] += 1
            with self.assertRaises(ValueError):
                model.shared_prefix([impossible, d.Branch(other=tuple(other))])
        with self.assertRaises(ValueError):
            model.shared_prefix([])
        with self.assertRaises(ValueError):
            model.shared_prefix([d.Branch()], profile="ML")
        for field, changed in (("DATES", (35, 36, 40, 42)), ("DATES", (35., 36, 40, 44)),
                               ("KEYS", d.KEYS[::-1])):
            with patch.object(d, field, changed), self.assertRaises(ValueError):
                model.shared_prefix([d.Branch()])

    def test_shared_descriptors_do_not_pay_for_standby_surfaces(self):
        quote = model.standby()
        self.assertEqual(quote["added"], 59031552)
        self.assertEqual(quote["loading"]["fit"], 33)
        self.assertEqual(quote["loading"]["margin"], -49686810)
        self.assertEqual(quote["settled"]["comfortable"], 27)
        with self.assertRaises(ValueError):
            model.standby(extra=-1)

    def test_independent_operators_and_thermal_controls(self):
        bookings = model.bookings()
        self.assertEqual(bookings["joint_wu_and_ws1"], (48,48))
        self.assertEqual(bookings["joint_renewal"], dict(
            visits=802, visits_at_peak=789, cutoffs=801, decisions=641600, through=844, next_due=(845, 1), cursor=644448,
            peak_work=(10, 1, 9, 10), peak_ws1=48, permanent_starts=(1, 737, 769, 773)))
        for k in ("0","4"):
            self.assertEqual(bookings[k]["recurring_peak"], 48)
            self.assertGreater(min(bookings[k]["issued"]), 48)
            self.assertLess(max(bookings[k]["trial"]), 48)
        self.assertEqual(bookings["4"]["over_at_four"], 775)
        thermal = model.thermal()
        self.assertEqual(thermal["fixed_smaa_shared_union"], (43,35,31,47))
        self.assertEqual(thermal["aperture"], (42,34,31,45))
        self.assertEqual(thermal["selected_positions"], (66355200000,32904529920))

    def test_cached_reports_are_isolated_from_caller_mutation(self):
        # m7_admission.bookings()["regional"] must not leak cached nested lists.
        first_b = model.bookings()
        orig_peak = list(first_b["regional"]["peak"])
        orig_due = list(first_b["regional"]["next_due"])
        first_b["regional"]["peak"][0] = -999_999
        first_b["regional"]["next_due"][0] = -1
        second_b = model.bookings()
        self.assertEqual(second_b["regional"]["peak"], orig_peak)
        self.assertEqual(second_b["regional"]["next_due"], orig_due)
        # m7_grid_admission.report() and transition() must not leak cached mutable dicts.
        if __package__:
            from . import m7_grid_admission as joined
        else:
            import m7_grid_admission as joined
        r1 = joined.report()
        orig_written = r1["proof"]["written"]
        orig_copies = r1["proof"]["stream"]["copies"]
        orig_direct = r1["direct"]["peak_floor"]
        r1["proof"]["written"] = -999
        r1["proof"]["stream"]["copies"] = -1
        r1["direct"]["peak_floor"] = -1
        r2 = joined.report()
        self.assertEqual(r2["proof"]["written"], orig_written)
        self.assertEqual(r2["proof"]["stream"]["copies"], orig_copies)
        self.assertEqual(r2["direct"]["peak_floor"], orig_direct)
        t1 = joined.transition()
        orig_raw = t1["controls"]["raw"]
        orig_screen = t1["timeline"]["screen"]
        t1["controls"]["raw"] = -1
        t1["timeline"]["screen"] = -1
        t2 = joined.transition()
        self.assertEqual(t2["controls"]["raw"], orig_raw)
        self.assertEqual(t2["timeline"]["screen"], orig_screen)


if __name__ == "__main__":
    unittest.main()
