"""Synthetic I20 arithmetic and resampling checks. No engine measurements."""
from contextlib import redirect_stderr, redirect_stdout
from copy import deepcopy
from fractions import Fraction
from io import StringIO
import json
from math import ceil
import os
from pathlib import Path
from random import Random
import signal
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_i20 as i20
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_i20 as i20


BASE = (800_000, 520_000)
MANDATORY = ("full-pin", "drift", "voice-contention", "transition")


def capture(*groups, **options):
    data = dict(build_id="fixture", tier="DH", stratum="full-pin", round=1,
                seed=17, resamples=200, unit="session", units=[])
    for i, group in enumerate(groups):
        pairs = [dict(id=f"{i}/{j}", uniform_ns=u, focal_ns=f)
                 for j, (u, f) in enumerate(group)]
        data["units"].append(dict(id=f"s{i}", pairs=pairs))
    return {**data, **options}


class PointTests(unittest.TestCase):
    def test_exact_limits_around_both_hinges(self):
        for tier, u, f, margin in (
            ("DH", 0, 0, 0), ("DH", 800_003, 520_002, -1),
            ("DH", 857_139, 557_141, -13), ("DH", 857_140, 557_141, 0),
            ("DH", 857_142, 557_142, 6), ("DH", 857_143, 557_143, 0),
            ("DH", 857_143, 557_144, -20), ("DH", 880_000, 580_000, 0),
            ("DL", 676_921, 440_000, -27), ("DL", 676_922, 440_000, -14),
            ("DL", 676_923, 439_999, 19), ("DL", 676_923, 440_000, -1),
            ("DL", 676_924, 440_000, 0), ("DL", 700_000, 440_000, 0),
        ):
            with self.subTest(tier=tier, u=u):
                pair = (u, f)
                point = i20.analyze(capture([pair], [pair], tier=tier))["point"]
                self.assertEqual(point["margin_ns_x20"], margin)
                self.assertEqual(point["focal_limit_ns_x20"], 20 * f + margin)
                self.assertEqual(point["within_gate"], margin >= 0)

    def test_each_cap_is_inclusive_and_independent(self):
        for tier, u, f in (("DH", 900_000, 600_000), ("DL", 740_000, 440_000)):
            for du, df in ((0, 0), (1, 0), (0, 1), (1, 1)):
                pair = u + du, f + df
                report = i20.analyze(capture([pair], [pair], tier=tier))
                self.assertEqual(report["point"]["within_gate"], du == df == 0)
                self.assertEqual(report["bootstrap"]["uniform_upper_within_cap"], du == 0)
                self.assertEqual(report["bootstrap"]["margin_lower_nonnegative"], df == 0)

    def test_nearest_rank_tail_and_worst_pair_retention(self):
        for n, outliers, inside in ((19, 1, False), (20, 1, True), (21, 1, True),
                                    (21, 2, False), (100, 5, True), (100, 6, False)):
            spike = (800_000, 2**60 + 1)
            report = i20.analyze(capture([BASE] * (n - outliers), [spike] * outliers))
            self.assertEqual(report["pair_count"], n)
            self.assertEqual(report["point"]["within_gate"], inside)
            self.assertEqual(report["focal_ns"]["p99"], spike[1])
            self.assertEqual(report["focal_ns"]["worst_pair_id"], "1/0")

    def test_difference_of_percentiles_is_not_percentile_of_differences(self):
        rows = [BASE] * 18 + [(100_000, 520_000), (800_000, 590_000)]
        report = i20.analyze(capture(rows[:10], rows[10:]))
        self.assertEqual(sorted(f - u for u, f in rows)[18], -210_000)
        self.assertEqual(report["point"]["delta_f_minus_u_ns"], -280_000)
        self.assertTrue(report["point"]["within_gate"])


