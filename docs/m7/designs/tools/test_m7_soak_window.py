"""Check the active delivery inputs and replay all six historical comparisons."""
from copy import deepcopy
from dataclasses import replace
from datetime import timedelta
from io import StringIO
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7, m7_soak_window as window, m7_staffing as staffing
    from . import m7_campaign as campaign, m7_life as life
    from .m7_positive_split import witness
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7
    import m7_campaign as campaign
    import m7_life as life
    import m7_soak_window as window
    import m7_staffing as staffing
    from m7_positive_split import witness


Q = set("CC2 CG6 IM5 Q4 SO0 SO1 SO2 SO3 SO5 SO6 SO7 WK0 WS1 WS2 WS3 WS4".split())
R47 = set("CG6 IM5 NW2 NW4 SO2 SO6 WK0 WS1 WS2 WS3 WS4".split())
R86 = R47 | {"NW0", "ST8"}


class SoakWindowTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.packages, gates, scenarios, _, exits = m7.parse()
        cls.scenarios = scenarios
        cls.checks = m7.scenario_receipts(cls.packages, scenarios, exits)
        cls.edges, cls.phase, _, _ = m7.graph(cls.packages, gates, scenarios)
        cls.deps = m7.release_barriers(cls.edges, cls.phase)
        _, cls.seed = staffing.compare(cls.packages, cls.edges, cls.phase)
        cls.ticks = staffing.durations(cls.packages, cls.deps)

    def check_jobs(self, jobs, seed, ticks, result):
        self.assertEqual(jobs.keys(), self.deps.keys())
        occupied = {o: set() for o in range(1, 6)}
        totals = dict.fromkeys(self.packages, 0)
        for k, job in jobs.items():
            ready = max((jobs[v].end for v in self.deps[k]), default=0)
            self.assertIs(type(job.start), int)
            self.assertIs(type(job.end), int)
            self.assertGreaterEqual(job.start, ready, k)
            self.assertEqual(job.end - job.start, ticks[k], k)
            if self.phase.get(k) not in ("Q", "R", "S"):
                self.assertEqual(job, seed[k], k)
            if not result["cross_trained"] or seed[k].start < result["r_cut_day"] * 2:
                self.assertEqual(job.owner, seed[k].owner, k)
            # A handoff that costs nothing is no work. Below it's held to the end of what it comes from, which may be Q's.
            if ticks[k] and seed[k].start < result["r_cut_day"] * 2 and self.phase.get(k) != "Q":
                self.assertEqual(job, seed[k], k)
            if not ticks[k]:
                self.assertIsNone(job.owner)
                self.assertEqual(job.start, ready)
                continue
            self.assertIs(type(job.owner), int)
            self.assertIn(job.owner, occupied)
            slots = range(job.start, job.end)
            self.assertTrue(occupied[job.owner].isdisjoint(slots), k)
            occupied[job.owner].update(slots)
            totals[k.split(".")[0]] += len(slots)
        self.assertEqual(totals, {k: 2 * v["baseline_days"] for k, v in self.packages.items()})
        self.assertEqual(sum(totals.values()), 6607)
        self.assertEqual(result["owner_days"], 3303.5)
        self.assertLess(max(jobs[k].end for k in ("ED12", "ED13", "ED14")), jobs["D3"].end)
        self.assertLessEqual(max(jobs[k].end for k in ("LC0", "ED7", "GK0")),
                             min(jobs[f"LC{i}"].start for i in range(1, 18)))
        through = set()
        for p in m7.PHASES:
            active = {k for k, phase in self.phase.items() if phase == p and ticks[k]}
            through.update(active)
            for keys in (active, through):
                self.assertEqual(max(seed[k].end for k in keys), max(jobs[k].end for k in keys), p)
            if p in ("Q", "R"):
                self.assertEqual(result[p.lower()+"_day"], max(jobs[k].end for k in through) / 2)
        delta = [(jobs[k].end - seed[k].end) / 2 for k in self.phase if ticks[k]]
        self.assertEqual(result["largest_delay_days"], max(delta))
        self.assertEqual(result["earlier"], sum(d < 0 for d in delta))
        self.assertEqual(result["later"], sum(d > 0 for d in delta))
        self.assertEqual(result["owner_changes"], sum(v.owner != seed[k].owner for k, v in jobs.items()))

    def check_frozen_window(self, jobs, seed, ticks, row):
        # Independent lower bound conditional on this exact R cut. The
        # zero-cost handoff still requires BS0 in the parent-price case.
        chain = ("BS0", "BS2.volume_handle", "BS2", "HI8", "NW2")
        for a, b in zip(chain, chain[1:]):
            self.assertIn(a, self.deps[b])
        cut = int(2*row["r_cut_day"])
        self.assertLessEqual(cut, seed["BS0"].start)
        self.assertGreaterEqual(jobs["BS0"].start, cut)
        self.assertEqual(row["r_cut_day"], {"parent": 383.5, "priced": 382.5, "positive": 381.5}[row["model"]])
        self.assertEqual(sum(ticks[k] for k in chain), 119)
        floor = cut + 119
        self.assertGreaterEqual(jobs["NW2"].end, floor)
        if row["cross_trained"]:
            self.assertEqual(2 * row["input_day"], floor)
            self.assertEqual(jobs["NW2"].end, floor)

        # Prefix jobs spanning the boundary occupy their owner on BOTH
        # sides. Simulate time off as a competing reservation. All five
        # are busy at this cut even when no assignment straddles it.
        crossing = {k for k, j in seed.items() if j.start < cut < j.end}
        self.assertEqual(crossing, {"parent": {"CB4", "IS0", "PX0", "ST0"}, "priced": {"CB4", "IM1", "IS0", "PX0"},
                                    "positive": {"CB4", "IM1", "IS0", "PX0"}}[row["model"]])
        for k in crossing:
            self.assertEqual(jobs[k], seed[k])
        for owner in range(1, 6):
            leave = staffing.Assignment(cut, cut+1, owner)
            with self.assertRaisesRegex(ValueError, "overlaps"):
                staffing.verify(dict(jobs, leave=leave), dict(self.deps, leave=set()), dict(ticks, leave=1))

        # LC9 ends with the last S125 input, except with all effort on the parents and every job with its owner: then
        # half a day before it.
        # No calendar reserves S trials or recalls before L32.
        h = jobs["H.ready"].end
        self.assertEqual(h, jobs["L32"].start)
        self.assertEqual(h, jobs["CR5"].end)
        self.assertEqual(jobs["LC9"].end, h - (1 if row["model"] == "parent" and not row["cross_trained"] else 0))
        for sid, last in (("S108", "LC9"), ("S123", "LC9"), ("S125", "CR5")):
            providers = {k for k, row in self.checks[sid].items() if "S" in row["roles"]}
            self.assertIn("LC9", providers)
            self.assertIn(last, providers)
            self.assertEqual(max(jobs[k].end for k in providers), jobs[last].end)

    def test_delivery_inputs_keep_the_stage_assignments(self):
        # The active calendar can use more than five slots. Replaying the
        # historical optimizer would lose helper assignments and stage limits.
        with patch.object(window, "fit", side_effect=AssertionError), patch("sys.stdout", new_callable=StringIO) as out:
            window.main(["--json"])
        result = json.loads(out.getvalue())
        self.assertEqual(result["model"], "delivery")
        self.assertEqual(result["strategy"], "8/30/4")
        self.assertEqual(result["assignment_time_unit"], "working day")
        self.assertEqual(result["m6_handoff"], "unverified")
        self.assertNotIn("r_cut_day", result)
        self.assertEqual(result["stage_slots"], {"A": 8, "B": 30, "H": 4})
        self.assertEqual(result["middle_skills"], {"12": 7, "23": 9, "34": 8, "45": 2, "51": 4})
        self.assertEqual((result["content_days"], result["after_signed_S_days"]), (34, 25.5))
        self.assertEqual((result["a_day"], result["s_day"], result["finish_day"]), (32, 174.5, 200))
        jobs = {j["id"]: j for j in result["assignments"]}
        self.assertEqual(len(jobs), len(result["assignments"]))
        self.assertEqual(jobs.keys(), self.phase.keys())
        self.assertEqual(result["owner_days"], sum(j["effort"] for j in jobs.values()))
        self.assertEqual(result["owner_days"], 3323)
        self.assertEqual(result["coordination_days"], 19.5)
        self.assertEqual(sum(len(j["helpers"]) for j in jobs.values()), 39)
        self.assertEqual(jobs["LC8"]["start"] - max(jobs[k]["end"] for k in ("LC0", "ED7", "GK0")), 34)
        for key in ("LC9", "AK20"):
            self.assertEqual(jobs[key]["end"], jobs["L32"]["start"])
        self.assertEqual(jobs["L36"]["end"], result["finish_day"])
        self.assertEqual(result["inputs"], {"S47": sorted(R47), "S86": sorted(R86)})
        self.assertEqual(result["q_input_finish_days"], {k: jobs[k]["end"] for k in Q})
        self.assertEqual(result["input_finish_days"], {k: jobs[k]["end"] for k in R86})
        self.assertEqual(max((jobs[k]["end"], k) for k in Q), (108, "WS4"))
        self.assertEqual(max((jobs[k]["end"], k) for k in R86), (126.5, "NW2"))
        self.assertEqual((result["q_input_day"], result["input_day"]), (108, 126.5))
        self.assertEqual((result["q_day"], result["r_day"]), (129.5, 164))
        self.assertEqual((result["workdays_until_q"], result["workdays_until_r"]), (21.5, 37.5))
        self.assertEqual(result["workdays_after_q_and_inputs_until_r"], 34.5)
        for key in Q | R86:
            job = jobs[key]
            self.assertEqual(job["phase"], self.phase[key])
            self.assertEqual(job["stage"], "A" if self.phase[key] == "A" else "B")
            self.assertIn(job["lead"], range(1, result["stage_slots"][job["stage"]] + 1))
            for helper in job["helpers"]:
                self.assertLessEqual(helper["end"], job["end"])
                self.assertNotEqual(helper["slot"], job["lead"])

    def test_active_projection_rejects_a_stale_phase_or_receipt(self):
        if __package__:
            from . import m7_delivery
        else:
            import m7_delivery
        delivery = m7_delivery.build()
        for record, key, value in ((delivery["jobs"]["NW4"], "phase", "Q"),
                                   (delivery["jobs"]["L32"], "start", 174),
                                   (delivery, "content_days", 33),
                                   (delivery["receipts"]["Q"], "receipt_ready_day", 140),
                                   (delivery["receipts"]["R"], "integration_finish_day", 146.5),
                                   (delivery, "days", 711)):
            with self.subTest(key=key), patch.object(m7_delivery, "build", return_value=delivery), \
                    patch.dict(record, {key: value}), self.assertRaisesRegex(ValueError, "delivery"):
                window.plan()

    def test_five_owner_switch_keeps_half_day_assignments(self):
        with patch("sys.stdout", new_callable=StringIO) as out:
            window.main(["--five-owner", "--json"])
        result = json.loads(out.getvalue())
        self.assertEqual((result["model"], result["assignment_time_unit"]), ("parent", "half-day"))
        self.assertEqual({j["id"] for j in result["assignments"]}, self.deps.keys())
        self.assertEqual(max(j["end"] for j in result["assignments"]), 1407)

    def test_calendars(self):
        for model, before_q, after_q, before, fixed, cross, changes, end in (
                ("parent", 355.5, 332.0, 528.0, 464.5, 443.0, 98, 703.5),
                ("priced", 357.0, 335.5, 508.5, 443.5, 442.0, 97, 703.0),
                ("positive", 356.0, 334.5, 507.5, 442.5, 441.0, 97, 702.0)):
            if model == "positive":
                ticks, seed = witness(self.packages, self.deps, self.phase)
            elif model == "priced":
                ticks = staffing.price_interfaces(self.packages, self.deps)
                _, seed = staffing.compare(self.packages, self.edges, self.phase, priced=True)
            else:
                ticks, seed = self.ticks, self.seed
            for flexible, after in ((False, fixed), (True, cross)):
                with self.subTest(model=model, flexible=flexible):
                    row, jobs, phase = window.plan(model == "priced", model == "positive",
                                                   cross_trained=flexible, five_owner=model == "parent")
                    self.assertEqual(phase, self.phase)
                    self.assertEqual(row["cross_trained"], flexible)
                    self.assertEqual(row["owner_changes"], changes if flexible else 0)
                    self.assertEqual(row["inputs"], {"S47": sorted(R47), "S86": sorted(R86)})
                    for keys, field, prior, target in ((Q, "q_input_finish_days", before_q, after_q),
                                                       (R86, "input_finish_days", before, after)):
                        self.assertEqual(row[field], {k: jobs[k].end / 2 for k in keys})
                        self.assertEqual(max(row[field].values()), target)
                        self.assertEqual(max(seed[k].end for k in keys) / 2, prior)
                    self.assertTrue(all(jobs[k].end <= seed[k].end for k in Q))
                    self.assertEqual((row["q_prior_day"], row["q_input_day"]), (before_q, after_q))
                    self.assertEqual((row["prior_input_day"], row["input_day"]), (before, after))
                    self.assertEqual(max(job.end for job in jobs.values()), 2 * end)
                    self.assertEqual(row["finish_day"], end)
                    self.assertEqual(row["m6_handoff"], "unverified")
                    self.assertTrue(row["same_phase_receipts"])
                    self.check_jobs(jobs, seed, ticks, row)
                    self.check_frozen_window(jobs, seed, ticks, row)

    def test_trial_hours_and_recall_are_separate_from_engineering(self):
        for stage, campaigns, studies, hours in (("S", 4, 10, 879), ("H", 24, 20, 3358)):
            original, additional = campaign.template(stage)["runs"], life.template(stage)["runs"]
            self.assertEqual((len(original), len(additional)), (campaigns, studies))
            self.assertEqual({row["intervals"][-1]["hour"] for row in original}, {100})
            self.assertEqual(sum(row["intervals"][-1]["hour"] for row in original+additional), hours)
        # A synthetic clock only. Make the second arm supply the last
        # rehearsal recall and try an H start at exactly that second.
        review = campaign.Review()
        last = campaign.timestamp("2020-01-01T00:00:00Z", "end")
        recall = "2020-01-08T00:00:00Z"
        review.check_recall("S", "last study", last, campaign.timestamp(recall, "recall"))
        sample = dict(start_utc=recall, end_utc="2020-01-08T10:00:00Z", hour=10, active_seconds=36000)
        review.checkpoint(sample, "H", "pending", "H", 0, None)
        self.assertEqual(review.issues, ["H must start after all S recalls"])
        # With a later start, elapsed breaks cannot replace active play.
        # Include an overnight interruption and four interview gaps.
        review.issues.clear()
        previous, end = 0, None
        start = review.last_rehearsal_recall + timedelta(seconds=1)
        for hour in campaign.HOURS:
            active = (hour-previous)*3600
            finish = start + timedelta(seconds=active, hours=12 if hour == 25 else 0)
            sample = dict(start_utc=start.strftime("%Y-%m-%dT%H:%M:%SZ"),
                          end_utc=finish.strftime("%Y-%m-%dT%H:%M:%SZ"),
                          hour=hour, active_seconds=active)
            end = review.checkpoint(sample, "H", "pending", "H", previous, end)
            previous, start = hour, end + timedelta(minutes=15)
        self.assertFalse(review.issues)
        self.assertEqual(end-review.last_rehearsal_recall, timedelta(hours=113, seconds=1))
        review.identity("participant_id", "1"*16, "S")
        with self.assertRaises(ValueError):
            review.identity("participant_id", "1"*16, "H")

    def test_no_substitution_across_soak_roles(self):
        for sid, key, field, phase, replacement in (
                ("S44", "SO7", "roles", "Q", None), ("S47", "WS1", "roles", "Q", None),
                ("S86", "NW4", "roles", "R", "rerun"), ("S86", "WS2", "roles", "R", "owner"),
                ("S86", "NW2", "via", "R", []), ("S86", "ST8", "fixtures", "R", ["S47.Q"])):
            checks = {s: deepcopy(self.checks[s]) for s in ("S44", "S47", "S86")}
            target = checks[sid][key][field]
            if replacement is None:
                del target[phase]
            else:
                target[phase] = replacement
            with self.assertRaises(ValueError):
                window._soak_inputs(self.packages, self.scenarios, checks)

    def test_malformed_seed_controls_and_missing_fixture(self):
        with self.assertRaises(ValueError):
            window.plan(True, True)
        for bad in ({"five_owner": 1}, {"cross_trained": None}):
            with self.assertRaises(ValueError):
                window.plan(**bad)
        with patch.object(m7, "parse", return_value=m7.parse()), patch.dict(m7.RERUNS), self.assertRaises(ValueError):
            del m7.RERUNS["S86"]
            window.plan()
        for keys in ((), ("unknown",), ("D0",)):
            with self.assertRaises(ValueError):
                window.fit(self.seed, self.deps, self.phase, self.ticks, keys)
        for phases in (dict(self.phase, D0="missing"), dict(self.phase, NW4="Q"),
                       {**self.phase, "H.ready": "B1"}):
            with self.assertRaises(ValueError):
                window.fit(self.seed, self.deps, phases, self.ticks, R86)
        for bad in (replace(self.seed["D0"], owner=True), replace(self.seed["D0"], start=0.0)):
            with self.assertRaises(ValueError):
                window.fit(dict(self.seed, D0=bad), self.deps, self.phase, self.ticks, R86)
        with self.assertRaises(ValueError):
            window.fit(self.seed, self.deps, self.phase, self.ticks, R86, cross_trained=1)

    def test_reassignment_cannot_pass_as_fixed_even_when_schedule_is_valid(self):
        # A permutation of owner numbers after H.ready preserves every time and dependency.
        changed = {k: replace(j, owner=1+j.owner % 5) if j.owner and self.phase[k] == "H" else j
                   for k, j in self.seed.items()}
        self.assertEqual(staffing.verify(changed, self.deps, self.ticks), 1407)
        with patch.object(window, "_fixed", return_value=changed), self.assertRaises(ValueError):
            window.fit(self.seed, self.deps, self.phase, self.ticks, R86)


if __name__ == "__main__":
    unittest.main()
