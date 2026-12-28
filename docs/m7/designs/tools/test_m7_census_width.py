"""Offline width comparisons on the saved incident. No grant, retry or installation."""
from itertools import product
from pathlib import Path
import sys
import unittest

if __package__:
    from . import test_m7_incident_frontier as incident
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_incident_frontier as incident


j, prefix = incident.j, incident.prefix
native, service = incident.native, incident.service
SHAPES = tuple(product((32, 64, 128), (4, 8)))
HALVES = ("BS1a", "BS1b")
DETAIL = ("prepare", "fold")


def census(width, packet):
    """A fresh prospective set of contiguous one-unit dispatches. No changes to old receipts."""
    if type(width) is not int or type(packet) is not int or (width, packet) not in SHAPES:
        raise ValueError("unmeasured width")
    jobs = []
    for half, (native_phase, detail_phase) in enumerate(zip(HALVES, DETAIL)):
        for chunk, base in enumerate(range(half*128, half*128+128, width)):
            jobs.append(service.Dispatch(((native_phase, chunk),), 1, tuple(range(base, base+width))))
        for start in range(0, 10, packet):
            keys = native.KEYS[start:start+packet]
            jobs.append(service.Dispatch(tuple((detail_phase, k-128) for k in keys), 1, keys))
    return tuple(jobs)


def demand(width, packet, jobs):
    """Hold both original opening calls and all twenty searches at their paid prices."""
    if not j.exact(jobs, census(width, packet)):
        raise ValueError("different physical schedule")
    # Seven adjacent joins, two care calls, validation, guard, publish, yield and fish.
    return 22 + 19 + 2 + 1 + 1 + 3 + sum(job.price for job in jobs)