class BootstrapTests(unittest.TestCase):
    def test_arms_stay_paired_across_hinge(self):
        data = capture([(700_000, 455_000)], [(880_000, 580_000)])
        intervals = i20.analyze(data)["bootstrap"]["intervals_95"]
        self.assertEqual(intervals["margin_ns_x20"], [0, 0])
        self.assertEqual(intervals["delta_f_minus_u_ns"], [-300_000, -245_000])

    def test_point_inside_but_each_bound_can_cross_independently(self):
        # The one-frame unit is rare by frame count, common by session count.
        for spike, uniform_ok in (((900_001, 520_000), False), ((800_000, 520_001), True)):
            report = i20.analyze(capture([BASE] * 100, [spike]))
            self.assertTrue(report["point"]["within_gate"])
            self.assertEqual(report["bootstrap"]["uniform_upper_within_cap"], uniform_ok)
            self.assertEqual(report["bootstrap"]["margin_lower_nonnegative"], not uniform_ok)
            self.assertEqual(report["qualification"], "unverified")

    def test_unequal_blocks_match_literal_resampling(self):
        groups = [[(700_000 + i * 23_999 + j, 525_000 - i * 1021 + j * 301)
                   for j in range(size)] for i, size in enumerate([1, 3, 9, 20, 43, 12, 7, 4])]
        for seed, count in ((0, 80), (21, 237)):
            data = capture(*groups, unit="block", round=2, seed=seed, resamples=count)
            report = i20.analyze(data)
            data["units"].reverse()
            self.assertEqual(i20.analyze(data), report)
            rng = Random(seed)
            draws = []
            for _ in range(count):
                rows = [row for _ in groups for row in rng.choice(groups)]
                index = ceil(Fraction(19 * len(rows), 20)) - 1
                u, f = [sorted(values)[index] for values in zip(*rows)]
                limit = min(600_000, max(u - 300_000, Fraction(13, 20) * u))
                draws.append((u, f, f - u, 20 * (limit - f)))
            keys = ("uniform_p95_ns", "focal_p95_ns", "delta_f_minus_u_ns", "margin_ns_x20")
            for key, values in zip(keys, zip(*draws)):
                expected = [sorted(values)[ceil(q * count / 40) - 1] for q in (1, 39)]
                self.assertEqual(report["bootstrap"]["intervals_95"][key], expected)


def complete(*groups, required=MANDATORY):
    """Each row is (Uniform, Focal, list of predeclared labels)."""
    data = capture(*[[(u, f) for u, f, _ in group] for group in groups])
    del data["stratum"]
    data["required_strata"] = list(required)
    for unit, group in zip(data["units"], groups):
        for pair, (_, _, labels) in zip(unit["pairs"], group):
            pair["strata"] = labels
    return data


