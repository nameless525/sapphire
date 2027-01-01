"""Check the S108 planning arithmetic separately from witnessed evidence review."""
from collections import Counter
from contextlib import redirect_stdout
from copy import deepcopy
from io import StringIO
from itertools import combinations
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_trial_calendar as calendar
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_trial_calendar as calendar


class TrialCalendarTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.work = calendar.engineering()

    def test_work_play_and_labor(self):
        self.assertEqual(self.work, dict(before_S_days=180.5, after_signed_S_days=25.5))
        for cap, first, peak_s, peak_h in ((5, 163.2, 67, 214), (10, 103.2, 120, 400),
                                           (15, 83.2, 164, 568), (20, 73.2, 199, 718)):
            for lag in (1, 2):
                p = calendar.project(self.work, cap, lag)
                s, h = p["S"], p["H"]
                self.assertEqual((s["participants"], h["participants"]), (14, 44))
                self.assertEqual((s["active_hours"], h["active_hours"]), (879, 3358))
                self.assertEqual((s["interview_hours_per_side"], h["interview_hours_per_side"]),
                                 (18.0, 64))
                self.assertEqual((s["review_hours"], h["review_hours"]), (252, 760))
                self.assertEqual(p["person_hours"], 9650.0)
                self.assertTrue(all("observer_reservation" not in row for row in (s, h, p)))
                self.assertEqual(s["peak_weekly_observer_hours"], peak_s)
                self.assertEqual(h["peak_weekly_observer_hours"], peak_h)
                self.assertEqual(s["pacing_slots"], ["S/life/continuity/1"])
                self.assertEqual(h["pacing_slots"], ["H/life/continuity/1", "H/life/continuity/2"])
                self.assertEqual(p["S_start_week"], 36.1)
                self.assertAlmostEqual(p["H_work_start_week"], 36.1 + s["weeks"])
                self.assertAlmostEqual(p["final_start_week"], p["H_work_start_week"] + 5.1)
                self.assertAlmostEqual(p["elapsed_weeks"], p["final_start_week"] + h["weeks"])
                self.assertEqual(p["elapsed_weeks"], first + 2 * (lag - 1))
                for wave in (s, h):
                    self.assertEqual(wave["campaign_weeks"], (99 // cap) + 1 + lag)
                    self.assertEqual(wave["life_weeks"], (299 // cap) + 1 + lag)

    def test_historical_five_owner_schedule_changes_only_engineering(self):
        historical = calendar.engineering(five_owner=True)
        self.assertEqual(historical, dict(before_S_days=670.5, after_signed_S_days=33.5))
        for lag in (1, 2):
            old = calendar.project(historical, 10, lag, stagger=4)
            active = calendar.project(self.work, 10, lag, stagger=4)
            for field in ("S", "H", "person_hours", "observer_reservation"):
                self.assertEqual(old[field], active[field])
            self.assertAlmostEqual(old["elapsed_weeks"], 200.8 + 2*lag)
            self.assertAlmostEqual(old["elapsed_weeks"] - active["elapsed_weeks"], 99.6)
            for case, first in ((old, 217.8), (active, 118.2)):
                review = calendar.review_booking(case, 20)
                self.assertAlmostEqual(review["balanced_elapsed_weeks"], first + 2*(lag-1))
                self.assertAlmostEqual(review["arm_elapsed_weeks"], first + 6 + 2*(lag-1))

    def test_delivery_seal_boundaries(self):
        if __package__:
            from . import m7_delivery
        else:
            import m7_delivery
        plan = dict(receipts={"S": {"receipt_ready_day": 14.5}}, intervals={"H": {"days": 3.5}},
                    days=18, jobs={"AK20": {"end": 14}, "LC9": {"end": 14.5},
                                   "L32": {"start": 14.5}, "L36": {"end": 18}})
        # Exercise the input adapter without replacing the cached real plan.
        with patch.object(m7_delivery, "build", return_value=plan):
            read = calendar._delivery_ticks.__wrapped__
            self.assertEqual(read(), (29, 7))
            for key, field, value in (("AK20", "end", 15), ("LC9", "end", 15),
                                      ("L32", "start", 14), ("L36", "end", 17.5)):
                with self.subTest(key=key), patch.dict(plan["jobs"][key], {field: value}):
                    with self.assertRaisesRegex(ValueError, "seal assumptions"):
                        read()

    def test_cli_calendar_selection(self):
        for options, label, weeks in (([], "8/30/4", [103.2, 105.2]),
                                      (["--five-owner"], "Historical five-owner", [202.8, 204.8])):
            with self.subTest(label=label), redirect_stdout(StringIO()) as output:
                calendar.main([*options, "--hours", "10", "--json", "--review-hours", "20"])
                result = json.loads(output.getvalue())
                self.assertIn(label, result["assumptions"])
                self.assertIsNone(result["qualification"])
                self.assertIn("historical review", result["assumptions"])
                self.assertEqual([row["elapsed_weeks"] for row in result["cases"]], weeks)
                for row in result["cases"]:
                    calendar.verify_booking(row)
                    for key, days in result["engineering"].items():
                        self.assertEqual(row["booking_inputs"][key], days)

    def test_registered_calendars_include_daily_review_and_shift_every_h_job(self):
        for pace, weeks in ((10, 105.8), (15, 85.8), (20, 75.8), (24, 71.8), (25, 69.8)):
            args = [] if pace == 10 else ["--continuity-hours", str(pace)]
            with self.subTest(pace=pace), redirect_stdout(StringIO()) as output:
                calendar.main([*args, "--json"])
                result = json.loads(output.getvalue())
                plan = result["qualification"]
                self.assertEqual(plan["conditional"], pace != 10)
                self.assertEqual(plan["release_weeks"], [weeks, weeks+2])
                self.assertEqual(plan["readers"], {
                    "S": dict(script_readers=12, script_days=2, human_readers=12, human_days=4),
                    "H": dict(script_readers=24, script_days=1, human_readers=28, human_days=6)})
                self.assertEqual(len(result["cases"]), 2)
                for i, row in enumerate(result["cases"]):
                    calendar.verify_booking(row)
                    self.assertEqual(row["active_hours_per_week"], 10)
                    self.assertEqual(row["continuity_hours_per_week"], pace)
                    self.assertEqual(row["elapsed_weeks"], weeks + 2*i)
                    self.assertEqual(row["H_work_start_week"], plan["milestone_weeks"]["S.SIGN"][i])
                    self.assertAlmostEqual(row["H_work_start_week"], 36.1 + row["S"]["weeks"] + 6/5)
                    self.assertAlmostEqual(row["final_start_week"], row["H_work_start_week"] + 5.1)
                    self.assertEqual(row["final_start_week"], plan["h_jobs"]["L36"]["end"][i])
                    for job in plan["h_jobs"].values():
                        self.assertGreaterEqual(job["start"][i], row["H_work_start_week"])
                    with self.assertRaisesRegex(ValueError, "review already included"):
                        calendar.review_booking(row, 20)
                    with self.assertRaisesRegex(ValueError, "timeline"):
                        calendar.verify_booking(dict(row, H_work_start_week=row["H_work_start_week"]-1.2))

    def test_unregistered_sensitivity_has_no_release_projection(self):
        for options in (["--continuity-hours", "30"], ["--hours", "20"], ["--off", "S:2"],
                        ["--stagger"], ["--five-owner"]):
            with self.subTest(options=options), redirect_stdout(StringIO()) as output:
                calendar.main([*options, "--json"])
                result = json.loads(output.getvalue())
                self.assertIsNone(result["qualification"])
                self.assertIn("Sensitivity only", result["assumptions"])
                for row in result["cases"]:
                    calendar.verify_booking(row)

    def test_all_slots_and_blackouts(self):
        p = calendar.project(self.work, 13, 2, [("S", 1), ("H", 6), ("H", 10)], 9)
        seen = set()
        life = dict(native=2, month=15, resident=6, neighborhood=12, upbringing=20,
                    absence=6, wilderness=6, town=100, fantasy=12, continuity=300)
        for stage, off in (("S", {1}), ("H", {6, 10})):
            wave = p[stage]
            observer = Counter()
            for slot, row in wave["slots"].items():
                self.assertNotIn(slot, seen)
                seen.add(slot)
                wave_id, arm, name, rep = slot.split("/")
                self.assertEqual(wave_id, stage)
                expected = life[name] if arm == "life" else 100
                hours = row["play_week_hours"]
                self.assertEqual(sum(h for w, h in hours), expected)
                last = 0
                for week, active in hours:
                    self.assertNotIn(week, off)
                    self.assertGreater(week, last)
                    self.assertTrue(0 < active <= (9 if name == "continuity" else 13))
                    observer[week] += active
                    last = week
                self.assertNotIn(row["recall_week"], off)
                self.assertEqual(row["recall_week"] - last, 2)
                self.assertLessEqual(row["recall_week"], wave["weeks"])
            self.assertEqual(max(observer.values()), wave["peak_weekly_observer_hours"])
        self.assertEqual(len(seen), 58)

    def test_recall_conflict_moves_play_before_enrollment(self):
        # A rigid seven-day plan can take longer than the fourteen-day plan.
        short, long = (calendar.wave("S", 10, lag, [31]) for lag in (1, 2))
        self.assertEqual((short["weeks"], long["weeks"]), (33, 32))
        self.assertEqual(short["slots"]["S/life/continuity/1"]["play_week_hours"][-1], (32, 10))
        self.assertEqual((short["campaign_weeks"], long["campaign_weeks"]), (11, 12))

    def test_shorter_campaign_can_set_the_pace(self):
        h = calendar.wave("H", 10, 1, continuity_hours=35)
        self.assertEqual(h["weeks"], 11)
        self.assertEqual(len(h["pacing_slots"]), 26)
        self.assertNotIn("H/life/continuity/1", h["pacing_slots"])

    def test_small_calendar_against_all_subsets(self):
        for bits in range(64):
            off = {w + 1 for w in range(6) if bits & (1 << w)}
            free = [w for w in range(1, 11) if w not in off]
            for lag in (1, 2):
                for hours in (1, 4, 6, 10):
                    # At least ceil(hours/3) occupied weeks. Enumerate them.
                    expected = min(days[-1] + lag for days in combinations(free, (hours + 2)//3)
                                   if days[-1] + lag not in off)
                    _, actual = calendar._book(hours, 3, lag, off)
                    self.assertEqual(actual, expected)

    def check_slots(self, stage, wave, lag):
        # Rebuild absolute UTC minute bookings from the two independent forms.
        expected = {}
        for row in calendar.m7_campaign.template(stage)["runs"]:
            expected[f'{stage}/campaign/{row["route"]}/{row["magic"]}'] = row
        for row in calendar.m7_life.template(stage)["runs"]:
            expected[f'{stage}/life/{row["study"]}/{row["replicate"]}'] = row
        self.assertEqual(wave["slots"].keys(), expected.keys())
        devices, observers = {}, {}
        needed, load, interviews = Counter(), Counter(), Counter()
        for key, record in wave["slots"].items():
            row = expected[key]
            family = row["tier"] + "/" + row["os"]
            hours = row["intervals"][-1]["hour"]
            needed[family] += (hours + 9) // 10
            self.assertEqual(record["device"].rsplit("/", 1)[0], family)
            times = []
            weeks = Counter()
            for w, day, minute, observer in record["sessions"]:
                self.assertTrue(1 <= w < wave["weeks"] and 1 <= day <= 5)
                self.assertTrue(540 <= minute <= 960 and minute % 15 == 0)
                self.assertTrue(1 <= observer <= wave["observers"])
                start = (7*(w-1) + day-1)*1440 + minute
                if times:
                    self.assertGreaterEqual(start - times[-1], 75)
                times.append(start)
                observers.setdefault((w, observer), []).append(start)
                weeks[w] += 1
            self.assertEqual(len(times), hours)
            self.assertEqual(list(weeks.items()), record["play_week_hours"])
            self.assertLessEqual(max(weeks.values()), 10)
            load.update(weeks)
            devices.setdefault(record["device"], []).append((times[0], times[-1] + 75))
            for checkpoint in row["intervals"]:
                interviews[times[checkpoint["hour"]-1] + 60] += 1
            recall = times[-1] + 60 + lag * 10080
            self.assertEqual(recall // 10080 + 1, record["recall_week"])
            interviews[recall] += 1
            interviews[recall + 15] += 1

        weekly = Counter()
        for (week, _), starts in observers.items():
            self.assertLessEqual(len(starts), 28)
            starts.sort()
            self.assertTrue(all(b-a >= 75 for a, b in zip(starts, starts[1:])))
            weekly[week] += 75 * len(starts)
        # Sum the booked minutes, excluding idle gaps, checkpoint staff and recalls.
        reserved = sum(weekly.values()) / 60
        extra = reserved - wave["active_hours"]
        self.assertEqual(wave["observer_reservation"], dict(
            turnaround_hours=extra, reserved_observer_hours=reserved,
            person_hours_including_holds=wave["person_hours"] + extra,
            peak_weekly_observer_hours=max(weekly.values()) / 60,
            peak_weekly_hours_per_observer=max(map(len, observers.values())) * 75 / 60))
        reset = []
        for spans in devices.values():
            spans.sort()
            for (_, end), (start, _) in zip(spans, spans[1:]):
                self.assertGreater(start // 10080, end // 10080)
                self.assertGreaterEqual(start-end, 63*60 + 45)
                reset.append(start-end)
        self.assertEqual(min(reset), 60 * wave["shortest_reset_hours"])
        self.assertEqual(Counter(k.rsplit("/", 1)[0] for k in devices), wave["device_counts"])
        self.assertEqual(max(load.values()), wave["peak_weekly_observer_hours"])
        self.assertEqual(sum(interviews.values()) / 4, wave["interview_hours_per_side"])
        self.assertEqual(max(interviews.values()), wave["peak_interviewers"])
        self.assertLessEqual(max(interviews.values()), 2 if stage == "S" else 3)
        if wave["peak_interviewers"] == 1:
            self.assertLessEqual(max(Counter(t // 1440 for t in interviews).values()), 20)
            self.assertLessEqual(max(Counter(t // 10080 for t in interviews).values()), 32)
        self.assertEqual(max(interviews) // 10080 + 1, wave["weeks"])
        return needed

    def test_staggered_device_and_observer_floors(self):
        for lag in (1, 2):
            case = calendar.project(self.work, 10, lag, stagger=4)
            self.assertAlmostEqual(case["elapsed_weeks"], 101.2 + 2*lag)
            self.assertEqual(case["person_hours"], 9650.0)
            for stage, devices, hours in (("S", 10, 879), ("H", 17, 3358)):
                r = case[stage]
                demand = self.check_slots(stage, r, lag)
                self.assertEqual(r["weeks"], 30 + lag)  # 300 hours at <=10 a week
                self.assertEqual(r["device_counts"], {k: (v+29)//30 for k, v in demand.items()})
                self.assertEqual(sum(r["device_counts"].values()), devices)
                self.assertEqual(r["peak_weekly_observer_hours"], (hours+29)//30)

    def test_one_interviewer_keeps_each_players_device_observers_and_weeks(self):
        for phones in (3, 4):
            for lag in (1, 2):
                earlier = calendar.project(self.work, 10, lag, stagger=phones)
                booked = calendar.project(self.work, 10, lag, stagger=phones, solo_interviewer=True)
                self.assertEqual(booked["elapsed_weeks"], earlier["elapsed_weeks"])
                self.assertEqual(booked["person_hours"], 9650.0)
                for stage in ("S", "H"):
                    old, new = earlier[stage], booked[stage]
                    self.check_slots(stage, new, lag)
                    self.assertEqual(new["peak_interviewers"], 1)
                    self.assertGreaterEqual(new["shortest_reset_hours"], old["shortest_reset_hours"])
                    self.assertEqual(new["peak_weekly_observer_hours"], old["peak_weekly_observer_hours"])
                    for key, row in new["slots"].items():
                        prior = old["slots"][key]
                        for field in ("device", "play_week_hours", "recall_week"):
                            self.assertEqual(row[field], prior[field])
                        self.assertEqual(Counter((s[0], s[3]) for s in row["sessions"]),
                                         Counter((s[0], s[3]) for s in prior["sessions"]))
                        days = Counter(s[:2] for s in row["sessions"])
                        self.assertLessEqual(max(days.values()), 2 if stage == "S" else 3)

    def test_single_interviewer_rejects_incompatible_bookings(self):
        for options in (dict(solo_interviewer=True), dict(stagger=4, solo_interviewer=1)):
            with self.assertRaises(ValueError):
                calendar.wave("S", 10, 1, **options)
        # An appointment pinned twice to one session cannot be repaired by changing its time.
        slots = {"only": {"sessions": [(1, 1, 540, 1)]}}
        def impossible():
            session = slots["only"]["sessions"][0]
            return [(session[2] + 60, session)] * 2
        with self.assertRaisesRegex(ValueError, "no single-interviewer booking"):
            calendar._rebook(slots, impossible, lambda: 0)

    def test_three_phone_limit(self):
        for lag in (1, 2):
            case = calendar.project(self.work, 10, lag, stagger=3)
            self.assertAlmostEqual(case["elapsed_weeks"], 102.2 + 2*lag)
            r = case["H"]
            demand = self.check_slots("H", r, lag)
            self.assertEqual(demand["ML/Android"], 92)
            self.assertEqual(r["device_counts"]["ML/Android"], 3)
            self.assertEqual(sum(r["device_counts"].values()), 16)
            self.assertEqual(r["weeks"], (92 + 2)//3 + lag)
        for options in (dict(stagger=2), dict(stagger=4, off=[5]), dict(stagger=4, continuity_hours=11)):
            with self.assertRaises(ValueError):
                calendar.wave("H", 10, 1, **options)

    def test_complete_packet_review(self):
        case = calendar.project(self.work, 10, 1, stagger=4)
        booking = calendar.review_booking(case, 20)
        self.assertAlmostEqual(booking["S_play_start_week"], 38.1)
        self.assertAlmostEqual(booking["balanced_H_work_start_week"], 71.1)
        self.assertAlmostEqual(booking["balanced_H_play_start_week"], 78.2)
        self.assertAlmostEqual(booking["arm_elapsed_weeks"], 124.2)
        self.assertAlmostEqual(booking["balanced_elapsed_weeks"], 118.2)
        self.assertEqual(booking["H"]["balanced_hours_each"], [176, 156])
        self.assertEqual(len(booking["S"]["transfer"]), 2)
        self.assertEqual(len(booking["H"]["transfer"]), 8)
        for cap in (0, True, 20.5, 41):
            with self.assertRaises(ValueError):
                calendar.review_booking(case, cap)
        del case["H"]["slots"]["H/life/town/1"]
        with self.assertRaises(ValueError):
            calendar.review_booking(case, 20)

    def test_staggered_observer_reservations(self):
        for phones in (3, 4):
            for lag in (1, 2):
                for solo in (False, True):
                    case = calendar.project(self.work, 10, lag, stagger=phones, solo_interviewer=solo)
                    self.assertEqual(case["booking_inputs"]["observer_turnaround_minutes"], 15)
                    self.assertEqual(case["person_hours"], 9650.0)
                    self.assertEqual(case["observer_reservation"], dict(
                        turnaround_hours=1059.25, reserved_observer_hours=5296.25,
                        person_hours_including_holds=10709.25))
                    for stage, peak, one in (("S", 37.5, 35.0), ("H", 140, 35)):
                        claim = case[stage]["observer_reservation"]
                        self.assertEqual(claim["peak_weekly_observer_hours"], peak)
                        self.assertEqual(claim["peak_weekly_hours_per_observer"], one)

    def test_verify_observer_reservations_before_repricing(self):
        case = json.loads(json.dumps(calendar.project(self.work, 10, 1, stagger=4)))
        rows = case, case["S"], case["H"]
        for row in rows:
            claim = row.pop("observer_reservation")
            with self.assertRaisesRegex(ValueError, "observer reservation"):
                calendar.verify_booking(case)
            for key, value in claim.items():
                row["observer_reservation"] = dict(claim, **{key: value - 0.25})
                with self.subTest(key=key), self.assertRaisesRegex(ValueError, key):
                    calendar.review_booking(case, 20)
            row["observer_reservation"] = claim
        # A coordinated edit to both wave and overall totals must also fail.
        for row in (case, case["H"]):
            row["observer_reservation"]["turnaround_hours"] -= 1
        with self.assertRaisesRegex(ValueError, "H turnaround_hours"):
            calendar.verify_booking(case)
        for row in rows:
            del row["observer_reservation"]
        with self.assertRaisesRegex(ValueError, "missing observer reservation"):
            calendar.verify_booking(case)
        case["booking_inputs"]["observer_turnaround_minutes"] = 0
        with self.assertRaisesRegex(ValueError, "observer_turnaround_minutes"):
            calendar.verify_booking(case)
        # Exports predating observer holds remain usable without inferred new claims.
        del case["booking_inputs"]["observer_turnaround_minutes"]
        self.assertAlmostEqual(calendar.review_booking(case, 20)["balanced_elapsed_weeks"], 118.2)
        self.assertTrue(all("observer_reservation" not in row for row in rows))
        concurrent = calendar.project(self.work, 10, 1)
        for level in (None, "S", "H"):
            row = concurrent if level is None else concurrent[level]
            row["observer_reservation"] = {}
            with self.assertRaises(ValueError):
                calendar.verify_booking(concurrent)
            del row["observer_reservation"]

    def test_all_pair_loads(self):
        # Independent enumeration by transfer counts of each run length.
        from itertools import product
        case = calendar.project(self.work, 10, 1)
        for stage, originals, sets in (("S", 4, 1), ("H", 24, 2)):
            baseline = 11*originals, 34*sets
            candidates = []
            for campaigns, short, town, long in product(range(originals+1), range(8*sets+1),
                                                        range(sets+1), range(sets+1)):
                delta = 11*campaigns - 2*short - 5*town - 13*long
                peak = max(baseline[0] - delta, baseline[1] + delta)
                candidates.append((peak, campaigns+short+town+long))
            for cap in range(1, 41):
                r = calendar.review_booking(case, cap)[stage]
                self.assertEqual(r["arm_hours_each"], list(baseline))
                self.assertEqual(r["script_weeks"], (24+cap-1)//cap)
                moved = set(r["transfer"])
                self.assertTrue(moved <= case[stage]["slots"].keys())
                self.assertEqual(len(moved), len(r["transfer"]))
                loads = [0, 0]
                for key in case[stage]["slots"]:
                    life = "/life/" in key
                    hours = 11 if not life else 13 if "/continuity/" in key else 5 if "/town/" in key else 2
                    loads[life != (key in moved)] += hours
                self.assertEqual(r["balanced_hours_each"], loads)
                self.assertEqual(2*sum(loads)+96, case[stage]["review_hours"])
                self.assertEqual((r["balanced_weeks"], len(moved), max(loads)),
                                 min(((peak+cap-1)//cap, count, peak) for peak, count in candidates))

    def test_recheck_saved_review_without_dispatch(self):
        # Replay the historical 419-package witness at its saved prices.
        work = dict(before_S_days=397.5, after_signed_S_days=16.5)
        case = calendar.project(work, 10, 2, stagger=3)
        case["review_booking"] = calendar.review_booking(case, 1)
        saved = json.loads(json.dumps(case, sort_keys=True))
        review = saved["review_booking"]
        # At one hour per week the optimum transfers in both directions.
        self.assertEqual(review["H"]["balanced_hours_each"], [166, 166])
        self.assertIn("H/life/town/1", review["H"]["transfer"])
        with patch.object(calendar, "_review_pairs", side_effect=AssertionError):
            calendar.verify_booking(saved)
        self.assertEqual(calendar.review_booking(saved, 20)["balanced_elapsed_weeks"], 162.8)
        self.assertEqual(review["hours_per_reviewer_week"], 1)
        for field in ("S_play_start_week", "arm_H_work_start_week", "balanced_H_play_start_week",
                      "arm_elapsed_weeks", "balanced_elapsed_weeks"):
            stale = dict(review, **{field: review[field] - 0.1})
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, field):
                calendar.verify_booking(dict(saved, review_booking=stale))

    def test_reject_invalid_review_transfers_and_charges(self):
        case = calendar.project(self.work, 10, 1)
        review = calendar.review_booking(case, 20)
        h = review["H"]
        moves = h["transfer"]
        for change in (dict(transfer=moves[:1] * 8),
                       dict(transfer=moves[:-1] + ("S/life/town/1",)),
                       dict(transfer=moves[:-1] + ("H/life/town/1",)),
                       dict(transfer=moves[:-1] + ([],)),
                       dict(balanced_hours_each=[175, 157]),
                       dict(arm_hours_each=[264.0, 68]),
                       dict(script_weeks=1), dict(arm_weeks=13), dict(balanced_weeks=8)):
            stale = dict(review, H=dict(h, **change))
            with self.subTest(change=change), self.assertRaises(ValueError):
                calendar.review_booking(dict(case, review_booking=stale), 20)
        for cap in (True, 0, 20.0, 41):
            with self.subTest(cap=cap), self.assertRaisesRegex(ValueError, "capacity"):
                calendar.verify_booking(dict(case, review_booking=dict(review, hours_per_reviewer_week=cap)))
        slower = dict(h, transfer=(), balanced_hours_each=h["arm_hours_each"], balanced_weeks=h["arm_weeks"])
        stale = dict(review, H=slower, balanced_elapsed_weeks=review["arm_elapsed_weeks"])
        with self.assertRaisesRegex(ValueError, "balanced review duration"):
            calendar.verify_booking(dict(case, review_booking=stale))

    def test_bad_inputs(self):
        for cap in (0, -1, 41, True, 10.5):
            with self.assertRaises(ValueError):
                calendar.wave("S", cap, 1)
            with self.assertRaises(ValueError):
                calendar.wave("H", 10, 1, continuity_hours=cap)
        for lag in (0, 3, True, 1.5):
            with self.assertRaises(ValueError):
                calendar.wave("S", 10, lag)
        for off in ([("R", 1)], [("S", 0)], [("H", True)]):
            with self.assertRaises(ValueError):
                calendar.project(self.work, 10, 1, off)

    def test_fresh_projection_audits_dispatched_sessions(self):
        stagger = calendar._stagger

        def incomplete(stage, assignments, slots, *args):
            charges = stagger(stage, assignments, slots, *args)
            next(iter(slots.values()))["sessions"].pop()
            return charges

        with patch.object(calendar, "_stagger", incomplete):
            with self.assertRaisesRegex(ValueError, "session count"):
                calendar.project(self.work, 10, 1, stagger=4)

    def test_reprice_saved_plans_independently(self):
        for options in (dict(off=[("S", 31)]), dict(stagger=3), dict(stagger=4, solo_interviewer=True)):
            case = calendar.project(self.work, 10, 1, **options)
            expected = calendar.review_booking(case, 20)
            saved = json.loads(json.dumps(case, sort_keys=True))
            with patch.object(calendar, "_book", side_effect=AssertionError), \
                    patch.object(calendar, "_stagger", side_effect=AssertionError):
                self.assertEqual(calendar.review_booking(saved, 20), expected)
                # Earlier exports carry only the inventory, peaks and dates.
                saved.pop("booking_inputs")
                with patch.object(calendar, "engineering", return_value=self.work):
                    self.assertEqual(calendar.review_booking(saved, 20), expected)

    def test_reject_impossible_sessions_before_review(self):
        case = calendar.project(self.work, 10, 1, stagger=4)
        player = "H/campaign/adventurer/mundane"
        first = case["H"]["slots"][player]["sessions"][0]
        for key, i, session, reason in (
                (player, 0, (True, 1, 540, 1), "session fields"),
                (player, 0, (1, 6, 540, 1), "session time"),
                (player, 0, (1, 1, 540, 5), "observer"),
                (player, 1, first, "session order"),
                # Different starts still occupy the same observer's turnaround.
                ("H/campaign/adventurer/selective", 0, (1, 1, 675, 1), "observer overlap")):
            copy = deepcopy(case)
            copy["H"]["slots"][key]["sessions"][i] = session
            with self.subTest(key=key, session=session), self.assertRaisesRegex(ValueError, reason):
                calendar.review_booking(copy, 20)
        copy = deepcopy(case)
        copy["H"]["slots"]["H/life/town/2"]["device"] = copy["H"]["slots"]["H/life/town/1"]["device"]
        with self.assertRaisesRegex(ValueError, "overlapping device"):
            calendar.review_booking(copy, 20)
        case["booking_inputs"]["solo_interviewer"] = True
        with self.assertRaisesRegex(ValueError, "interviewer"):
            calendar.review_booking(case, 20)

    def test_second_quarter_of_recall_conflicts_with_checkpoint(self):
        case = calendar.project(self.work, 10, 1, stagger=3, solo_interviewer=True)
        slots = case["H"]["slots"]
        end = slots["H/campaign/adventurer/widespread"]["sessions"][-1]
        regular = slots["H/campaign/scholar/widespread"]["sessions"]
        checkpoint = slots["H/campaign/scholar/mundane"]["sessions"]
        # Keep the same observer shifts. The checkpoint now starts 15 minutes
        # into the other player's recall, exactly one week after their final hour.
        regular[6], checkpoint[9] = checkpoint[9], regular[6]
        self.assertEqual(checkpoint[9][:3], (end[0] + 1, end[1], end[2] + 15))
        with self.assertRaisesRegex(ValueError, "interviewer limit"):
            calendar.review_booking(case, 20)

    def test_reject_stale_counts_costs_and_dates_without_repair(self):
        for options in ({}, dict(stagger=3, solo_interviewer=True)):
            case = calendar.project(self.work, 10, 2, **options)
            for field, value in (("S_start_week", 0.0), ("H_work_start_week", 80.0),
                                 ("elapsed_weeks", 144.8), ("person_hours", 1.0),
                                 ("recall_days", 7), ("active_hours_per_week", True)):
                with self.subTest(field=field), self.assertRaises(ValueError):
                    calendar.review_booking(dict(case, **{field: value}), 20)
            wave = case["S"]
            for field, value in (("off", [1]), ("off", [32]), ("review_hours", 134),
                                 ("active_hours", 778), ("peak_weekly_observer_hours", 1),
                                 ("interview_hours_per_side", 16), ("shortest_reset_hours", 100.0)):
                with self.subTest(field=field), self.assertRaises(ValueError):
                    calendar.review_booking(dict(case, S=dict(wave, **{field: value})), 20)
            row = wave["slots"]["S/life/continuity/1"]
            row["play_week_hours"].pop()
            unchanged = deepcopy(case)
            with self.assertRaisesRegex(ValueError, "active hours"):
                calendar.review_booking(case, 20)
            self.assertEqual(case, unchanged)

    def test_reject_missing_script_even_if_repriced(self):
        template = calendar.m7_campaign.template

        def duplicate(stage):
            form = template(stage)
            form["scripted"][-1] = form["scripted"][0]
            return form

        with patch.object(calendar.m7_campaign, "template", duplicate):
            with self.assertRaisesRegex(ValueError, "scripts"):
                calendar.project(self.work, 10, 2)

    def test_reject_skipped_interviews_even_if_repriced(self):
        for module in (calendar.m7_campaign, calendar.m7_life):
            template = module.template

            def skip(stage):
                form = template(stage)
                longest = max(form["runs"], key=lambda r: len(r["intervals"]))
                longest["intervals"].pop(2)
                return form

            with self.subTest(module=module), patch.object(module, "template", skip):
                with self.assertRaisesRegex(ValueError, "checkpoint hours"):
                    calendar.project(self.work, 10, 2)


if __name__ == "__main__":
    unittest.main()