class CensusWidth(unittest.TestCase):
    def test_two_captures_distinguish_ordinary_inputs_and_agree_with_table(self):
        folder = Path(__file__).resolve().parent / "locked_census"
        lines = (folder / "widths.txt").read_text(encoding="ascii").splitlines()
        arms = ("scalar", "32-442", "32-82", "64-442", "64-82", "128-442", "128-82")
        runs = []
        for line in lines:
            if line.endswith(" ordinary rows"):
                runs.append((line.split()[0], {}))
            elif line.split()[0] in arms:
                name, median, p95, maximum, change = line.split()
                self.assertNotIn(name, runs[-1][1])
                self.assertTrue(0 < float(median) <= float(p95) <= float(maximum))
                runs[-1][1][name] = median, p95, change
        self.assertEqual([name for name, _ in runs], ["dense", "saved"]*2)
        self.assertEqual(sum(line.startswith("20 fixtures x 2 route verdicts x 7 arms matched")
                             for line in lines), 4)
        for _, records in runs:
            self.assertEqual(tuple(records), arms)
            self.assertEqual(records["32-442"][-1], "+0.00%")
        section = (folder / "README.md").read_text(encoding="utf-8").split(
            "### Prospective census widths\n")[1].split("### Four habitats")[0]
        for ordinal in (1, 3):
            self.assertIn(runs[ordinal][1]["128-82"][-1].lstrip("-"), section)
        rows = [line for line in section.splitlines() if line.startswith("| ")][1:]
        self.assertEqual(len(rows), len(SHAPES))
        for (width, packet), name, line in zip(SHAPES, arms[1:], rows):
            jobs = census(width, packet)
            bs1 = sum(job.occurrences[0][0] in HALVES for job in jobs)
            median, p95, _ = runs[1][1][name]
            self.assertEqual([x.strip() for x in line.strip("|").split("|")],
                             [str(width), "4/4/2" if packet == 4 else "8/2", str(bs1),
                              str(len(jobs)-bs1), str(demand(width, packet, jobs)), f"{median} / {p95}"])

    def test_all_paid_walks_and_the_unchanged_seals(self):
        for seal in prefix.SOURCES:
            trial = incident.Incident(seal, 20)
            self.assertEqual((trial.spent, tuple(item.payload for item in trial.paid)), (22, incident.EXPECTED))
            grant = incident.APPROVED[seal, incident.LINKS[0], incident.dispatch.JOINS]
            quote = trial.quote(grant)
            self.assertEqual((quote.total, quote.owners, quote.care, quote.walks), (62, 19, 2, ()))
            self.assertFalse(trial.resume(grant))
            self.assertEqual((trial.spent, trial.installed), (22, None))
            for width in (64, 128):
                cuts = seal.boundaries._replace(widths=(width, width))
                with self.assertRaisesRegex(ValueError, "unapproved"):
                    j.plan(j.TARIFF, None, cuts)
                with self.assertRaisesRegex(ValueError, "source"):
                    incident.Incident(seal._replace(boundaries=cuts), 20)
            # Even the existing width-32 journal does not include an eight-row detail job.
            self.assertEqual(tuple(len(task) for task in j.plan(j.TARIFF, None)
                                   if task[0][0] == "prepare"), (4, 4, 2))

    def test_physical_jobs_and_both_route_verdicts(self):
        saved = tuple(prefix.TOTAL.iter_unpack(prefix.NATIVE))
        self.assertEqual(len(saved), 256)
        self.assertTrue(all(saved[k] == (k, 0, 0, 0) and saved[k] != native.ordinary(k)
                            for k in range(256) if k not in native.KEYS))
        for (width, packet), expected in zip(SHAPES, (62, 60, 58, 56, 56, 54)):
            jobs = census(width, packet)
            self.assertEqual(demand(width, packet, jobs), expected)
            # Check the two physical passes against the independent service emitter.
            control = service.issued_jobs(None, j.TARIFF, widths=(width, width))
            for phase in HALVES:
                self.assertEqual(tuple(q for q in jobs if q.occurrences[0][0] == phase),
                                 tuple(q for q in control if q.occurrences[0][0] == phase))
            for phase in DETAIL:
                self.assertEqual(tuple(len(q.habitats) for q in jobs if q.occurrences[0][0] == phase),
                                 (8, 2) if packet == 8 else (4, 4, 2))
            for permit in (False, True):
                banks = native.Banks(prefix.ROWS)
                for k, x in enumerate(saved):
                    native.write(banks.mass[0], k, x)
                trace = []
                visits, moved, stock, ceilings = native.run(banks, jobs, permit, observe=trace.append)
                self.assertEqual(trace, [job.occurrences[0][0] for job in jobs])
                self.assertEqual(visits, list(range(256)))
                expected_bank, settlement = incident.scalar_census(permit)
                with banks.read() as (mass, detail):
                    self.assertEqual(tuple(native.totals(mass, k) for k in range(256)), expected_bank)
                    records = tuple((k, (expected_bank[k], bytes(detail[native.span(k)]))) for k in native.KEYS)
                effects = tuple((k, (), ceilings[k]) for k in native.KEYS)
                self.assertEqual(incident.freeze((records, moved, stock, effects)), settlement)

    def test_other_boundaries_prices_or_cut_cannot_borrow_the_fit(self):
        jobs = census(64, 8)
        for changed in (census(128, 4), census(64, 4), jobs[:-1], jobs[::-1],
                        (jobs[0]._replace(price=True), *jobs[1:]),
                        (jobs[0]._replace(price=2), *jobs[1:])):
            with self.assertRaisesRegex(ValueError, "physical"):
                demand(64, 8, changed)
        # The aggregate limit is already spent before paying for either BS1 pass or detail.
        self.assertEqual(22 + 19 + 2 + 1 + 1 + 3, 48)
        for width, packet in ((64, 8), (128, 4)):
            self.assertEqual(demand(width, packet, census(width, packet)), 56)
            for w, cuts, expected in ((width-1, ((), ()), 58), (width, ((1,), ()), 57)):
                background = sum(j.locked.background((w, w), cuts)) - 4
                self.assertEqual(48 + background + 2*len(range(0, 10, packet)), expected)
        a = j.locked.Path("DL", j.TARIFF, 1, 0, 0, 0, 0, (128, 128))
        b = a._replace(target="DH", widths=(64, 64), breaks=((), (1,)))
        self.assertEqual(j.locked.shared_native((a, b)), ((64, 64), ((), (1,))))

    def test_all_owner_decisions_and_independent_service_cuts(self):
        seal = j.DESKTOP
        rows = incident.visits(seal)
        ticket = incident.owners.primary(((v,) for v in rows), ("seam",)).offer
        for permit, approval in product((False, True), (None, ticket)):
            args = dict(withdrawn=("seam",), care=True, approval=approval, permit=permit)
            actual = incident.dispatch.run(rows, **args)
            control = incident.dispatch.scalar(rows, **args)
            self.assertEqual((actual.prefix, actual.result), (control.prefix, control.result))
            self.assertEqual((len(actual.prefix), len(actual.groups), actual.units), (26, 19, 21))
        self.assertEqual(j.replay(seal), j.TRACE)
        due = j.advance(j.TRACE[-1], seal, 61, seal.rows[-1])
        self.assertEqual((due.clock.steps, due.calendar), (42, (100, 13)))
        peers = tuple(tier for _, tier in seal.peers)
        for cut, expected in ((incident.FULL, True), (incident.FULL._replace(held=1), False),
                              (incident.FULL._replace(commands=33), False),
                              (incident.FULL._replace(other=j.limits.Load(81, 15, 0)), False),
                              (incident.FULL._replace(other=j.limits.Load(32, 208, 0)), False)):
            self.assertIs(j.limits.fits(peers, j.DUE, j.LOAD, cut, frozen=seal.profile), expected)


if __name__ == "__main__":
    unittest.main()