class StrataTests(unittest.TestCase):
    def test_single_stratum_has_no_combined_result(self):
        report = i20.analyze(capture([BASE], [BASE], stratum="burst"))
        self.assertTrue(report["point"]["within_gate"])
        self.assertNotIn("combined", report)

    def test_missing_or_misspelled_stratum_even_when_all_tags_match(self):
        for missing in MANDATORY:
            for replacement in ([], [missing + "s"]):
                labels = [name for name in MANDATORY if name != missing] + replacement
                rows = [(*BASE, labels)]
                with self.subTest(labels=labels), self.assertRaisesRegex(ValueError, missing):
                    i20.analyze(complete(rows, rows, required=labels))

    def test_preregistered_extra_stratum_can_fail_combined_gate(self):
        rows = [(*BASE, list(MANDATORY))] * 20 + [(800_000, 520_001, ["burst"])]
        report = i20.analyze(complete(rows, rows, required=(*MANDATORY, "burst")))
        self.assertTrue(report["point"]["within_gate"])
        for name in MANDATORY:
            self.assertTrue(report["strata"][name]["point"]["within_gate"])
        self.assertFalse(report["strata"]["burst"]["point"]["within_gate"])
        self.assertFalse(report["combined"]["within_gate"])

    def test_passing_subsets_can_fail_together_and_vice_versa(self):
        fast, slow = (600_000, 390_000), (900_000, 600_000)
        for left, right, full_ok in (
            ([fast] * 95 + [(600_000, 600_000)] * 5, [slow] * 4, False),
            ([(900_000, 200_000)] * 100, [(900_000, 650_000)] * 4, True),
        ):
            rows = [(*pair, ["drift", "voice-contention", "transition"]) for pair in left]
            rows += [(*pair, ["full-pin"]) for pair in right]
            report = i20.analyze(complete(rows, rows))
            self.assertEqual(report["point"]["within_gate"], full_ok)
            self.assertTrue(report["strata"]["drift"]["point"]["within_gate"])
            self.assertEqual(report["strata"]["full-pin"]["point"]["within_gate"], not full_ok)
            self.assertFalse(report["combined"]["point_within_gate"])
            self.assertFalse(report["combined"]["within_gate"])

    def test_overlap_and_complete_only_frames_count_once(self):
        rows = [(*BASE, list(MANDATORY)), (*BASE, ["drift"]), (900_000, 600_000, [])]
        report = i20.analyze(complete(rows, rows))
        self.assertEqual(report["pair_count"], 6)
        self.assertEqual(report["uniform_ns"]["p95"], 900_000)
        for name, count in (("drift", 4), ("full-pin", 2)):
            subset = report["strata"][name]
            self.assertEqual(subset["pair_count"], count)
            self.assertEqual(subset["uniform_ns"]["p95"], BASE[0])
        self.assertTrue(report["combined"]["within_gate"])
        self.assertEqual(report["qualification"], "unverified")

    def test_subset_bound_alone_blocks_combined_diagnostic(self):
        for spike in ((900_001, 520_000), (800_000, 520_001)):
            other = (*BASE, ["drift", "voice-contention", "transition"])
            left = [(*BASE, ["full-pin"])] * 100 + [other]
            right = [(*spike, ["full-pin"])] + [other] * 100
            data = complete(left, right)
            report = i20.analyze(data)
            self.assertTrue(report["bootstrap"]["uniform_upper_within_cap"])
            self.assertTrue(report["bootstrap"]["margin_lower_nonnegative"])
            expected = i20.analyze(capture([BASE] * 100, [spike]))
            self.assertEqual(report["strata"]["full-pin"]["bootstrap"], expected["bootstrap"])
            self.assertEqual(report["combined"], dict(point_within_gate=True,
                                                       bounds_within_gate=False, within_gate=False))
            data["units"].reverse()
            self.assertEqual(report, i20.analyze(data))

    def test_incomplete_or_ambiguous_coverage_is_rejected(self):
        rows = [(*BASE, list(MANDATORY))]
        for labels in ([], ["full-pin"], [*MANDATORY, "unknown"],
                       [*MANDATORY, "full-pin"], "full-pin", [None], [" "]):
            with self.subTest(labels=labels), self.assertRaises(ValueError):
                i20.analyze(complete(rows, [(*BASE, labels)]))
        data = complete(rows, rows)
        for names in ([], [*MANDATORY, "drift"], None, [*MANDATORY, " "]):
            with self.assertRaises(ValueError):
                i20.analyze(dict(data, required_strata=names))
        with self.assertRaises(ValueError):
            i20.analyze(dict(data, stratum="single"))
        del data["units"][1]["pairs"][0]["strata"]
        with self.assertRaises(ValueError):
            i20.analyze(data)


def registered(units=3, pairs=2):
    """Fixed workload independent of the observed rows. Only the first pair is tagged."""
    return dict(build_id="fixture", tier="DH", round=1, unit="session", seed=17, resamples=200,
                required_strata=list(MANDATORY), units=[
                    dict(id=f"s{i}", pairs=[dict(id=f"{i}/{j}", strata=[] if j else list(MANDATORY))
                                            for j in range(pairs)]) for i in range(units)])


class WorkerTests(unittest.TestCase):
    @unittest.skipUnless(hasattr(os, "fork") and (os.cpu_count() or 1) > 1, "needs fork and two cores")
    def test_killed_or_silent_worker_is_a_refusal(self):
        rows, fork = [(*BASE, list(MANDATORY))], os.fork
        data = dict(complete(*[rows] * 12), resamples=3000)
        for end in (lambda: os._exit(0), lambda: os.kill(os.getpid(), signal.SIGKILL)):
            with patch.object(i20.os, "fork", lambda: fork() or end()), \
                    self.assertRaisesRegex(OSError, "population worker for .* exited without a result"):
                i20.analyze(data)
        self.assertTrue(i20.analyze(data)["combined"]["within_gate"])


