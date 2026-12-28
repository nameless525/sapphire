"""Synthetic blind-panel controls for S120. No production ratings."""
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from . import m7_acting as acting
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_acting as acting


AUDIBLE = "original/p1/lang1/full52/audible"
MUTED = "revised/p2/lang2/vrm5/muted"


class ActingTests(unittest.TestCase):
    def setUp(self):
        self.setup, self.marks = acting.example()
        self.rows = self.marks["Q"]["cells"][AUDIBLE]

    def check(self):
        return acting.check(self.setup, self.marks)

    def test_matrix_and_first_views(self):
        lines, failed = self.check()
        self.assertFalse(failed)
        self.assertEqual(len(lines), 96)
        self.assertTrue(all("joint=4/5" in line for line in lines))
        self.assertNotIn(self.rows[0]["viewer"], "\n".join(lines))
        for stage, cell in (("Q", AUDIBLE), ("Q", MUTED), ("S", AUDIBLE), ("H", MUTED)):
            with self.subTest(stage=stage, cell=cell):
                row = self.marks[stage]["cells"][cell][-1]
                original = row["viewer"]
                row["viewer"] = self.rows[0]["viewer"]
                with self.assertRaisesRegex(ValueError, "repeated viewer"):
                    self.check()
                row["viewer"] = original

    def test_registry_exclusions_carry_forward(self):
        self.setup["Q"]["prior_viewers"].append(self.marks["H"]["cells"][MUTED][0]["viewer"])
        self.marks["Q"]["setup_sha256"] = acting.seal(self.setup)["Q"]
        with self.assertRaisesRegex(ValueError, "repeated viewer"):
            self.check()
        self.setup["Q"]["prior_viewers"].append(self.setup["Q"]["prior_viewers"][0])
        with self.assertRaisesRegex(ValueError, "repeated viewer"):
            acting.seal(self.setup)

    def test_viewer_and_exclusion_ids_use_the_same_registry_as_s125(self):
        for viewer in ("1", "previous", "0" * 16, "A" * 16, "g" * 16, "1" * 17, "1" * 16 + "\n", 1):
            with self.subTest(viewer=viewer):
                self.rows[0]["viewer"] = viewer
                with self.assertRaisesRegex(ValueError, "invalid viewer ID"):
                    self.check()
                self.setup["Q"]["prior_viewers"].append(viewer)
                with self.assertRaisesRegex(ValueError, "invalid viewer ID"):
                    acting.seal(self.setup)
                self.setup["Q"]["prior_viewers"].pop()
        self.rows[0]["viewer"] = "0000000000000001"
        self.assertFalse(self.check()[1])

    def test_same_four_must_pass_both_inclusive_bounds(self):
        self.rows[1]["sample"] = 54000
        self.assertFalse(self.check()[1])
        for sample in (47999, 54001):
            self.rows[1]["sample"] = sample
            lines, failed = self.check()
            self.assertTrue(failed)
            self.assertIn("joint=3/5", lines[0])
            self.assertEqual(sum("FAIL" in line for line in lines), 1)

    def test_paired_picture_timing(self):
        for stage, cell in (("Q", AUDIBLE), ("S", MUTED), ("H", MUTED)):
            cut = self.setup[stage]["cells"][cell]
            for key, changed in (("window", [47999, 54000]), ("window", [48000, 54001]),
                                 ("duration_samples", 96001)):
                with self.subTest(stage=stage, key=key):
                    original = cut[key]
                    cut[key] = changed
                    with self.assertRaisesRegex(ValueError, "timing differs"):
                        acting.seal(self.setup)
                    with self.assertRaisesRegex(ValueError, "timing differs"):
                        self.check()
                    cut[key] = original

    def test_cut_extent_and_independent_rubrics(self):
        cells = self.setup["Q"]["cells"]
        cut = cells[AUDIBLE]
        for duration in (0, -1, True, 96000.0, 2**64):
            cut["duration_samples"] = duration
            with self.assertRaisesRegex(ValueError, "invalid duration"):
                acting.seal(self.setup)
        cut["duration_samples"] = 96000
        for window in ([-1, 1], [0, 96000], [96000, 96001]):
            cut["window"] = window
            with self.assertRaisesRegex(ValueError, "invalid window"):
                acting.seal(self.setup)
        paired = cells[AUDIBLE.replace("audible", "muted")]
        paired["rubric"] = "synthetic-visible-decision"
        for version in (cut, paired):
            version.update(duration_samples=48001, window=[0, 48000])
        self.marks["Q"]["setup_sha256"] = acting.seal(self.setup)["Q"]
        self.rows[1]["sample"] = 0
        self.assertFalse(self.check()[1])
        self.rows[0]["sample"] = 48001
        with self.assertRaisesRegex(ValueError, "invalid sample"):
            self.check()

    def test_independent_post_ballot_thresholds(self):
        rows = self.marks["H"]["cells"][MUTED]
        for index, role in enumerate(acting.ROLES):
            rows[index + 1]["post_ballot"][role] = False
        self.assertFalse(self.check()[1])
        for role in acting.ROLES:
            rows[0]["post_ballot"][role] = False
            lines, failed = self.check()
            self.assertTrue(failed)
            self.assertIn(f"{role}=3/5", lines[-1])
            rows[0]["post_ballot"][role] = True

    def test_exact_schema_and_fluency(self):
        cut = self.setup["Q"]["cells"][AUDIBLE]
        cases = [
            (cut, "window", [2, 1]), (cut, "window", [False, 1]), (cut, "rubric", " "),
            (self.setup["Q"], "prior_viewers", None), (self.setup["Q"], "build", 3),
            (self.rows[0], "viewer", []), (self.rows[0], "viewer", " "),
            (self.rows[0], "fluent", False), (self.rows[0], "fluent", 1),
            (self.rows[0], "sample", True), (self.rows[0], "sample", -1),
            (self.rows[0], "sample", 48000.0), (self.rows[0], "reaction", 0),
            (self.rows[0]["post_ballot"], "speaker2", None),
            (self.marks["Q"]["cells"], AUDIBLE, self.rows[:-1]),
            (self.marks["Q"]["cells"], AUDIBLE, self.rows + [self.rows[0]]),
        ]
        for obj, key, bad in cases:
            with self.subTest(key=key):
                good = obj[key]
                obj[key] = bad
                with self.assertRaises(ValueError):
                    self.check()
                obj[key] = good
        for obj, key in ((self.setup, "S"), (self.marks, "H"), (self.marks["S"]["cells"], MUTED),
                         (self.rows[0], "reaction"), (self.rows[0]["post_ballot"], "listener")):
            good = obj.pop(key)
            with self.assertRaises(ValueError):
                self.check()
            obj[key] = good
        self.rows[0]["answer"] = "private"
        with self.assertRaises(ValueError):
            self.check()

    def test_build_and_stage_seal(self):
        self.marks["H"]["build"] = "other"
        with self.assertRaisesRegex(ValueError, "mismatched"):
            self.check()
        self.marks["H"]["build"] = self.setup["H"]["build"]
        for cell in (MUTED, MUTED.replace("muted", "audible")):
            self.setup["H"]["cells"][cell]["window"][1] += 1
        with self.assertRaisesRegex(ValueError, "mismatched"):
            self.check()
        for stage, through in (("H", "S"), ("S", "Q")):
            del self.setup[stage], self.marks[stage]
            with self.assertRaises(ValueError):
                self.check()
            self.assertFalse(acting.check(self.setup, self.marks, through=through)[1])

    def test_seal_requires_unicode_scalar_labels(self):
        plan = self.setup["Q"]
        for row, field in ((plan, "build"), (plan["cells"][MUTED], "rubric")):
            original = row[field]
            row[field] = "\U0001f3ac"
            digest = acting.seal(self.setup)["Q"]
            self.assertEqual(acting.seal(json.loads(json.dumps(self.setup)))["Q"], digest)
            for invalid in ("\ud83c", "\udfac", "\ud83c\udfac"):
                row[field] = invalid
                with self.assertRaises(ValueError):
                    acting.seal(self.setup)
            row[field] = original

    def test_cli_and_duplicate_keys(self):
        def run(*args, status=0):
            with redirect_stdout(StringIO()) as out:
                self.assertEqual(acting.main(list(args)), status)
            return out.getvalue()

        with TemporaryDirectory() as temp:
            plan, marks = (str(Path(temp) / name) for name in ("setup", "marks"))
            Path(plan).write_text(run("--example", "setup"))
            Path(marks).write_text(run("--example", "marks"))
            self.assertEqual(json.loads(run("--seal", plan)), acting.seal(self.setup))
            self.assertIn("No M7 qualification", run(plan, marks))
            digests = json.loads(run("--digests", plan, marks))
            self.assertEqual(digests, acting.panel_digests(self.marks))
            self.assertNotIn(self.rows[0]["viewer"], json.dumps(digests))
            self.rows[1]["reaction"] = False
            Path(marks).write_text(json.dumps(self.marks))
            self.assertIn("FAIL", run(plan, marks, status=1))
            changed = json.loads(run("--digests", plan, marks, status=1))
            self.assertEqual(changed["Q"]["setup_sha256"], digests["Q"]["setup_sha256"])
            self.assertNotEqual(changed["Q"]["marks_sha256"], digests["Q"]["marks_sha256"])
            self.assertEqual(changed["S"], digests["S"])
            self.rows[1]["reaction"] = True
            for path, source in ((plan, self.setup), (marks, self.marks)):
                Path(path).write_text(json.dumps({s: source[s] for s in "QS"}))
            rehearsal = json.loads(run("--through", "S", "--digests", plan, marks))
            self.assertEqual(rehearsal, {s: digests[s] for s in "QS"})
            Path(marks).write_text('{"Q": {}, "Q": {}}')
            with redirect_stderr(StringIO()) as err, self.assertRaises(SystemExit) as caught:
                run(plan, marks)
            self.assertEqual(caught.exception.code, 2)
            self.assertIn("duplicate JSON key", err.getvalue())
            for bad_const in ('{"Q": NaN}', '{"Q": Infinity}', '{"Q": -Infinity}'):
                Path(marks).write_text(bad_const)
                with redirect_stderr(StringIO()) as err, self.assertRaises(SystemExit) as caught:
                    run(plan, marks)
                self.assertEqual(caught.exception.code, 2)
                self.assertIn("non-finite JSON number", err.getvalue())


if __name__ == "__main__":
    unittest.main()
