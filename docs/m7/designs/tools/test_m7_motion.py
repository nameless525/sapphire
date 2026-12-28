"""Synthetic S117/S118 preflight tests. No engine results."""
from contextlib import redirect_stderr, redirect_stdout
from decimal import Decimal
from io import StringIO
import json
from pathlib import Path
import sys
import tempfile
import unittest

if __package__:
    from . import m7_motion as motion
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_motion as motion


class MotionTests(unittest.TestCase):
    def test_boundaries_and_historical_foot_exceptions(self):
        plan, rows = motion.example()
        self.assertFalse(motion.check(plan, rows)[1])
        for case, peak in motion.FEET.items():
            rows[case]["legacy_mm"][plan[case]["legacy_ids"][0]] = peak
        lines, failed = motion.check(plan, rows)
        self.assertTrue(failed)
        self.assertEqual([line.split()[0] for line in lines if "FAIL" in line],
                         ["30deg_3", "45deg_3", "side_0.5", "side_1"])

    def test_native_plant_cutoff_and_adjacent_float(self):
        plan, rows = motion.example()
        legacy = rows["forward_3"]["legacy_mm"]
        for value, expected in (
            (19.999997690320015, False),  # Previous f32 metre value, widened to mm.
            (19.999999552965164, True),
            (Decimal("19.9999995529651641845703125"), True),
            (20, True),
        ):
            legacy["L@0"] = value
            self.assertEqual(motion.check(plan, rows)[1], expected)

    def test_fixed_windows_and_minimum_plant_counts(self):
        plan, rows = motion.example()
        self.assertEqual(plan[motion.MANTLE]["legacy_ids"], [str(i) for i in range(811, 819)])
        corner = plan[motion.CORNER]["legacy_ids"]
        self.assertEqual(len(corner), 40)
        self.assertEqual((corner[0], corner[-1]), ("R@962", "L@998"))
        for tick in range(965, 972):
            self.assertIn(f"L@{tick}", corner)
        for case in motion.CASES:
            plan, rows = motion.example()
            ids, legacy = plan[case]["legacy_ids"], rows[case]["legacy_mm"]
            ids.append("L@extra")
            legacy["L@extra"] = 0
            if case in motion.FEET:
                self.assertFalse(motion.check(plan, rows)[1])
            else:
                with self.assertRaises(ValueError):
                    motion.check(plan, rows)
            del legacy[ids.pop()]
            del legacy[ids.pop()]
            with self.assertRaises(ValueError):
                motion.check(plan, rows)

    def test_per_foot_floors_count_only_complete_prefixed_ids(self):
        for case, minimum in (("forward_3", 3), ("30deg_3", 3), ("45deg_3", 3),
                              ("side_1", 3), ("side_0.5", 2), ("turn160_4", 1)):
            for replacement in ("L@extra-R@other", "other-R@plant", "R@", "R@  ", "R"):
                with self.subTest(case=case, replacement=replacement):
                    plan, rows = motion.example()
                    ids = plan[case]["legacy_ids"]
                    self.assertEqual(len(ids), 2 * minimum)
                    ids[ids.index("R@0")] = replacement
                    legacy = rows[case]["legacy_mm"]
                    legacy[replacement] = legacy.pop("R@0")
                    with self.assertRaises(ValueError):
                        motion.check(plan, rows)

    def test_equal_legacy_counts_still_require_unique_exact_ids(self):
        plan, rows = motion.example()
        ids = plan["forward_3"]["legacy_ids"]
        samples = rows["forward_3"]["legacy_mm"]
        original = samples.copy()
        ids[0] = "L@2"
        with self.assertRaisesRegex(ValueError, "duplicate legacy sample"):
            motion.check(plan, rows)
        ids[0] = "L@3"
        with self.assertRaisesRegex(ValueError, "missing 'L@3'"):
            motion.check(plan, rows)
        ids[0] = "L@0"
        self.assertFalse(motion.check(plan, rows)[1])
        self.assertEqual(samples, original)
        samples["L@2"] = samples.pop("L@2")
        self.assertFalse(motion.check(plan, rows)[1])
        ids[-1] = ids[-2]
        with self.assertRaisesRegex(ValueError, "duplicate legacy sample"):
            motion.check(plan, rows)

    def test_only_tick_811_can_use_the_first_frame_allowance(self):
        plan, rows = motion.example()
        legacy = rows[motion.MANTLE]["legacy_mm"]
        legacy["811"] = legacy.pop("811")
        self.assertFalse(motion.check(plan, rows)[1])
        legacy["811"], legacy["812"] = legacy["812"], legacy["811"]
        self.assertTrue(motion.check(plan, rows)[1])
        ids = plan[motion.MANTLE]["legacy_ids"]
        ids[0], ids[1] = ids[1], ids[0]
        with self.assertRaises(ValueError):
            motion.check(plan, rows)

    def test_fixed_hand_ids_cannot_be_substituted_or_reordered(self):
        for case, key, substitute in ((motion.MANTLE, "818", "819"),
                                      (motion.CORNER, "L@971", "R@971")):
            plan, rows = motion.example()
            ids = plan[case]["legacy_ids"]
            legacy = rows[case]["legacy_mm"]
            ids[ids.index(key)] = substitute
            legacy[substitute] = legacy.pop(key)
            with self.assertRaises(ValueError):
                motion.check(plan, rows)
        plan, rows = motion.example()
        ids = plan[motion.CORNER]["legacy_ids"]
        i = ids.index("L@965")
        ids[i:i+2] = ["R@965", "L@965"]
        with self.assertRaises(ValueError):
            motion.check(plan, rows)

    def test_each_pose_and_each_metric(self):
        for stage in motion.STAGES:
            for case, name, value in [
                ("side_1", "slide_mm", 5), ("turn160_4", "float_mm", 3.001),
                ("forward_3", "sink_mm", 2.001), (motion.MANTLE, "wrist_mm", 2.001),
                (motion.CORNER, "hand_mm", 2.001), (motion.CORNER, "support", "other#1")
            ]:
                with self.subTest(stage=stage, metric=name):
                    plan, rows = motion.example()
                    rows[case][stage]["L@1"][name] = value
                    self.assertTrue(motion.check(plan, rows)[1])

    def test_legacy_windows_and_faults(self):
        for case, sample, value in [("forward_3", "R@0", 20.001), (motion.CORNER, "L@998", 30.001),
                                    (motion.MANTLE, "811", 124.101), (motion.MANTLE, "818", 116.901)]:
            plan, rows = motion.example()
            rows[case]["legacy_mm"][sample] = value
            self.assertTrue(motion.check(plan, rows)[1])
        for field in motion.FAULTS:
            plan, rows = motion.example()
            rows[motion.CORNER][field] = 1
            self.assertTrue(motion.check(plan, rows)[1])

    def test_a_clean_later_sample_cannot_mask_a_bad_first_hold(self):
        plan, rows = motion.example()
        samples = rows[motion.MANTLE]["final"]
        plan[motion.MANTLE]["final"]["L@2"] = "surface#1"
        samples["L@2"] = dict(samples["L@1"])
        samples["L@1"]["wrist_mm"] = 3
        lines, failed = motion.check(plan, rows)
        self.assertTrue(failed)
        self.assertIn("final L@1 wrist_mm=3", "\n".join(lines))

    def test_independent_views_and_support_generation(self):
        plan, rows = motion.example()
        case = motion.CORNER
        targets, samples = plan[case]["final"], rows[case]["final"]
        key = "R@990/指/view-2/tap-3"
        targets[key] = "carrier/face#98"
        samples[key] = dict(samples["L@1"], support=targets[key])
        lines, failed = motion.check(plan, rows)
        self.assertFalse(failed)
        self.assertIn("final 2/2 wrist_mm=2 hand_mm=2", lines[-1])
        samples[key]["support"] = "carrier/face#97"
        lines, failed = motion.check(plan, rows)
        self.assertTrue(failed)
        self.assertIn("final wrong support on 1 samples", lines[-1])

    def test_peak_ties_and_invalid_fields_keep_escaped_sample_id(self):
        plan, rows = motion.example()
        targets, samples = plan["side_1"]["final"], rows["side_1"]["final"]
        key = "R@2\ntap"
        targets[key] = targets["L@1"]
        samples["L@1"]["slide_mm"] = 5
        samples[key] = dict(samples["L@1"], slide_mm=Decimal("5.00"))
        for reverse in (False, True):
            plan["side_1"]["final"] = dict(sorted(targets.items(), reverse=reverse))
            lines, failed = motion.check(plan, rows)
            self.assertTrue(failed)
            self.assertIn(f"final {ascii(key)} slide_mm=5.00", "\n".join(lines))
        samples[key]["slide_mm"] = Decimal("-1e-1000")
        with self.assertRaises(ValueError) as error:
            motion.check(plan, rows)
        self.assertIn(f"side_1 final {ascii(key)} slide_mm", str(error.exception))

    def test_invalid_measured_support_cannot_count_as_a_mismatch(self):
        class Support(str):
            pass

        plan, rows = motion.example()
        for value in ("\ud800", " \t", None, Support("surface#1")):
            rows["side_1"]["final"]["L@1"]["support"] = value
            with self.assertRaises(ValueError):
                motion.check(plan, rows)

    def test_invalid_identities_even_when_both_files_agree(self):
        for value in ("", " \t", 1, None, "\ud800"):
            for field in ("legacy", "key", "support"):
                with self.subTest(value=value, field=field):
                    plan, rows = motion.example()
                    p, r = plan["side_1"], rows["side_1"]
                    if field == "legacy":
                        p["legacy_ids"][0] = value
                        r["legacy_mm"][value] = r["legacy_mm"].pop("L@0")
                    elif field == "key":
                        p["final"][value] = p["final"].pop("L@1")
                        r["final"][value] = r["final"].pop("L@1")
                    else:
                        p["final"]["L@1"] = value
                        r["final"]["L@1"]["support"] = value
                    with self.assertRaises(ValueError):
                        motion.check(plan, rows)

    def test_invalid_measurements_override_breached_limits(self):
        for value in (True, -1, float("nan"), float("inf"), Decimal("-Infinity"),
                      Decimal("sNaN"), Decimal("-1e-1000"), "2", None):
            for field in ("legacy", "pose"):
                with self.subTest(value=value, field=field):
                    plan, rows = motion.example()
                    rows["forward_3"]["lost_holds"] = 1
                    row = rows[motion.CORNER]
                    if field == "legacy":
                        row["legacy_mm"]["L@998"] = value
                    else:
                        row["final"]["L@1"]["hand_mm"] = value
                    with self.assertRaises(ValueError):
                        motion.check(plan, rows)

    def test_exact_coverage(self):
        for change in (
            lambda p, r: r.pop("side_1"),
            lambda p, r: p.pop(motion.CORNER),
            lambda p, r: r.update(extra={}),
            lambda p, r: p[motion.MANTLE].update(legacy_ids=["a"] * 8),
            lambda p, r: r[motion.MANTLE]["legacy_mm"].pop("811"),
            lambda p, r: r[motion.CORNER]["step8"].clear(),
            lambda p, r: p["side_1"]["final"].update({"R@1": "surface#1"}),
            lambda p, r: p["side_1"].update(final={"L@2": "surface#1"}),
            lambda p, r: r["side_1"]["final"]["L@1"].pop("slide_mm"),
            lambda p, r: r["side_1"]["final"]["L@1"].update(hand_mm=1),
            lambda p, r: r[motion.CORNER]["step8"].update(other={}),
            lambda p, r: r[motion.CORNER].update(early_releases=0.0),
            lambda p, r: r[motion.CORNER].update(early_releases=-1),
            lambda p, r: r[motion.CORNER].update(missed_probes=False),
        ):
            plan, rows = motion.example()
            change(plan, rows)
            with self.assertRaises(ValueError):
                motion.check(plan, rows)

    def test_case_pairing_and_late_corruption(self):
        plan, rows = motion.example()
        key = 'escaped },"{\\\n指'
        plan["forward_3"]["final"][key] = "support"
        rows["forward_3"]["final"][key] = dict(motion.FOOT, support="support")
        rows[motion.CORNER]["lost_holds"] = 1
        with tempfile.TemporaryDirectory() as directory:
            files = [Path(directory) / name for name in ("expected", "measured")]
            for reverse in (False, True):
                source = [json.dumps(plan, ensure_ascii=False),
                          json.dumps(dict(reversed(list(rows.items()))) if reverse else rows,
                                     indent=2)]
                for path, text in zip(files, source):
                    path.write_text(" \r\n" + text + "\t ")
                self.assertEqual(motion.check_cases(motion.paired_cases(*files)),
                                 motion.check(plan, rows))
            for path, text in zip(files, source):
                for bad in (text[:-1], text[:-1] + ",}", text + "{}", text + "\u00a0",
                            text.replace(":", "", 1), text.replace(",", "", 1),
                            '{"forward_3": {},' + text[1:], text[:-1] + ', "extra": {}}',
                            text.replace('"forward_3"', '"outside_corner"', 1)):
                    path.write_text(bad)
                    with redirect_stderr(StringIO()), redirect_stdout(StringIO()) as out:
                        with self.assertRaises(SystemExit) as raised:
                            motion.main(list(map(str, files)))
                        self.assertEqual(raised.exception.code, 2)
                        self.assertEqual(out.getvalue(), "")
                path.write_text(text)

    def test_decoded_stream_cannot_overwrite_a_failed_row(self):
        plan, rows = motion.example()
        pairs = [(case, plan[case], rows[case]) for case in motion.CASES]
        case, p, r = pairs[-1]
        self.assertEqual(motion.check_cases(reversed(pairs)), motion.check(plan, rows))
        for invalid in (pairs[:-1], [(case, p, dict(r, missed_probes=1)), *pairs],
                        [*pairs, ("unknown", p, r)]):
            with self.assertRaises(ValueError):
                motion.check_cases(iter(invalid))

    def test_cli_examples_and_invalid_input(self):
        with tempfile.TemporaryDirectory() as directory:
            files = [str(Path(directory) / name) for name in ("expected", "measured")]
            for path in files:
                with open(path, "w") as stream, redirect_stdout(stream):
                    self.assertEqual(motion.main(["--example", Path(path).name]), 0)
            report = Path(files[1])
            source = report.read_text()
            with redirect_stdout(StringIO()):
                self.assertEqual(motion.main(files), 0)
                for before, after, status in [
                    ("4.999", "4.999999999999999999999999999", 0),
                    ("4.999", "5", 1),
                    ("116.9", "116.900000000000000000000001", 1),
                    ("19.999", "19.999999552965164", 1),
                ]:
                    report.write_text(source.replace(before, after, 1))
                    self.assertEqual(motion.main(files), status)
            for invalid in ("-1", "-1e-1000", "NaN", "Infinity", "true", "null", '"4"',
                            '1, "slide_mm": 1', "1e999999999999999999999999999999"):
                report.write_text(source.replace("4.999", invalid, 1))
                with redirect_stderr(StringIO()), self.assertRaises(SystemExit) as raised:
                    motion.main(files)
                self.assertEqual(raised.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