class ScheduleTests(unittest.TestCase):
    def setUp(self):
        self.scope = registered()
        self.data = complete(*[[(*BASE, list(MANDATORY)), (*BASE, [])] for _ in range(3)])

    def test_dropping_two_slow_untagged_pairs_in_both_arms_flips_the_result(self):
        schedule = [registered(2, 10)]
        rows = [(800_000, 500_000, list(MANDATORY))]
        rows += [(800_000, 500_000, [])] * 8 + [(800_000, 620_000, [])]
        data = complete(rows, rows)
        full = i20.analyze_scheduled([data], schedule)["reports"][0]
        self.assertEqual((full["pair_count"], full["focal_ns"]["p95"]), (20, 620_000))
        self.assertFalse(full["combined"]["within_gate"])
        for unit in data["units"]:
            unit["pairs"].pop()
        filtered = i20.analyze(data)
        self.assertEqual((filtered["pair_count"], filtered["focal_ns"]["p95"]), (18, 500_000))
        self.assertTrue(filtered["combined"]["within_gate"])
        with self.assertRaisesRegex(ValueError, "schedule mismatch"):
            i20.analyze_scheduled([data], schedule)

    def test_all_scopes_must_match_before_first_quantile(self):
        captures = [self.data, dict(self.data, round=2), dict(self.data, build_id="other")]
        schedule = [self.scope, dict(self.scope, round=2), dict(self.scope, build_id="other")]
        output = i20.analyze_scheduled(captures, schedule)
        self.assertEqual(output, dict(schedule_match=True, qualification="unverified",
                                      reports=[i20.analyze(c) for c in captures]))
        with patch.object(i20, "_population", side_effect=AssertionError("premature quantile")):
            for bad in (captures[:2], captures[::2], captures[::-1], captures + [self.data],
                        [*captures[:2], self.data]):
                with self.assertRaises(ValueError):
                    i20.analyze_scheduled(bad, schedule)
            with self.assertRaisesRegex(ValueError, "duplicate schedule scope"):
                i20.analyze_scheduled([self.data] * 2, [self.scope] * 2)

    def test_frozen_scope_and_strict_schedule_types(self):
        for key, value in (("seed", 18), ("resamples", 201), ("unit", "block"), ("tier", "DL"),
                           ("round", 2), ("build_id", "other"), ("required_strata", list(MANDATORY[::-1]))):
            with self.subTest(key=key), self.assertRaises(ValueError):
                i20.analyze_scheduled([dict(self.data, **{key: value})], [self.scope])
        for invalid in (None, [], self.scope, [self.data], [capture([BASE], [BASE])],
                        [dict(self.scope, round=True)], [dict(self.scope, seed=17.0)]):
            with self.assertRaises(ValueError):
                i20.analyze_scheduled([self.data], invalid)
        for bad_id in ("s 0", "s\x00", "s\u200b", "s\ud800"):
            with self.assertRaises(ValueError):
                i20.analyze_scheduled([dict(self.data, build_id=bad_id)], [dict(self.scope, build_id=bad_id)])

    def test_zero_elapsed_accepted_only_for_standalone_arithmetic(self):
        for key in ("uniform_ns", "focal_ns"):
            data = deepcopy(self.data)
            data["units"][0]["pairs"][1][key] = 0
            self.assertEqual(i20.analyze(data)["pair_count"], 6)
            with self.assertRaisesRegex(ValueError, "positive arm totals"):
                i20.analyze_scheduled([data], [self.scope])

    def test_order_multiplicity_activation_and_tags_even_with_full_coverage(self):
        first, second, third = self.data["units"]
        a, b = first["pairs"]
        for units in ([second, first, third], [first, second], [dict(first, id="s9"), second, third]):
            with self.assertRaises(ValueError):
                i20.analyze_scheduled([dict(self.data, units=units)], [self.scope])
        for pairs in ([b, a], [a, b, dict(b, id="extra")], [a, dict(b, id="substitute")],
                      [a, dict(b, strata=["drift"])], [dict(a, strata=list(MANDATORY[::-1])), b],
                      [a, a]):
            units = [dict(first, pairs=pairs), second, third]
            with self.assertRaises(ValueError):
                i20.analyze_scheduled([dict(self.data, units=units)], [self.scope])

    def test_read_only_cli_and_no_partial_output(self):
        with TemporaryDirectory() as tmp:
            plan, first, second = (Path(tmp) / name for name in ("plan", "first", "second"))
            source = json.dumps([self.scope, dict(self.scope, round=2)])
            plan.write_text(source, encoding="utf-8")
            first.write_text(json.dumps(self.data), encoding="utf-8")
            second.write_text(json.dumps(dict(self.data, round=2)), encoding="utf-8")
            args = ["--schedule", str(plan), str(first), str(second)]
            with redirect_stdout(StringIO()) as out:
                i20.main(args)
            self.assertEqual(len(json.loads(out.getvalue())["reports"]), 2)
            self.assertEqual(plan.read_text(encoding="utf-8"), source)
            def rejected(invalid):
                with redirect_stdout(StringIO()) as out, redirect_stderr(StringIO()), \
                        self.assertRaises(SystemExit) as raised:
                    i20.main(invalid)
                self.assertEqual(raised.exception.code, 2)
                self.assertEqual(out.getvalue(), "")

            for invalid in (args[:-1], args[2:], args[:2] + args, args[:3] + [str(first)]):
                rejected(invalid)
            plan.write_text('[{"tier":"DH",' + source[2:], encoding="utf-8")
            rejected(args)


