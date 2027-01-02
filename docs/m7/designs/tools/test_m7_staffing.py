"""Run with python3 -B designs/tools/test_m7_staffing.py -v."""
from dataclasses import replace
from graphlib import TopologicalSorter
from io import StringIO
from itertools import product
import json
import math
import os
from pathlib import Path
import random
import subprocess
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7, m7_staffing as staffing
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7
    import m7_staffing as staffing


class CalendarChecks:
    """Exercise the same graph at both the original and current package prices."""

    @classmethod
    def setUpClass(cls):
        cls.packages, gates, scenarios, _, _ = m7.parse()
        cls.edges, cls.phase, _, _ = m7.graph(cls.packages, gates, scenarios)
        if cls.original:
            cls.packages = {k: dict(row, baseline_days=row["original_days"]) for k, row in cls.packages.items()}
        cls.joined = m7.release_barriers(cls.edges, cls.phase)
        cls.ticks = staffing.durations(cls.packages, cls.joined)
        cls.summary, cls.jobs = staffing.compare(cls.packages, cls.edges, cls.phase)
        cls.priced_summary, cls.priced_jobs = staffing.compare(cls.packages, cls.edges, cls.phase, priced=True)
        cls.campaign_consumers = gates["LC0"]["consumers"]
        cls.campaign_spike_inputs = [k for k in scenarios["S107"]["packages"] if cls.phase[k] == "Q"]

    def test_s107_q_inputs_finish_before_any_campaign_consumer_starts(self):
        self.assertEqual(set(self.campaign_spike_inputs), {"LC0", "GK0", "ED7"})
        for key in self.campaign_consumers:
            self.assertLessEqual(set(self.campaign_spike_inputs), self.joined[key])
        # The parent FIFO calendar used to start LC work 23 ticks early.
        # Recreate both ready queues separately from candidate selection.
        for priced in (False, True):
            jobs = self.priced_jobs if priced else self.jobs
            ticks = staffing.price_interfaces(self.packages, self.joined) if priced else self.ticks
            order = {k: i for i, k in enumerate([*self.packages, *m7.PARTS])}
            fifo = staffing.dispatch(self.joined, ticks, 0, order)
            for policy, schedule in (("FIFO", fifo), ("optimized", jobs)):
                with self.subTest(priced=priced, policy=policy):
                    ready = max(schedule[k].end for k in self.campaign_spike_inputs)
                    self.assertLessEqual(ready, min(schedule[k].start for k in self.campaign_consumers))

    def test_fifo_baseline_uses_plan_ties_after_all_handoffs(self):
        for priced in (False, True):
            with self.subTest(priced=priced):
                ticks = staffing.price_interfaces(self.packages, self.joined) if priced else self.ticks
                self.check_fifo(ticks, self.priced_summary if priced else self.summary)

    def check_fifo(self, ticks, summary):
        # Simulate the joined graph directly, one half-day at a time, without
        # dispatch's heaps, topological sorter or separate barrier intervals.
        waiting = dict(self.joined)
        pending, running, done = [], {}, set()
        order = [*self.packages, *m7.PARTS]
        for now in range(sum(ticks.values()) + 1):
            for k in list(running):
                if running[k] == now:
                    done.add(k)
                    del running[k]
            while True:
                ready = [k for k in waiting if not ticks[k] and waiting[k] <= done]
                if not ready:
                    break
                for k in ready:
                    done.add(k)
                    del waiting[k]
            if len(done) == len(self.joined):
                break
            for k in order:
                if k in waiting and waiting[k] <= done:
                    pending.append(k)
                    del waiting[k]
            while pending and len(running) < 5:
                k = pending.pop(0)
                running[k] = now + ticks[k]
        self.assertEqual(done, set(self.joined))
        self.assertEqual(summary["fifo_days"], now / 2)
        self.assertEqual(summary["fifo_idle_owner_days"], (5 * now - sum(ticks.values())) / 2)
        saved = now / 2 - summary["optimized_days"]
        self.assertGreater(saved, 0)
        self.assertEqual(summary["saved_days"], saved)
        self.assertEqual(summary["reduction_percent"], round(200 * saved / now, 2))

    def test_independent_owner_calendar_and_barriers(self):
        self.assertEqual(set(self.jobs), set(self.packages) | set(m7.PARTS) | {"A.receipt", "H.ready"})
        occupied = set()
        for key, job in self.jobs.items():
            if key in self.packages:
                self.assertEqual(job.end - job.start, self.packages[key]["baseline_days"] * 2)
                self.assertIn(job.owner, range(1, 6))
                for t in range(job.start, job.end):
                    self.assertNotIn((job.owner, t), occupied)
                    occupied.add((job.owner, t))
            else:
                self.assertIsNone(job.owner)
                self.assertEqual(job.start, job.end)
                self.assertEqual(job.start, max((self.jobs[v].end for v in self.joined[key]), default=0), key)
            for prereq in self.joined[key]:
                self.assertLessEqual(self.jobs[prereq].end, job.start)
        self.assertEqual(len(occupied), self.owner_days * 2)
        self.assertEqual(self.summary["owner_days"], self.owner_days)
        self.assertLessEqual(max(self.jobs[k].end for k in ("ED12", "ED13", "ED14")) + 1, self.jobs["D3"].end)
        a, h = self.jobs["A.receipt"].end, self.jobs["H.ready"].end
        for key, phase in self.phase.items():
            job = self.jobs[key]
            if phase == "A":
                self.assertLessEqual(job.end, a)
            elif phase == "H":
                self.assertGreaterEqual(job.start, h)
            else:
                self.assertGreaterEqual(job.start, a)
                self.assertLessEqual(job.end, h)

    def test_priced_calendar_preserves_each_parent_budget_and_all_edges(self):
        jobs = self.priced_jobs
        self.assertNotIn("positive_split_optimum_proven", self.summary)
        self.assertEqual(jobs.keys(), self.joined.keys())
        billed = dict.fromkeys(self.packages, 0)
        occupied = set()
        self.assertEqual(len(m7.PARTS), 75)
        for key, row in jobs.items():
            ready = max((jobs[v].end for v in self.joined[key]), default=0)
            self.assertGreaterEqual(row.start, ready)
            if key in ("A.receipt", "H.ready"):
                self.assertEqual((row.start, row.end, row.owner), (ready, ready, None))
                continue
            duration = row.end - row.start
            self.assertGreaterEqual(duration, 1)
            self.assertIn(row.owner, range(1, 6))
            if key in m7.PARTS:
                self.assertEqual(duration, {"Q7.first_pair": 3}.get(key, 1))
            billed[key.split(".")[0]] += duration
            for time in range(row.start, row.end):
                slot = row.owner, time
                self.assertNotIn(slot, occupied)
                occupied.add(slot)
        self.assertEqual(billed, {k: 2 * row["baseline_days"] for k, row in self.packages.items()})
        self.assertEqual(len(occupied), self.owner_days * 2)
        self.assertLessEqual(max(jobs[k].end for k in ("ED12", "ED13", "ED14")) + 1, jobs["D3"].end)

    def test_unlimited_owners_reach_the_reported_critical_paths(self):
        # Replay earliest finishes with the private D3 start and a final
        # half-day for integration. No owner queues in this model.
        order = list(TopologicalSorter(m7.completion_dependencies(self.joined)).static_order())
        parent, priced = (136, 135.5) if self.original else (232.5, 232)
        for report, jobs, days in ((m7.global_critical_path, self.jobs, parent),
                                   (m7.priced_critical_path, self.priced_jobs, priced)):
            end = {}
            for key in order:
                start = max((end[v] for v in self.joined[key]), default=0)
                end[key] = start + jobs[key].end - jobs[key].start
                if key == "D3":
                    end[key] = max(end[key], 1 + max(end[v] for v in ("ED12", "ED13", "ED14")))
            self.assertEqual(max(end.values()), days * 2)
            duration, chain = report(self.edges, self.phase, self.packages)
            self.assertEqual(duration, days)
            for before, after in zip(chain, chain[1:]):
                self.assertIn(before, self.joined[after])
            self.assertEqual(sum(jobs[k].end - jobs[k].start for k in chain), 2 * days)


