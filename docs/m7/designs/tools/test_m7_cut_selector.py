"""Prospective dated scalar control. No change to the step-42 incident.

On step 44, assume P0 already establishes exactly one compulsory BS1b
break on both peers. The only new operation selects a preapproved tail.
Its one-WU price is a hypothesis. It creates no rights or WS1 hooks.
"""
from itertools import combinations
from pathlib import Path
import sys
import unittest

if __package__:
    from . import m7_admission as model
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_admission as model


d = model.d
CUTS = tuple(range(1, 11))


def select(local, peer):
    """Only the shared cut is visible here. No growth, care or permit input."""
    if type(local) is not int or local not in CUTS or not d.j.exact(local, peer):
        raise ValueError("missing or divergent P0 cut")
    return d.service.Dispatch((("select BS1b", local),), 1), ((), (local,))


def charged(price=1, losses=1):
    d.model.integer(price, 1)
    return tuple(case._replace(other=(0, 0, 0, price)) for case in model.loss_branches(losses))


class DatedCutSelector(unittest.TestCase):
    def test_unresolved_and_precommitted_breaks(self):
        cases = model.loss_branches(1)
        # Before P0, a fixed tail must honor the union, even though only
        # one break will ultimately be required. It pays no selector.
        union = ((), CUTS)
        self.assertEqual(d.model.background((32, 32), union), (5, 3+14))
        self.assertIsNone(model.shared_prefix(cases, breaks=union))
        self.assertEqual(d.solve(cases, profile="DA", breaks=union), (10, (20, 15, 1, 56)))
        # A fully known single break needs no late choice either.
        for cut in CUTS:
            known = ((), (cut,))
            self.assertEqual(d.solve(cases, breaks=known), (9, (20, 14, 1, 48)))
            self.assertEqual(d.solve(cases, breaks=known, profile="DA"), (0, (20, 5, 1, 56)))

    def test_no_mobile_margin_for_ambiguity_price_or_repeated_loss(self):
        cases = charged()
        for pair in combinations(CUTS, 2):
            # Even a single indistinguishable pair needs six BS1b calls.
            self.assertIsNone(model.shared_prefix(cases, breaks=((), pair)))
        for bad in (charged(price=2), charged(losses=2)):
            for cut in CUTS:
                self.assertIsNone(model.shared_prefix(bad, breaks=((), (cut,))))
        for price in (0, True, None):
            self.assertRaises(ValueError, charged, price)
        for local, peer in ((1, 2), (0, 0), (11, 11), (None, None), (True, 1),
                            (1, True), (1, 1.0), (True, True), (1.0, 1.0)):
            self.assertRaises(ValueError, select, local, peer)

    def test_one_prefix_per_profile_and_every_priced_tail(self):
        cases = charged()
        self.assertEqual(len(cases), 44)
        lease = d.ScalarLease(d.service.IMAGE)
        # A desktop on a mixed roster uses the common MC plan too.
        for profile, early, peak in (("MC", 10, (20, 15, 1, 48)), ("DA", 2, (20, 7, 1, 56))):
            # Before issuing anything, require the same minimum and upper
            # bound for all ten tails, each covering every hidden decision.
            for cut in CUTS:
                window = model.shared_prefix(cases, profile=profile, breaks=((), (cut,)))
                self.assertEqual(window, model.PrefixWindow(early, 10, peak))
            prefix = None
            loads = []
            for case in cases:
                # Compare the actual jobs through all preparations and after
                # growth against the uncut calendar at this same prefix.
                original = d.approved_dates(early, case)
                if prefix is None:
                    prefix = original[:3]
                self.assertTrue(d.j.exact(prefix, original[:3]))
                due = original[3]
                self.assertEqual(due[0].occurrences, (("P0", 0),))
                before = next(i for i, job in enumerate(due) if job.occurrences == (("BS1b", 0),))
                for cut in CUTS:
                    selector, breaks = select(cut, cut)
                    dates = d.approved_dates(early, case, breaks=breaks)
                    self.assertTrue(d.j.exact(dates[:3], prefix))
                    tail = dates[3]
                    self.assertTrue(d.j.exact(tail[:before], due[:before]))
                    self.assertTrue(d.j.exact(tail[before+5:], due[before+4:]))
                    calls = tail[before:before+5]
                    self.assertEqual([job.occurrences for job in calls], [(("BS1b", i),) for i in range(5)])
                    self.assertEqual(calls[0].habitats, tuple(range(128, 128+cut)))
                    self.assertEqual(tuple(k for job in calls for k in job.habitats), tuple(range(128, 256)))
                    ledger = (*prefix, tail[:before]+(selector,)+tail[before:])
                    load = tuple(sum(job.price for job in day) for day in ledger)
                    self.assertEqual(load, d.demand(early, case, d.model.background((32, 32), breaks)))
                    rebuilt = int(bool(case.lost & ((1 << early)-1)))
                    self.assertEqual(sum(load), sum(map(len, original))+2)
                    self.assertEqual(sum(load), 81+rebuilt+2*case.care)
                    loads.append(load)
                    # The independent scalar replay debits the selector via
                    # Branch.other and checks the lease, WS1 and owner values.
                    d.run(early, cases, case, profile=profile, reader=lease, breaks=breaks)
            self.assertEqual(len(loads), 440)
            self.assertEqual(tuple(map(max, zip(*loads))), peak)
            self.assertIn(peak, loads)
            self.assertEqual(max(map(sum, loads)), 84)


if __name__ == "__main__":
    unittest.main()