class InputTests(unittest.TestCase):
    def test_bad_scope_or_empty_stratum(self):
        for key, value in (("tier", "ML"), ("build_id", ""), ("stratum", ["a", "b"]),
                           ("round", True), ("round", 3), ("seed", -1), ("seed", 0.1),
                           ("resamples", 39), ("resamples", True), ("unit", "frame"),
                           ("unknown", 0), ("units", []), ("units", None)):
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                i20.analyze(capture([BASE], [BASE], **{key: value}))
        for data in (capture([BASE]), capture([BASE], [])):
            with self.assertRaises(ValueError):
                i20.analyze(data)

    def test_duplicate_or_incomplete_units_and_mixed_scopes(self):
        for at_pair, changes in ((False, {"id": "s0"}), (False, {"round": 2}),
                                 (False, {"tier": "DL"}), (True, {"id": "0/0"}),
                                 (True, {"build_id": "other"}), (True, {"stratum": "drift"}),
                                 (True, {"id": " "}), (True, {"activated": False})):
            data = capture([BASE], [BASE])
            unit = data["units"][1]
            (unit["pairs"][0] if at_pair else unit).update(changes)
            with self.assertRaises(ValueError):
                i20.analyze(data)
        data = capture([BASE], [BASE])
        del data["units"][1]["pairs"][0]["uniform_ns"]
        with self.assertRaises(ValueError):
            i20.analyze(data)

    def test_invalid_timings_on_either_arm(self):
        for invalid in (True, False, "1", -1, 0.0, None, float("nan"), float("inf")):
            for pair in ((invalid, 0), (0, invalid)):
                with self.assertRaises(ValueError):
                    i20.analyze(capture([BASE], [pair]))

    def test_read_only_cli_and_duplicate_field(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "capture.json"
            data = capture([BASE], [BASE])
            source = json.dumps(data)
            path.write_text(source, encoding="utf-8")
            with redirect_stdout(StringIO()) as out:
                i20.main([str(path)])
            self.assertEqual(json.loads(out.getvalue()), i20.analyze(data))
            self.assertEqual(path.read_text(encoding="utf-8"), source)
            path.write_text('{"tier":"DL",' + source[1:], encoding="utf-8")
            with redirect_stderr(StringIO()) as err, self.assertRaises(SystemExit) as raised:
                i20.main([str(path)])
            self.assertEqual(raised.exception.code, 2)
            self.assertIn("duplicate JSON field", err.getvalue())


if __name__ == "__main__":
    unittest.main()