class StaffingTests(CalendarChecks, unittest.TestCase):
    """Original estimates retain the schedule regressions for the 2,008-day plan."""

    original = True
    owner_days = 2007.5

    def test_original_track_budgets(self):
        self.assertEqual(sum(self.ticks[f"AK{i}"] for i in range(12, 21)), 320)
        self.assertEqual(sum(self.ticks[f"LC{i}"] for i in range(18)), 656)

    def test_d3_can_overlap_the_build_but_needs_one_final_tick_after_it(self):
        ticks = dict(D3=3, ED12=2, ED13=2, ED14=2)
        deps = {k: set() for k in ticks}
        jobs = {k: staffing.Assignment(0, duration, i) for i, (k, duration) in enumerate(ticks.items(), 1)}
        self.assertEqual(staffing.verify(jobs, deps, ticks), 3)
        for k in ("ED12", "ED13", "ED14"):
            # No owner collision, duration change or broken start dependency.
            late = {**jobs, k: replace(jobs[k], start=1, end=3)}
            with self.subTest(late=k), self.assertRaisesRegex(ValueError, "D3.*integration"):
                staffing.verify(late, deps, ticks)

    def test_d3_dispatch_reserves_only_the_final_tick_in_either_direction(self):
        # No other job finishes when D3 must start. The reverse calendar
        # likewise needs to release all three inputs one tick into D3.
        ticks = dict(D3=4, ED12=7, ED13=7, ED14=7)
        deps = {k: set() for k in ticks}
        order = {k: i for i, k in enumerate(ticks)}
        for rule, jobs in (
                ("fifo", staffing.dispatch(deps, ticks, 0, order)),
                ("priority", staffing.dispatch(deps, ticks, 0, None)),
                ("tail", staffing.dispatch(deps, ticks, 0, None, tail=True)),
                ("backward", staffing.backward_schedule(deps, ticks, order))):
            with self.subTest(rule=rule):
                self.assertEqual(staffing.verify(jobs, deps, ticks), 8)
                self.assertEqual((jobs["D3"].start, jobs["D3"].end), (4, 8))
                for k in ("ED12", "ED13", "ED14"):
                    self.assertEqual(jobs[k].end, 7)

        # An input can itself start later than D3 if the merge still fits.
        ticks.update(D3=10, setup=2)
        deps.update(setup=set(), ED12={"setup"})
        jobs = staffing.dispatch(deps, ticks, 0, None)
        self.assertEqual(staffing.verify(jobs, deps, ticks), 10)
        self.assertEqual((jobs["D3"].start, jobs["ED12"].start), (0, 2))

    def test_repriced_build_keeps_private_overlap_and_a_valid_merge(self):
        packages = {**self.packages, "ED12": dict(self.packages["ED12"], baseline_days=12.5),
                    "ED3": dict(self.packages["ED3"], baseline_days=3.0)}
        for priced in (False, True):
            with self.subTest(priced=priced):
                summary, jobs = staffing.compare(packages, self.edges, self.phase, priced=priced)
                self.assertEqual(summary["owner_days"], self.summary["owner_days"])
                self.assertLess(jobs["D3"].start, jobs["ED12"].end)
                self.assertLessEqual(jobs["ED12"].end + 1, jobs["D3"].end)
                self.assertLessEqual(summary["lower_bound_days"], summary["optimized_days"])
                self.assertLessEqual(summary["optimized_days"], summary["fifo_days"])

    def test_reflected_handoffs_close_on_producer_not_late_consumer(self):
        edges = dict(root=set(), gate={"root"}, second={"gate"}, long={"root"}, short={"second"})
        ticks = dict(root=1, gate=0, second=0, long=6, short=1)
        jobs = staffing.backward_schedule(edges, ticks, dict.fromkeys(edges, 0))
        self.assertEqual(staffing.verify(jobs, edges, ticks), 7)
        self.assertEqual(jobs["short"].start, 6)
        for key in ("gate", "second"):
            self.assertEqual(jobs[key], staffing.Assignment(1, 1, None))

    def test_scoring_a_merge_still_checks_each_finish_reservation(self):
        ticks = dict(D3=4, ED12=7, ED13=7, ED14=7)
        edges, phase = {k: set() for k in ticks}, dict.fromkeys(ticks, "A")
        rank = dict.fromkeys(ticks, 0)
        assign = staffing._dispatcher(edges, ticks, 0, score_phase=phase)
        self.assertEqual(assign(rank, score_only=True), (8, (8,)))
        scorer = staffing._receipt_scorer(edges, ticks, phase, assign(rank), 0)
        self.assertEqual(scorer(list(rank)), (8, (8,)))
        self.assertEqual(scorer(list(rank), [("D3", "ED12")]), {("D3", "ED12"): (8, (8,))})

    def test_discrete_parent_accounting_bound_and_gap(self):
        a = {k for k, p in self.phase.items() if p == "A"}
        # D0 and I11 are serial. Between them there's room for more work than there is, so a path bounds A.
        self.assertEqual({k for k in a if not self.edges[k]}, {"D0"})
        self.assertEqual({k for k in a - {"D0"} if self.edges[k] <= {"D0"}}, {"I0", "ED12", "ED13", "ED14"})
        self.assertEqual(a.difference(*(self.edges[k] for k in a)), {"I11"})
        serial = {"D0", "I11"}
        self.assertEqual(sum(self.ticks[k] for k in a - serial), 130)
        self.assertEqual(sum(self.ticks[k] for k in serial), 7)
        a_chain = ["D0", "I0", "I1", "I4", "I5", "D5", "I18", "I11"]
        for before, after in zip(a_chain, a_chain[1:]):
            self.assertIn(before, self.edges[after])
        self.assertEqual(sum(self.ticks[k] for k in a_chain), 40)
        self.assertLess(130, 5 * (40 - 7) - 1)
        middle = sum(self.ticks[k] for k, p in self.phase.items() if p not in ("A", "H"))
        self.assertEqual((middle + 4) // 5, 767)
        h_chain = ["L32", "L33.stet_schema", "L34", "L35", "L36"]
        for before, after in zip(h_chain, h_chain[1:]):
            self.assertIn(before, self.edges[after])
        self.assertEqual(sum(self.ticks[k] for k in h_chain), 32)
        self.assertEqual([self.summary["intervals"][k]["lower_bound_days"] for k in ("A", "B1-S", "H")],
                         [20, 383.5, 16])
        self.assertEqual(self.summary["lower_bound_days"], 419.5)
        self.assertEqual(self.summary["optimized_days"], 419.5)
        self.assertTrue(self.summary["elapsed_optimum_proven"])
        self.assertEqual(self.summary["receipt_h_deadline_day"], 403.5)
        self.assertEqual(self.summary["optimized_idle_owner_days"], 90)

    def test_cumulative_receipts_preserve_parallel_integration(self):
        rows = self.summary["phase_receipts"]
        self.assertEqual(list(rows), m7.PHASES)
        self.assertEqual(self.summary["receipt_wait_days"], 0)
        previous = 0
        for p, row in rows.items():
            finish = max(self.jobs[k].end for k in self.packages if self.phase[k] == p) / 2
            self.assertEqual(row["integration_finish_day"], finish)
            previous = max(previous, finish)
            self.assertEqual(row["receipt_ready_day"], previous)
        self.assertEqual(rows["A"]["receipt_ready_day"], self.jobs["A.receipt"].end / 2)
        self.assertEqual(rows["S"]["receipt_ready_day"], self.jobs["H.ready"].end / 2)
        self.assertEqual(rows["H"]["receipt_ready_day"], self.summary["optimized_days"])
        self.assertEqual([(p, r["rehearsal"], r["receipt_ready_day"])
                          for p, r in rows.items() if r["rehearsal"]],
                         [("F", "V1", 109), ("L", "V2", 149.5), ("P", "V3", 165), ("S", "V4", 403.5)])
        # C overlaps B2. M finishes before the preceding L receipt.
        self.assertEqual(self.phase["M0"], "C")
        self.assertLess(self.jobs["M0"].start / 2, rows["B2"]["receipt_ready_day"])
        self.assertEqual(rows["M"]["integration_finish_day"], 144.5)
        self.assertEqual(rows["M"]["receipt_ready_day"], rows["L"]["receipt_ready_day"])

    def test_window_fit_beats_opening_swap_and_preserves_early_receipts(self):
        # Recreate the original direct-successor priority schedule in the middle interval.
        keys = {k for k, p in self.phase.items() if p not in ("A", "H")} | {"H.ready"}
        local = {k: self.joined[k] & keys for k in keys}
        prior = staffing.dispatch(local, self.ticks, self.jobs["A.receipt"].end, None)
        self.assertEqual(prior["H.ready"].end - self.jobs["H.ready"].end, 8)
        self.assertEqual(self.summary["intervals"]["B1-S"]["policy"], "windows")
        seed, _ = staffing.receipt_schedule(local, self.ticks, self.jobs["A.receipt"].end, self.phase)
        opening = staffing.opening_swaps(local, self.ticks, self.phase, seed)
        self.assertEqual(opening["H.ready"].end - self.jobs["H.ready"].end, 0)
        opening_rows = staffing.phase_receipts(opening, self.phase)
        self.assertEqual([opening_rows[p]["receipt_ready_day"] for p in ("Q", "R")], [214.5, 389.5])
        old = staffing.phase_receipts(prior, self.phase)
        rows = self.summary["phase_receipts"]
        for p in old:
            self.assertLessEqual(rows[p]["receipt_ready_day"], old[p]["receipt_ready_day"])
            if p not in ("Q", "R"):
                self.assertEqual(rows[p]["receipt_ready_day"], opening_rows[p]["receipt_ready_day"])
        # The window brings Q forward by half a day and R back by as much. Q comes first, so it decides.
        self.assertEqual([rows[p]["receipt_ready_day"] for p in ("Q", "R")], [214, 390])
        self.assertLess(*([receipts[p]["receipt_ready_day"] for p in opening_rows] for receipts in (rows, opening_rows)))
        median = staffing.dispatch(local, self.ticks, self.jobs["A.receipt"].end, None, receipt_phase=self.phase)
        previous = staffing.phase_receipts(median, self.phase)
        # The median calendar finishes half a day later, which decides before any receipt does.
        self.assertEqual(self.jobs["H.ready"].end + 1, median["H.ready"].end)
        self.assertLess(staffing.schedule_score(opening, self.phase), staffing.schedule_score(median, self.phase))
        self.assertEqual(next(p for p in rows if p in previous and rows[p]["receipt_ready_day"]
                              != previous[p]["receipt_ready_day"]), "B1")
        for p in ("B1", "B2", "D", "F", "I", "J", "O", "P", "Q", "R", "S"):
            self.assertLess(rows[p]["receipt_ready_day"], previous[p]["receipt_ready_day"])
        for p in ("C", "E", "N"):
            self.assertEqual(rows[p]["receipt_ready_day"], previous[p]["receipt_ready_day"])
        # The median calendar brings G forward by a day and a half, and K, L and M by half a day.
        for p in ("G", "K", "L", "M"):
            self.assertLess(previous[p]["receipt_ready_day"], rows[p]["receipt_ready_day"])

    def test_local_path_before_rehearsal_keeps_the_late_join_on_time(self):
        # Five jobs feed a later join. Starting all five at once delays
        # the short chain that unlocks the check. Job e can wait until
        # tick 1 without moving the join at tick 2.
        ticks = dict(a=2, b=2, c=2, d=1, e=1, first=1, second=3, check=1, late=5)
        deps = {k: set() for k in ticks}
        deps.update(second={"first"}, check={"second"}, late=set("abcde"))
        for p, following, expected in (("D", "E", 6), ("E", "F", 5), ("K", "L", 5), ("O", "P", 5)):
            with self.subTest(phase=p):
                phase = dict.fromkeys(ticks, p)
                phase.update(check=following, late="Q")
                jobs, _ = staffing.receipt_schedule(deps, ticks, 0, phase)
                self.assertEqual(staffing.verify(jobs, deps, ticks), 7)
                self.assertEqual(jobs["late"].start, 2)
                self.assertEqual(jobs["check"].end, expected)

    def test_adjacent_priority_refinement_reaches_both_minima(self):
        # Starting both S jobs first leaves only three owners for R until
        # tick 5. Letting a short R job go first still fits the 5-tick S.
        ticks = dict(r0=4, r1=1, r2=1, r3=3, r4=4, s0=5, s1=6)
        phase = {k: k[0].upper() for k in ticks}
        deps = {k: set() for k in ticks}
        for refine, expected_r in ((False, 5), (True, 4)):
            jobs, _ = staffing.receipt_schedule(deps, ticks, 0, phase, refine=refine)
            self.assertEqual(staffing.verify(jobs, deps, ticks), 6)
            self.assertEqual(max(jobs[k].end for k in ticks if phase[k] == "R"), expected_r)
        # When the shorter S job opens, a single opening swap can do the same.
        order = ("s0", "s1", "r0", "r4", "r3", "r1", "r2")
        seed = staffing.dispatch(deps, ticks, 0, {k: i for i, k in enumerate(order)})
        opening = staffing.opening_swaps(deps, ticks, phase, seed)
        self.assertEqual(staffing.verify(opening, deps, ticks), 6)
        self.assertEqual(staffing.schedule_score(seed, phase), (6, (5, 6)))
        self.assertEqual(staffing.schedule_score(opening, phase), (6, (4, 6)))

    def test_rehearsal_refill_respects_outside_jobs_and_immediate_handoffs(self):
        phase = {p: p for p in m7.PHASES}
        jobs = {p: staffing.Assignment(i, i + 1, 1) for i, p in enumerate(phase)}
        jobs["G"], jobs["F"] = jobs["F"], jobs["G"]
        jobs["handoff"] = staffing.Assignment(jobs["F"].end, jobs["F"].end, None)
        deps = {k: set() for k in jobs}
        deps["handoff"] = {"F"}
        deps["I"] = {"handoff"}
        ticks = {k: j.end - j.start for k, j in jobs.items()}
        earlier = staffing.advance_rehearsals(jobs, deps, ticks, phase)
        self.assertEqual(earlier["F"], jobs["G"])
        self.assertEqual(earlier["I"], jobs["I"])
        self.assertEqual(earlier["handoff"].start, earlier["F"].end)
        self.assertEqual(staffing.verify(earlier, deps, ticks), len(phase))
        # An external consumer of G now needs its result in the original slot.
        deps["outside"] = {"G"}
        phase["outside"] = "I"
        ticks["outside"] = 1
        jobs["outside"] = staffing.Assignment(jobs["G"].end, jobs["G"].end + 1, 2)
        self.assertEqual(staffing.advance_rehearsals(jobs, deps, ticks, phase), jobs)

    def test_rehearsal_can_be_ready_with_the_previous_receipt(self):
        # G, E, F finish in that order. Swapping F and G allows E and F
        # to be checked together even though neither slot ends with E.
        phase = {p: p for p in m7.PHASES}
        jobs = {p: staffing.Assignment(i, i + 1, 1) for i, p in enumerate(phase)}
        jobs["G"], jobs["E"], jobs["F"] = jobs["E"], jobs["F"], jobs["G"]
        deps = {k: set() for k in phase}
        ticks = dict.fromkeys(phase, 1)
        earlier = staffing.advance_rehearsals(jobs, deps, ticks, phase)
        rows = staffing.phase_receipts(earlier, phase)
        self.assertEqual(rows["F"]["receipt_ready_day"], jobs["E"].end / 2)
        self.assertEqual(earlier["F"], jobs["G"])
        self.assertEqual(staffing.verify(earlier, deps, ticks), len(phase))

    def test_receipts_at_prefix_capacity(self):
        # Count work from the package register independently of graph depths
        # and dispatch. Even one fewer half-day cannot fit this much work.
        bounds = self.summary["receipt_lower_bound_days"]
        self.assertEqual(list(bounds), m7.PHASES[1:-1])
        for p, work, day in (("B1", 331, 53.5), ("B2", 417, 62), ("Q", 1937, 214)):
            prefix = m7.PHASES[1:m7.PHASES.index(p) + 1]
            self.assertEqual(sum(2 * row["baseline_days"] for row in self.packages.values()
                                 if row["phase"] in prefix), work)
            ticks = 2 * (day - 20)
            self.assertLess(5 * (ticks - 1), work)
            self.assertGreaterEqual(5 * ticks, work)
            self.assertEqual(bounds[p], day)
            if p == "B1":
                self.assertEqual(self.summary["phase_receipts"][p]["receipt_ready_day"], 54.5)
            else:
                self.assertEqual(self.summary["phase_receipts"][p]["receipt_ready_day"], day)

    def test_r_receipt_is_limited_by_the_final_s_jobs(self):
        chain = ["BS3.schema", "BS3", "BT2", "IS6", "IS8", "SC5", "LC9"]
        for before, after in zip(chain, chain[1:]):
            self.assertIn(before, self.edges[after])
        self.assertTrue(all(self.phase[k] == "S" for k in chain))
        path = sum(self.ticks[k] for k in chain)
        work = sum(self.ticks[k] for k in self.phase if self.phase[k] not in ("A", "S", "H"))
        window = self.jobs["H.ready"].end - self.jobs["A.receipt"].end
        self.assertEqual((path, work, window), (75, 3511, 767))
        # Every nonterminal S job precedes a terminal S sink (including SC10 and SC11).
        s = {k for k, p in self.phase.items() if p == "S"}
        sinks = s.difference(*(self.edges[k] for k in s))
        self.assertEqual(sinks, {"AK20", "CR5", "HI9", "LC9", "PX7", "SC10", "SC11"})
        self.assertEqual({k: self.ticks[k] for k in sinks},
                         dict(AK20=16, CR5=8, HI9=16, LC9=16, PX7=7, SC10=12, SC11=9))
        self.assertLessEqual(s - sinks, m7.reachable(["AK20", "HI9", "LC9", "SC10", "SC11"], self.edges))
        spare = 5 * window - work - sum(self.ticks[k] for k in s)
        self.assertEqual(spare, 2)
        self.assertEqual(self.summary["receipt_lower_bound_days"]["R"], 372.5)
        self.assertEqual(self.summary["phase_receipts"]["R"]["receipt_ready_day"], 390)
        self.assertEqual(self.summary["intervals"]["B1-S"]["r_bonus_ticks"], 35)
        # With 24 extra ticks even the full S chain fits after the work bound.
        relaxed = staffing.receipt_lower_bounds(self.edges, self.phase, self.ticks, 40, 40 + window + 24)
        self.assertEqual(relaxed["R"], 40 + 703)

    def test_priority_search_uses_smallest_winning_bonus_for_changed_costs(self):
        # Starting S after the first five R jobs keeps the same finish but
        # closes R earlier. S scores four units and R one before the bonus.
        # A tied score still prefers the longer S job.
        phase = {f"R{i}": "R" for i in range(9)}
        phase["S"] = "S"
        edges = {k: set() for k in phase}
        for scale in (1, 3):
            ticks = dict.fromkeys(phase, scale)
            ticks["S"] = 2 * scale
            jobs, bonus = staffing.receipt_schedule(edges, ticks, 0, phase)
            self.assertEqual(bonus, 3 * scale + 1)
            self.assertEqual(staffing.verify(jobs, edges, ticks), 3 * scale)
            self.assertEqual(staffing.phase_receipts(jobs, phase)["R"]["receipt_ready_day"], scale)

    def test_receipt_floor_counts_parallel_chains_and_shared_work_once(self):
        # Two five-tick arms feed the same two-tick join. By tick 6 both
        # arms and one tick of the join must run to meet the deadline of 7.
        phase = {str(i): "R" for i in range(19)}
        phase.update(left="S", right="S", join="S")
        ticks = dict.fromkeys(phase, 1)
        ticks.update(left=5, right=5, join=2)
        deps = {k: set() for k in phase}
        deps["join"] = {"left", "right"}
        floors = staffing.receipt_lower_bounds(deps, phase, ticks, 0, 7)
        self.assertEqual((floors["R"], floors["S"]), (6, 7))
        # The R-only work bound of four ticks is valid with enough slack.
        self.assertEqual(staffing.receipt_lower_bounds(deps, phase, ticks, 0, 11)["R"], 4)
        # The same work in sequence raises the floor even with ample slack.
        for i in range(1, 6):
            deps[str(i)] = {str(i - 1)}
        self.assertEqual(staffing.receipt_lower_bounds(deps, phase, ticks, 0, 15)["R"], 6)

    def test_terminal_width_spends_only_the_available_idle_ticks(self):
        # Sixteen S jobs feed two three-tick sinks. In the last three
        # ticks, finishing the prefix costs three idle slots per tick.
        # A zero-duration handoff after a sink cannot use another owner.
        for spare, expected in ((0, 10), (2, 10), (3, 9), (6, 8)):
            phase = {f"r{i}": "R" for i in range(28 - spare)}
            arms = {f"s{i}" for i in range(16)}
            phase.update(dict.fromkeys(arms, "S"), left="S", right="S", gate="S")
            ticks = dict.fromkeys(phase, 1)
            ticks.update(left=3, right=3, gate=0)
            deps = {k: set() for k in phase}
            deps.update(left=arms, right=arms, gate={"right"})
            with self.subTest(spare=spare):
                self.assertEqual(staffing.receipt_lower_bounds(deps, phase, ticks, 0, 10)["R"], expected)

    def test_window_replay_propagates_deadlines_and_keeps_invalid_fits_out(self):
        ticks = dict(a=5, b=5, c=5, d=3, e=2, first=2, second=3)
        phase = dict.fromkeys(ticks, "R")
        phase["second"] = "S"
        deps = {k: set() for k in ticks}
        deps["second"] = {"first"}
        seed = staffing.dispatch(deps, ticks, 0, {k: i for i, k in enumerate(ticks)})
        self.assertEqual(staffing.verify(seed, deps, ticks), 7)
        jobs = staffing.fit_window(deps, ticks, 0, phase, seed, {"R": 5, "S": 5})
        self.assertEqual(staffing.verify(jobs, deps, ticks), 5)
        self.assertEqual((jobs["first"].end, jobs["second"].start), (2, 2))
        # There is capacity for all the work by tick 5. The chain itself
        # cannot end by tick 4. Keep the original valid seed in this case.
        self.assertEqual(staffing.fit_window(deps, ticks, 0, phase, seed, {"R": 5, "S": 4}), seed)
        self.assertEqual(staffing.verify(seed, deps, ticks), 7)

    def test_second_window_cannot_discard_a_better_first_fit(self):
        # Both replays finish at tick 15. Refitting R/S advances R by one
        # tick but delays Q from 9 to 10, losing the first receipt tie.
        phase = {p: p for p in m7.PHASES if p not in ("Q", "R", "S")}
        ticks = dict.fromkeys(phase, 1)
        for p, costs in (("Q", [3, 2, 2, 1, 4, 5, 4]), ("R", [1, 5, 3, 3, 1, 4, 1]), ("S", [1, 3, 5])):
            for i, cost in enumerate(costs):
                phase[f"{p}{i}"] = p
                ticks[f"{p}{i}"] = cost
        deps = {k: set() for k in phase}
        deps.update(Q2={"Q0"}, R3={"R0"}, R5={"Q4"}, R6={"Q4"}, S0={"R1", "R0"}, S1={"Q1", "R1"})
        packages = {k: dict(phase=p, baseline_days=ticks[k] / 2) for k, p in phase.items()}
        _, jobs = staffing.compare(packages, deps, phase)
        finish, receipts = staffing.schedule_score(jobs, phase)
        self.assertEqual((finish, receipts[-4:]), (15, (9, 14, 14, 15)))

    def test_unmatched_elapsed_bound_only_reserves_proven_h_duration(self):
        # Three 3-tick and five 2-tick packages need 5 ticks on five owners.
        # The packing bound alone certifies only 4. Using the actual H start
        # as a universal deadline would silently assume an optimal H.
        phase = {p: p for p in m7.PHASES[:-1]}
        ticks = dict.fromkeys(phase, 1)
        for i, duration in enumerate([3] * 3 + [2] * 5):
            phase[f"h{i}"] = "H"
            ticks[f"h{i}"] = duration
        packages = {k: dict(phase=p, baseline_days=ticks[k] / 2) for k, p in phase.items()}
        summary, jobs = staffing.compare(packages, {k: set() for k in phase}, phase)
        self.assertFalse(summary["elapsed_optimum_proven"])
        self.assertEqual(summary["intervals"]["H"]["lower_bound_days"], 2)
        self.assertEqual(summary["receipt_h_deadline_day"], summary["optimized_days"] - 2)
        self.assertEqual(2 * summary["receipt_h_deadline_day"], jobs["H.ready"].end + 1)

    def test_score_prioritizes_finish_then_first_differing_receipt(self):
        phases = dict(a="B1", b="B2", c="C")

        def score(*ends):
            jobs = {key: staffing.Assignment(end - 1, end, owner)
                    for owner, (key, end) in enumerate(zip(phases, ends), 1)}
            return staffing.schedule_score(jobs, phases)

        self.assertLess(score(4, 8, 10), score(2, 3, 11))
        self.assertLess(score(4, 8, 10), score(5, 6, 10))
        self.assertLess(score(4, 7, 10), score(4, 8, 10))
        self.assertEqual(score(4, 2, 10), score(4, 3, 10))

    def test_reject_invalid_receipt_projection(self):
        rows = self.summary["phase_receipts"]
        for p, fields in [("M", dict(receipt_ready_day=148)), ("M", dict(integration_finish_day=150)),
                          ("F", dict(rehearsal="V2")), ("S", dict(receipt_ready_day=300))]:
            changed = {**rows, p: {**rows[p], **fields}}
            with self.subTest(p=p, fields=fields), self.assertRaisesRegex(ValueError, f"M7-{p}"):
                staffing.verify_receipts(changed, self.jobs, self.packages)
        with self.assertRaisesRegex(ValueError, "one receipt"):
            staffing.verify_receipts({p: r for p, r in rows.items() if p != "L"}, self.jobs, self.packages)

    def test_malformed_registers_and_assignments_fail_with_context(self):
        for days in (True, 0, -1, None, "1", 1.25, float("nan"), float("inf"), 10 ** 400):
            with self.subTest(days=days), self.assertRaisesRegex(ValueError, "X needs"):
                staffing.durations({"X": {"baseline_days": days}}, {"X"})
        with self.assertRaisesRegex(ValueError, "X needs"):
            staffing.durations({"X": {}}, {"X"})
        with self.assertRaisesRegex(ValueError, "I20.capture"):
            staffing.price_interfaces(self.packages, self.joined.keys() - {"I20.capture"})
        with self.assertRaisesRegex(ValueError, "duration for D0"):
            staffing.verify({**self.jobs, "D0": None}, self.joined, self.ticks)
        with self.assertRaisesRegex(ValueError, "phase for D0"):
            staffing.compare(self.packages, self.edges, {**self.phase, "D0": "S"})
        with self.assertRaisesRegex(ValueError, "Missing package"):
            staffing.compare({k: v for k, v in self.packages.items() if k != "D0"}, self.edges, self.phase)
        with self.assertRaisesRegex(ValueError, "every release phase"):
            staffing.compare({}, {}, {})
        # Boolean values would otherwise compare equal to day 1.
        jobs = {p: staffing.Assignment(0, 2, 1) for p in m7.PHASES}
        packages = {p: {"phase": p} for p in jobs}
        rows = staffing.phase_receipts(jobs, {p: p for p in jobs})
        for bad in (None, {}, {**rows["A"], "receipt_ready_day": True},
                    {k: v for k, v in rows["A"].items() if k != "rehearsal"}):
            with self.subTest(row=bad), self.assertRaisesRegex(ValueError, "M7-A"):
                staffing.verify_receipts({**rows, "A": bad}, jobs, packages)

    def test_cli_rejects_an_unreadable_plan_before_printing_json(self):
        with patch.object(m7, "parse", side_effect=OSError("Missing plan")), \
                patch.object(sys, "stderr", new_callable=StringIO) as err, \
                patch.object(sys, "stdout", new_callable=StringIO) as out:
            with self.assertRaises(SystemExit) as failure:
                staffing.main(["--json"])
            self.assertEqual(failure.exception.code, 2)
            self.assertIn("Missing plan", err.getvalue())
            self.assertFalse(out.getvalue())

    def test_reused_receipt_prefix_matches_a_fresh_tick_by_tick_calendar(self):
        rng = random.Random(7503)
        observed = set()

        def calendar():
            jobs = {}
            for now in range(start, start + sum(ticks.values()) + 1):
                done = {k for k, job in jobs.items() if job.end <= now}
                # Keys are in topological order, so one pass closes every
                # handoff chain, even when all owners are occupied.
                for k in ticks:
                    if k not in jobs and not ticks[k] and done.issuperset(deps[k]):
                        jobs[k] = staffing.Assignment(now, now, None)
                        done.add(k)
                ready = [k for k in ticks if k not in jobs and done.issuperset(deps[k])]
                ready.sort(key=lambda k: (rank[k], k))
                busy = {job.owner for job in jobs.values() if job.end > now}
                free = sorted(set(range(1, 6)) - busy)
                for k, owner in zip(ready, free):
                    jobs[k] = staffing.Assignment(now, now + ticks[k], owner)
                if len(jobs) == len(ticks):
                    return jobs
            self.fail("calendar could not close a generated DAG")

        for trial in range(80):
            start = rng.randrange(1, 10)
            deps, ticks, phase, score = {}, {}, {}, {}
            for n in range(rng.randrange(24, 45)):
                k = f"job{n}"
                deps[k] = rng.sample(list(ticks), rng.randint(0, min(3, n)))
                ticks[k] = rng.randint(0, 5)
                phase[k] = "PQRS"[min(n // 6, 3)]
                score[k] = rng.randrange(4)
            ticks["job12"] = ticks["job18"] = 1
            resume = None
            for bonus in (0, 2, 5, 1, 0):
                rank = {k: (min(2, "PQRS".index(p)),
                            score[k] - (bonus if p == "R" else 0)) for k, p in phase.items()}
                expected = calendar()
                if resume is None:
                    first = staffing.dispatch(deps, ticks, start, None, priority=rank)
                    self.assertEqual(first, expected)
                    cut = min(job.start for k, job in first.items() if phase[k] in "RS" and ticks[k])
                    prefix = {k: job for k, job in first.items() if job.start < cut}
                    if any(job.end > cut for job in prefix.values()):
                        observed.add("busy")
                    if any(job.start == cut and job.owner is None for job in first.values()):
                        observed.add("handoff")
                    resume = staffing._dispatcher(deps, ticks, cut, prefix=prefix, score_phase=phase)
                    evaluate = staffing._receipt_scorer(deps, ticks, phase, first, cut)
                self.assertEqual(resume(rank), expected, (trial, bonus))
                self.assertEqual(resume(rank, score_only=True), staffing.schedule_score(expected, phase),
                                 (trial, bonus))
                order = sorted((k for k in rank if ticks[k]), key=lambda k: (rank[k], k))
                self.assertEqual(evaluate(order), staffing.schedule_score(expected, phase))
                # Replay adjacent and non-adjacent swaps, including blocked
                # later jobs and ties. Compare every score with a fresh run.
                suffix = [k for k in order if expected[k].start >= cut]
                swaps = [(a, b) for i, a in enumerate(suffix) for b in suffix[i + 1:i + 4]
                         if expected[a].start <= expected[b].start][:4]
                scores = evaluate(order, swaps)
                for a, b in swaps:
                    position = {k: i for i, k in enumerate(order)}
                    position[a], position[b] = position[b], position[a]
                    self.assertEqual(scores[a, b], staffing.schedule_score(resume(position), phase))
        self.assertEqual(observed, {"busy", "handoff"})
        with self.assertRaisesRegex(ValueError, "cycle"):
            staffing.dispatch({"x": ["y"], "y": ["x"]}, {"x": 1, "y": 0}, 2, None, priority={})

    def test_serial_peeling_preserves_parallel_blocks(self):
        deps = {"start": set(), "gate": {"start"}, "middle": {"gate"}}
        deps.update({str(n): {"middle"} for n in range(6)})
        deps["join"] = set(map(str, range(6)))
        deps["end"] = {"join"}
        ticks = dict.fromkeys(deps, 6)
        ticks.update(start=1, gate=0, middle=1, join=0, end=2)
        self.assertEqual(staffing.lower_bound(deps, ticks), 16)
        self.assertEqual(staffing.lower_bound({"only": set()}, {"only": 5}), 5)

    def test_first_tick_capacity_respects_immediate_handoffs(self):
        # Four roots and six successors have enough work for two full
        # ticks, but only four owners can start. Freeing one more job via
        # an immediate handoff allows all five to start at once.
        deps = {str(n): set() if n < 4 else {"0"} for n in range(10)}
        ticks = dict.fromkeys(deps, 1)
        self.assertEqual(staffing.lower_bound(deps, ticks), 3)
        deps["gate"] = set()
        deps["4"] = {"gate"}
        ticks["gate"] = 0
        self.assertEqual(staffing.lower_bound(deps, ticks), 2)
        self.assertEqual(staffing.lower_bound({"a": set(), "b": set()}, {"a": 0, "b": 0}), 0)

    def test_simultaneous_handoffs_before_priority_dispatch(self):
        edges = {"a": set(), "b": set(), "first": {"a", "b"}, "second": {"first"},
                 "urgent": {"second"}, "tail": {"urgent"}}
        edges.update({str(n): {"a"} for n in range(5)})
        ticks = dict.fromkeys(edges, 1)
        ticks.update(first=0, second=0, tail=10)
        schedule = staffing.dispatch(edges, ticks, 0, None)
        self.assertEqual(schedule["urgent"].start, 1)
        self.assertEqual(staffing.verify(schedule, edges, ticks), 12)

    def test_reject_invalid_assignments(self):
        jobs = self.jobs
        mutations = [
            ("I2", dict(owner=jobs["D1"].owner), "overlap"),
            ("I2", dict(owner=6), "Invalid owner"),
            ("I2", dict(start=0, end=6), "prerequisites"),
            ("I2", dict(end=jobs["I2"].end + 1), "duration"),
            ("I2", dict(start=1.5, end=7.5), "time"),
            ("I2", dict(start="1"), "time"),
            ("I2", dict(end=None), "time"),
            ("H.ready", dict(owner=1), "handoff"),
            ("A.receipt", dict(start=0, end=0), "prerequisites"),
        ]
        for key, fields, error in mutations:
            with self.subTest(key=key, fields=fields), self.assertRaisesRegex(ValueError, error):
                staffing.verify({**jobs, key: replace(jobs[key], **fields)}, self.joined, self.ticks)
        with self.assertRaisesRegex(ValueError, "exactly"):
            staffing.verify({}, self.joined, self.ticks)
        with self.assertRaisesRegex(ValueError, "Unknown prerequisite for D0"):
            staffing.verify(jobs, {**self.joined, "D0": {"missing"}}, self.ticks)
        with self.assertRaisesRegex(ValueError, "half-days"):
            staffing.durations({"x": {"baseline_days": 0.75}}, ["x"])
        handoff = staffing.Assignment(0, 0, None)
        with self.assertRaisesRegex(ValueError, "cycle"):
            staffing.verify({"x": handoff, "y": handoff}, {"x": {"y"}, "y": {"x"}}, {"x": 0, "y": 0})
        with self.assertRaisesRegex(ValueError, "duration"):
            staffing.verify({"x": staffing.Assignment(0, -1, 1)}, {"x": set()}, {"x": -1})

    def test_original_priced_calendar(self):
        summary, jobs = self.priced_summary, self.priced_jobs
        self.assertEqual((summary["owner_days"], summary["interface_owner_days"]), (2007.5, 38.5))
        self.assertEqual(summary["intervals"]["A"]["policy"], "backward")
        self.assertEqual(summary["intervals"]["B1-S"]["policy"], "packed")
        self.assertEqual(summary["intervals"]["B1-S"]["r_bonus_ticks"], 36)
        self.assertEqual((jobs["A.receipt"].end, jobs["H.ready"].end), (40, 806))
        # Two spare half-day slots. Check actual assignments separately from floors.
        self.assertEqual(sum(job.end - job.start for k, job in jobs.items()
                             if self.phase.get(k) not in ("A", "H")), (806 - 40) * 5 - 2)
        self.assertEqual(max(jobs[k].end for k, p in self.phase.items() if p == "R"), 747)
        self.assertEqual(max(job.end for job in jobs.values()), 839)
        self.assertEqual(summary["optimized_idle_owner_days"], 90)
        for p, day, lb in (("B1", 53.5, 53), ("B2", 61.5, 61.5), ("Q", 214, 213.5), ("R", 373.5, 372), ("S", 403, 403)):
            self.assertEqual(summary["phase_receipts"][p]["receipt_ready_day"], day)
            self.assertEqual(summary["receipt_lower_bound_days"][p], lb)

    def test_priced_bound_over_all_positive_splits(self):
        # The only budgets with a part across a release barrier are those of R3, I20 and Q7.
        def interval(p):
            return p if p in ("A", "H") else "B1-S"

        crossing = {k for k in m7.PARTS if interval(self.phase[k]) != interval(self.phase[k.split(".")[0]])}
        self.assertEqual(crossing, {"R3.mobile", "I20.capture", "Q7.first_pair"})
        self.assertFalse(any(self.phase[k.split(".")[0]] == "A" for k in m7.PARTS))
        middle = sum(self.ticks[k] for k in self.packages if interval(self.phase[k]) == "B1-S")
        maximum_transfer = sum(self.ticks[k] - 1 for k in ("R3", "I20", "Q7"))
        self.assertEqual((middle, maximum_transfer), (3833, 14))
        self.assertEqual((middle - maximum_transfer + 4) // 5, 764)
        # All transfers conserve work before H. The serial endpoints cost
        # four idle slots per tick and the first parallel tick loses one.
        a = sum(self.ticks[k] for k in self.packages if self.phase[k] == "A")
        idle = 4 * (self.ticks["D0"] + self.ticks["I11"]) + 1
        self.assertEqual((a, idle), (137, 29))
        self.assertEqual((a + idle + middle + 4) // 5, 800)
        # The H path verified above now includes at least one schema tick.
        self.assertEqual({k for k in m7.PARTS if self.phase[k] == "H"}, {"L33.stet_schema"})
        self.assertEqual(sum(self.ticks[k] for k in ("L32", "L34", "L35", "L36")) + 1, 33)
        summary = self.priced_summary
        self.assertEqual([row["positive_split_lower_bound_days"] for row in summary["intervals"].values()],
                         [20, 382, 16.5])
        # R3.mobile and I20.capture lie on one of A's paths, so they can take little. Nothing ends before tick 805.
        self.assertEqual(summary["positive_split_prefix_lower_bound_days"], 402.5)
        self.assertTrue(summary["elapsed_optimum_proven"])
        self.assertFalse(summary["positive_split_optimum_proven"])
        self.assertEqual(summary["positive_split_lower_bound_days"], 419)
        self.assertEqual(summary["optimized_days"], 419.5)

    def test_packing_advances_blocked_prerequisites_together(self):
        # All owners start on independent work. At tick 2 three free up,
        # but only the first link of a two-job chain can start. Advancing
        # just the second link leaves two owners idle until tick 4.
        ticks = dict(a=2, b=2, c=4, d=4, e=2, first=1, second=1, q=2, r=2)
        phase = dict.fromkeys(ticks, "Q")
        phase["r"] = "R"
        deps = {k: set() for k in ticks}
        deps["second"] = {"first"}
        deps["q"] = deps["r"] = {"first", "second"}
        for i in range(5):
            k = f"s{i}"
            ticks[k] = 2
            phase[k] = "S"
            deps[k] = {"q", "r"}
        ticks["H.ready"] = 0
        deps["H.ready"] = set(phase)
        seed = staffing.dispatch(deps, ticks, 0, {k: i for i, k in enumerate(ticks)})
        self.assertEqual(staffing.verify(seed, deps, ticks), 8)
        self.assertEqual(seed["r"].start, 4)
        packed = staffing.pack_suffix(deps, ticks, 0, phase, seed, 6)
        self.assertIsNotNone(packed)
        self.assertEqual(staffing.verify(packed, deps, ticks), 6)
        self.assertEqual([packed[k].start for k in ("first", "second", "q", "r")], [0, 1, 2, 2])

    def test_gap_swap_preserves_the_earlier_receipt_when_finish_times_tie(self):
        # Advancing the two-tick S job into any opening slot saves one
        # tick. Moving the sole R job out of its slot delays that receipt.
        ticks = dict(a=1, b=1, c=1, d=1, e=1, long=2)
        deps = {k: set() for k in ticks}
        phase = dict.fromkeys(ticks, "S")
        phase["a"] = "R"
        seed = staffing.dispatch(deps, ticks, 5, {k: i for i, k in enumerate(ticks)})
        self.assertEqual(staffing.schedule_score(seed, phase), (8, (6, 8)))
        self.assertIsNone(staffing._close_gaps(deps, ticks, phase, seed, 5, 6))
        jobs = staffing._close_gaps(deps, ticks, phase, seed, 5, 7)
        self.assertEqual(staffing.verify(jobs, deps, ticks), 7)
        self.assertEqual(staffing.schedule_score(jobs, phase), (7, (6, 7)))

    def test_pricing_rejects_a_parent_with_no_residual(self):
        # Both L22 parts draw on the same package budget.
        packages = {**self.packages, "L22": dict(self.packages["L22"], baseline_days=1)}
        with self.assertRaisesRegex(ValueError, "L22 needs a positive residual"):
            staffing.price_interfaces(packages, self.joined)

    def test_split_prefix_charges_only_complete_families_in_full(self):
        # The early piece is serial and leaves four idle slots. While the
        # residual is outside the prefix it can absorb every spare tick.
        deps = {"x.early": set()}
        for early in (1, 6):
            ticks = {"x.early": early, "x.later": 1, "x": 7 - early}
            self.assertEqual(staffing.positive_split_bound(deps, ticks), 1)
            self.assertEqual(staffing.positive_split_bound(deps, ticks, following={"x.later"}), 2)
            self.assertEqual(staffing.positive_split_bound(deps, ticks, following={"x.later", "x"}), 3)


class LiveStaffingTests(CalendarChecks, unittest.TestCase):
    original = False
    owner_days = 3303.5

    def test_live_package_costs(self):
        self.assertEqual(len(self.packages), 411)
        for key, row in self.packages.items():
            self.assertEqual(row["baseline_days"],
                             row["original_days"] + row["build_days"] + row["verification_days"], key)
        self.assertEqual([sum(row[field] for row in self.packages.values())
                          for field in ("original_days", "build_days", "verification_days")],
                         [2007.5, 714.5, 581.5])
        self.assertEqual(self.priced_summary["interface_owner_days"], 38.5)
        self.assertEqual(self.priced_summary["owner_days"], self.owner_days)

    def test_live_paths_and_capacity_bound_every_split(self):
        # Three of A's chains run from D0 to the final I11. One has fixed duration. The second grows by
        # every tick that I20 moves into A, and the third by what R3 and I20 move. What Q7 moves lies beside them.
        fixed = ["D0", "I0", "D1", "D3", "D4", "I11"]
        capture = ["D0", "I0", "I1", "I4", "I5", "D5", "D6", "I20.capture", "I11"]
        mobile = ["D0", "I0", "I1", "I4", "I5", "D5", "R3.mobile", "I20.capture", "I11"]
        h = ["L32", "L33.stet_schema", "L34", "L35", "L36"]
        for path in (fixed, capture, mobile, h):
            for before, after in zip(path, path[1:]):
                self.assertIn(before, self.edges[after])
        # No effort can be deducted from these path packages. The three
        # interfaces charged in A are the only ones crossing a barrier.
        parents = {k.split(".")[0] for k in m7.PARTS}
        self.assertTrue(parents.isdisjoint(fixed + capture + h))
        self.assertEqual({k for k in m7.PARTS if self.phase[k] == "A"},
                         {"R3.mobile", "I20.capture", "Q7.first_pair"})
        self.assertEqual({k for k in m7.PARTS if self.phase[k] == "H"}, {"L33.stet_schema"})
        self.assertTrue(all((self.phase[k] == "H") == (self.phase[k.split(".")[0]] == "H")
                            for k in m7.PARTS))
        self.assertFalse(any(self.phase[k] == "A" for k in parents))
        a, beside, serial, tail = (sum(self.ticks[k] for k in path) for path in (fixed, capture, mobile, h))
        middle = sum(self.ticks[k] for k, p in self.phase.items() if p not in ("A", "H"))
        self.assertEqual((a, beside, serial, middle, tail), (82, 75, 71, 6285, 67))

        def foundation(r, i):
            return max(a, beside + i, serial + r + i)

        def prefix(r, i, q):
            return foundation(r, i) + (middle - r - i - q + 4) // 5

        # Keep a positive tick on each residual and each early piece.
        # The H schema independently needs at least one more tick.
        most = [self.ticks[k] for k in ("R3", "I20", "Q7")]
        self.assertEqual(most, [21, 19, 5])
        best = min(prefix(*moved) for moved in product(*(range(1, n) for n in most)))
        self.assertEqual(best, 1336)
        self.assertEqual(self.priced_summary["positive_split_prefix_lower_bound_days"], best / 2)
        self.assertEqual(self.priced_summary["positive_split_lower_bound_days"], (best + tail + 1) / 2)
        self.assertFalse(self.priced_summary["positive_split_optimum_proven"])
        # The two fixed alternatives move nothing, and 1 + 1 + 3.
        for moved, schema, total, summary in (((0, 0, 0), 0, 703, self.summary),
                                              ((1, 1, 3), 1, 703, self.priced_summary)):
            start = foundation(*moved[:2])
            floors = [summary["intervals"][p]["lower_bound_days"] for p in ("A", "B1-S", "H")]
            self.assertEqual(floors, [start / 2, (prefix(*moved) - start) / 2, (tail + schema) / 2])
            self.assertEqual(sum(floors), total)
            self.assertEqual(summary["lower_bound_days"], sum(floors))
        continuous = m7.five_owner_bounds(self.edges, self.phase, self.packages)
        # The middle doesn't divide by five, so whole half-days cost a little more.
        self.assertEqual(math.ceil(2 * continuous["zero_days"]) / 2, self.summary["lower_bound_days"])
        self.assertLessEqual(continuous["bound_days"], self.priced_summary["positive_split_lower_bound_days"])

    def test_live_elapsed_times_and_receipt_windows(self):
        for summary, jobs, fifo, days, a_end, h_ready, policy, above, earliest in (
                (self.summary, self.jobs, 723.5, 703.5, 82, 1340, ("opening", 23), 0.5, set()),
                (self.priced_summary, self.priced_jobs, 723, 703, 82, 1338, ("receipt", 28), 0, {"S"})):
            with self.subTest(fifo=fifo):
                self.assertEqual((jobs["A.receipt"].end, jobs["H.ready"].end), (a_end, h_ready))
                self.assertEqual(max(job.end for job in jobs.values()), 2 * days)
                self.assertEqual((summary["fifo_days"], summary["optimized_days"]), (fifo, days))
                self.assertEqual(summary["optimized_idle_owner_days"], 5 * days - self.owner_days)
                # With fixed prices the calendar ends on its bound, so it can't be shorter. With all effort on the
                # parents it ends half a day above it, and another calendar on it (test_m7_acceleration).
                self.assertEqual(summary["lower_bound_days"], days - above)
                self.assertEqual(summary["elapsed_optimum_proven"], not above)
                middle = summary["intervals"]["B1-S"]
                self.assertEqual((middle["policy"], middle["r_bonus_ticks"]), policy)
                self.assertEqual(summary["receipt_h_deadline_day"], h_ready / 2)
                self.assertEqual(summary["receipt_wait_days"], 0)
                floors = summary["receipt_lower_bound_days"]
                self.assertEqual(list(floors), m7.PHASES[1:-1])
                # With fixed prices S is as early as it can be.
                self.assertEqual({p for p in floors if summary["phase_receipts"][p]["receipt_ready_day"] == floors[p]},
                                 earliest)
                ready = work = 0
                for p in m7.PHASES:
                    row = summary["phase_receipts"][p]
                    current = [jobs[k] for k in self.phase if self.phase[k] == p and jobs[k].owner is not None]
                    end = max(job.end for job in current)
                    ready = max(ready, end)
                    self.assertEqual(row["integration_finish_day"], end / 2, p)
                    self.assertEqual(row["receipt_ready_day"], ready / 2, p)
                    if p not in ("A", "H"):
                        work += sum(job.end - job.start for job in current)
                        self.assertLessEqual(a_end + (work + 4) // 5, 2 * floors[p], p)
                        self.assertLessEqual(2 * floors[p], ready, p)

    def test_json_is_reproducible_across_hash_seeds(self):
        for flags, seeds, summary, jobs in (
                ([], ("1", "37"), self.summary, self.jobs),
                (["--price-interfaces"], ("3", "97"), self.priced_summary, self.priced_jobs)):
            with self.subTest(flags=flags):
                command = [sys.executable, "-B", staffing.__file__, *flags, "--json"]
                first, second = [subprocess.check_output(command, env=dict(os.environ, PYTHONHASHSEED=seed))
                                 for seed in seeds]
                self.assertEqual(first, second)
                result = json.loads(first)
                if flags:
                    self.assertIn("Sensitivity", result["model"]["prices"])
                self.assertEqual(result["summary"], summary)
                rows = {row["id"]: row for row in result["assignments"]}
                self.assertEqual(len(rows), len(result["assignments"]))
                self.assertEqual(rows.keys(), jobs.keys())
                for key, row in rows.items():
                    self.assertEqual(row["phase"], self.phase.get(key))
                    self.assertEqual(staffing.Assignment(row["start"], row["end"], row["owner"]), jobs[key])

    def test_readable_phase_calendar_matches_summary(self):
        output = subprocess.check_output([sys.executable, "-B", staffing.__file__], text=True)
        self.assertIn("zero extra wait", output)
        self.assertIn("passing evidence", output)
        self.assertEqual([line.split() for line in output.splitlines() if line.startswith("M7-")],
                         [[f"M7-{p}", str(row["integration_finish_day"]), str(row["receipt_ready_day"])]
                          + ([row["rehearsal"]] if row["rehearsal"] else [])
                          for p, row in self.summary["phase_receipts"].items()])


if __name__ == "__main__":
    unittest.main()
