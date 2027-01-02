"""Guard the active 8/30/4 schedule and its comparative scenarios."""
import json
from itertools import permutations
from pathlib import Path
import random
import sys
import unittest

if __package__:
    from . import m7_acceleration as model, m7_delivery
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_acceleration as model, m7_delivery


class AccelerationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.base = model.Study()
        cls.index = cls.base.index
        cls.pilot = model.Study(model.LEGACY_CONTENT_DAYS, cls.index)
        cls.team = model.paired(model.LEGACY_PAIRS)
        cls.plan = cls.pilot.select("focus", 1)

    def test_active_publication_replays_the_approved_decision(self):
        live = m7_delivery.build(self.index)
        manifest = json.loads((model.m7.D / "m7-manifest.json").read_text())
        self.assertEqual(manifest["delivery"], live)
        self.assertEqual(manifest["global_critical_path"]["chain"], live["chain"])
        self.assertEqual(manifest["global_critical_path"]["days"], 200.5)
        self.assertEqual(manifest["baseline_critical_path"]["days"], 232.5)
        self.assertEqual((model.m7.D / "m7-delivery.md").read_text(), m7_delivery.render(live))
        self.assertEqual((live["days"], live["path"], live["engineering_path"]), (200.5, 200.5, 200.5))
        self.assertEqual((live["strategy"], live["content_days"]), ("8/30/4", 34))
        self.assertEqual((live["booked_days"], live["slot_days"], live["coordination_days"],
                          live["effort"], live["envelope_days"]), (3662, 4637, 19.5, 3325.5, 3990.6))
        self.assertEqual(live["jobs"].keys(), self.index.phase.keys())
        # The approved work splits are the smallest set that reaches the shortest path, and O5's. Its helper shortens
        # nothing, since what lies between O10 and FM1 is a day shorter: Q8 in place of Q17. That split is left to
        # decide on.
        self.assertEqual(model.approved(self.pilot).keys() - self.plan.keys(), {"O5"})
        self.assertEqual({k: v for k, v in model.approved(self.pilot).items() if k in self.plan}, self.plan)
        self.assertEqual(sum(len(j["helpers"]) for j in live["jobs"].values()), 39)
        for key, family in self.index.packages.items():
            j = live["jobs"][key]
            total = sum(v["effort"] for v in live["jobs"].values() if v["parent"] == key)
            self.assertEqual(total, j["planned_days"])
            self.assertEqual(total, family["baseline_days"] + len(j["helpers"]) / 2)
            if j["split"]:
                self.assertGreaterEqual(j["split"]["tail"], max(1, family["verification_days"]))
                self.assertEqual(j["end"] - j["start"] + sum(h["end"] - h["start"] for h in j["helpers"]),
                                 j["effort"])
        m7_delivery.validate(self.index.packages, live)
        for key in ("D0", "D1", "LC9"):
            row = dict(self.index.packages[key], specification="wrong price or anchor")
            with self.assertRaisesRegex(ValueError, key):
                m7_delivery.validate({key: row}, live)

    def test_active_chain_and_ties(self):
        live = m7_delivery.build(self.index)
        jobs = live["jobs"]
        for stage, chain in live["chains"].items():
            tied = {k for k, j in jobs.items() if j["stage"] == stage and j["total_float"] == 0}
            self.assertEqual(tied, set(live["critical"][stage]))
            self.assertTrue(set(chain) - {"Signed content"} <= tied)
            spans = [(live["production_start"], live["production_ready"]) if k == "Signed content"
                     else (jobs[k]["start"], jobs[k]["end"]) for k in chain]
            self.assertTrue(all(a[1] == b[0] for a, b in zip(spans, spans[1:])))
            self.assertEqual(sum(b - a for a, b in spans), live["intervals"][stage]["path"])
        self.assertEqual((live["production_start"], live["production_ready"]), (104, 138))
        self.assertEqual(jobs["LC8"]["start"], live["production_ready"])
        self.assertEqual(live["chains"]["B"][-3:], ["Signed content", "LC8", "LC9"])
        self.assertEqual([live["receipts"][p]["receipt_ready_day"] for p in "AFLPQRSH"],
                         [32.5, 103, 109, 109, 126, 164.5, 175, 200.5])
        for key in ("LC9", "AK20"):
            self.assertTrue(jobs[key]["critical"])
            self.assertEqual(jobs[key]["end"], 175)
        self.assertEqual(jobs["L32"]["start"], live["receipts"]["S"]["receipt_ready_day"])
        self.assertEqual(jobs["L36"]["end"] - jobs["L32"]["start"], 25.5)

    def test_active_production_and_replanned_fallbacks(self):
        live = m7_delivery.build(self.index)
        content = live["production"]
        self.assertEqual(content["staff"], dict(writing=17, art=17, translation=32, studio=1, review=9))
        self.assertEqual(content["effort"], dict(writing=290, art=228, translation=512, studio=16, review=99))
        self.assertEqual((content["daily_peak_people"], content["review_start"]), (66, 23))
        self.assertEqual(content["handoffs"], [6, 10, 15, 19])
        self.assertEqual(content["writer_days"], [68, 70, 77, 75])
        self.assertEqual(content["asset_days"], [60, 64, 56, 48])
        self.assertEqual(len(content["bookings"]), 639)
        self.assertEqual(set(content["evidence_required"]), {"S107.Q", "batch", "LC8"})
        self.assertEqual([f["days"] for f in content["fallbacks"]], [40, 59])
        # The earlier team on the same splits. With fewer, the jobs would be ordered by other paths.
        legacy = self.pilot.solve(self.team, "pilot", custom=model.approved(self.pilot))
        for case, slots, finish in zip(content["fallbacks"], (29, 24), (206.5, 225.5)):
            self.assertTrue(case["replan_required"])
            self.assertEqual(case["effort"], content["effort"])
            self.assertEqual(sum(case["middle_counts"]), slots)
            study = model.Study(case["days"], self.index)
            trial = study.solve(model.paired(case["middle_counts"]), "pilot", custom=model.approved(study))
            self.assertEqual((trial["days"], trial["path"], trial["effort"]), (finish, finish, 3325.5))
            self.assertEqual(trial["receipts"]["S"]["receipt_ready_day"], finish - 25.5)
            for p, receipt in legacy["receipts"].items():
                for key in ("integration_finish_day", "receipt_ready_day"):
                    self.assertLessEqual(live["receipts"][p][key], receipt[key])
                    self.assertLessEqual(trial["receipts"][p][key], receipt[key])

    def test_exact_nested_matching_against_exhaustive_booking(self):
        rng = random.Random(8820)
        for _ in range(500):
            count = rng.randint(3, 6)
            slots = list(range(1, count + 1))
            busy = [0] + [rng.getrandbits(30) for _ in slots]
            head, main, tail = rng.randint(1, 3), rng.randint(1, 8), rng.randint(2, 6)
            side = rng.randint(0, main)
            extra = rng.randint(0, side)
            duration = head + main + tail
            start = rng.randrange(16)
            spans = [(0, duration), (head, side), (head, extra)]
            masks = [((1 << n) - 1) << offset for offset, n in spans if n]
            def possible(t):
                return any(all(not (busy[s] & (mask << t)) for s, mask in zip(crew, masks))
                           for crew in permutations(slots, len(masks)))
            expected = next(t for t in range(start, 31) if possible(t))
            old = busy.copy()
            lead, actual, end, s, e = model.book(busy, slots, start, (duration, head, side, extra))
            self.assertEqual((actual, end), (expected, expected + duration))
            for slot, (offset, n) in zip((lead, s, e), spans):
                mask = ((1 << n) - 1) << (actual + offset)
                self.assertEqual(old[slot] & mask, 0)
                old[slot] |= mask
            self.assertEqual(busy, old)

    def test_reproduce_both_official_calendars(self):
        for mode, days, path, rehearsed in (("parent", 703.5, 232.5, 670), ("priced", 703.5, 232, 669.5)):
            a = self.base.solve(model.roster(5), mode)
            self.assertEqual((a["days"], a["path"], a["effort"]), (days, path, 3306))
            self.assertEqual(len(a["jobs"]), 486)
            self.assertEqual(a["receipts"]["S"]["receipt_ready_day"], rehearsed)

    def test_five_owners_reach_their_bound(self):
        """The calendar with production in it is one without it too, and no calendar is shorter."""
        staffing, edges, phase = model.staff, self.index._edges, self.index.phase
        plan = self.pilot.solve(model.roster(5), "parent")
        self.assertEqual((plan["content_days"], plan["splits"]), (59, {}))
        joined = model.m7.release_barriers(edges, phase)
        ticks = staffing.durations(self.index.packages, joined)
        jobs = {k: staffing.Assignment(a, b, slot or None) for k, (slot, a, b, *helpers) in plan["jobs"].items()
                if not any(helpers)}
        self.assertEqual(joined.keys() - jobs.keys(), {"A.receipt", "H.ready"})
        for gate in ("A.receipt", "H.ready"):
            ready = max(jobs[k].end for k in joined[gate])
            jobs[gate] = staffing.Assignment(ready, ready, None)
        self.assertEqual(staffing.verify(jobs, joined, ticks), 2 * 703.5)
        summary = staffing.compare(self.index.packages, edges, phase)[0]
        self.assertEqual((summary["optimized_days"], summary["lower_bound_days"]), (703.5, 703.5))

    def test_bottleneck_migration_and_minimality(self):
        for study, n, path in ((self.base, 43, 181.5), (self.pilot, 27, 225.5)):
            retained = study.select("focus", 1)
            self.assertEqual(len(retained), n)
            work = model.tasks(self.index, True, retained, 1)
            self.assertEqual(sum(max(net.timing(work)[0].values()) for net in study.net.values()), 2 * path)
            for key in retained:
                net = study.net[model.stage(self.index.phase[key])]
                fewer = {k: row for k, row in retained.items() if k != key}
                slower = model.tasks(self.index, True, fewer, 1)
                self.assertGreater(max(net.timing(slower)[0].values()), max(net.timing(work)[0].values()), key)
        self.assertEqual(len(self.base.candidates), 52)
        self.assertEqual(self.base.solve(model.roster(32), "focus")["days"], 181.5)

    def test_batched_content_wait_and_every_booking(self):
        a = self.pilot.solve(self.team, "focus")
        self.assertEqual((a["effort"], a["slot_days"], a["days"], a["floor"]), (3325, 4394, 226, 225.5))
        self.assertEqual([a["receipts"][p]["receipt_ready_day"] for p in "AFLPQRS"],
                         [32.5, 163.5, 170, 173.5, 175.5, 190, 200.5])
        self.assertEqual(a["production_start"], 104.5)
        self.assertEqual(a["production_ready"], a["jobs"]["LC8"][1] / 2)
        self.assertEqual(self.base.solve(self.team, "pilot", custom=self.plan)["path"], 200.5)
        for lag, strict, charge, expected in [(83, False, 1, 250), (59, True, 1, 247.5), (59, False, 2, 236)]:
            trial = model.Study(lag, self.index, strict).solve(self.team, "pilot", charge, self.plan)
            self.assertEqual(trial["days"], expected)
            if strict:
                self.assertEqual(trial["production_start"], trial["receipts"]["Q"]["receipt_ready_day"])
        with self.assertRaisesRegex(ValueError, "qualified"):
            self.pilot.solve(model.roster(12, "dedicated", 8, 4), "focus")

    def test_no_compression_of_unassigned_work(self):
        counts = sum(1 + bool(v[3]) for v in self.plan.values())
        self.assertEqual(counts, 38)
        for cost in (0, 1, 2, 4):
            work = model.tasks(self.index, True, self.plan, cost)
            for key, pkg in self.index.packages.items():
                family = [k for k in work if k.partition(".")[0] == key]
                labor = sum(work[k][0] + sum(work[k][2:]) for k in family)
                extra = cost * (1 + bool(self.plan[key][3])) if key in self.plan else 0
                self.assertEqual(labor, 2 * pkg["baseline_days"] + extra)


if __name__ == "__main__":
    unittest.main()

