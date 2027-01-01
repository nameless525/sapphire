"""Exercise the offline M6 release review against disposable local Git objects."""
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from . import m7, m7_line47, m7_line77, m7_line78, m7_reference as ref, m7_release_review as review
    from .test_m7_reference import fixture
    from .test_m7_registry import DEVELOPMENT
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7
    import m7_line47
    import m7_line77
    import m7_line78
    import m7_reference as ref
    import m7_release_review as review
    from test_m7_reference import fixture
    from test_m7_registry import DEVELOPMENT


ZONE = ref.rust_path("zone/cooked")
COUNTS = "tests/counts/district-ci.txt"
TAG = "v0.3.0"


TARGETS = {ref.FORMATS[tag - 1][0]: version for tag, version in review.WRITERS.items()}
LATER, THIRD = ({ref.FORMATS[tag - 1][0]: version for tag, version in writers.items()}
                for writers in (review.LATER_WRITERS, review.THIRD_WRITERS))
# The formats that M6 changed up to line 77 and M7 writes again. Every list of first writers names all of them.
LISTED = DEVELOPMENT.keys() & TARGETS.keys()
# "Zone v34", "Zone 34" or "Zone v33 -> v34". "Zone = 13" is a wire tag.
MENTION = re.compile(r"(?<![\w./-])(" + "|".join(sorted(TARGETS, key=len, reverse=True))
                     + r")`? `?v?(\d+)\b(?!\.\d)(?:`? ?(?:->|→) ?`?v?(\d+)\b)?")


def first_writer_lists(text):
    """Return (line, writers, wrong) for each list, and the wrong writer versions of all other lines."""
    occupied = {name: DEVELOPMENT.get(name, old) for name, old, _, _ in ref.FORMATS}
    lists, stray = [], []
    for number, line in enumerate(text.split("\n"), 1):
        found = {(name, int(after or version)) for name, version, after in MENTION.findall(line)}
        new = {(name, version) for name, version in found if version > occupied[name]}
        wrong = sorted((name, version) for name, version in new
                       if version not in (TARGETS[name], LATER.get(name), THIRD.get(name)))
        names = {name for name, _ in new} & LISTED
        if len(names) >= 4 or len(names) >= 2 and re.search(r"first[- ](?:M7 )?writer", line, re.I):
            lists.append((number, names, wrong))
        elif wrong:
            stray.append((number, wrong))
    return lists, stray


class FirstWriterListTests(unittest.TestCase):
    def test_every_list_names_the_reserved_formats_and_versions(self):
        self.assertEqual(LISTED, {"Mesh", "Material", "Zone", "WaterMesh", "Foliage"})
        pages = {}
        for path in sorted(m7.D.rglob("*.md")):
            lists, stray = first_writer_lists(path.read_text(encoding="utf-8"))
            self.assertEqual(stray, [], path.name)
            for number, names, wrong in lists:
                with self.subTest(page=path.name, line=number):
                    self.assertEqual((names, wrong), (LISTED, []))
            if lists:
                pages[path.relative_to(m7.D).as_posix()] = len(lists)
        # A list that the pattern no longer reads would escape the comparison.
        short = {re.sub(r"^.*/(m7-d\d+|README).*$", r"\1", name) for name in pages}
        self.assertLessEqual({"m7-plan.md", "m7-acceptance.md", "m7-architecture.md", "m7-optimization.md", "m7-results.md",
                              "m7-line47.md", "README", *(f"m7-d{n}" for n in (12, 13, 14, 15, 17, 20, 22, 35, 38, 39))}, short)

    def test_a_missing_format_or_a_wrong_version_is_found(self):
        good = "M7 first writers are `Mesh v20`, `Material v20 → v21`, `Zone v34`, `WaterMesh 6` and `Foliage v9`."
        self.assertEqual(first_writer_lists(good), ([(1, LISTED, [])], []))
        for name in LISTED:
            text = re.sub(rf"`{name} [^`]*`", "`x`", good)
            for line in (text, text.replace("first writers", "targets")):
                self.assertEqual(first_writer_lists(line), ([(1, LISTED - {name}, [])], []), line)
        (_, _, wrong), = first_writer_lists(good.replace("Foliage v9", "Foliage v10"))[0]
        self.assertEqual(wrong, [("Foliage", 10)])
        self.assertEqual(first_writer_lists("BI1 writes `WaterMesh v7`."), ([], [(1, [("WaterMesh", 7)])]))
        # Zone and Timeline have a second and a third version, and a fourth is still wrong.
        self.assertEqual((LATER, THIRD), ({"Zone": 35, "Timeline": 6, "Ambient": 3, "Ragdoll": 3},
                                          {"Zone": 36, "Timeline": 7}))
        self.assertEqual(first_writer_lists("`D3` writes `Zone v35` and I9 `Zone v36`."), ([], []))
        self.assertEqual(first_writer_lists("I9 writes `Zone v37`."), ([], [(1, [("Zone", 37)])]))
        self.assertEqual(first_writer_lists("`Timeline v5` is Q1's, `Timeline v6` O10's and `Timeline v7` Q8's."), ([], []))
        self.assertEqual(first_writer_lists("FM1 writes `Timeline v8`."), ([], [(1, [("Timeline", 8)])]))
        self.assertEqual(first_writer_lists("Line 77 has `Mesh v19`, `Zone v33` and `Script = 21`."), ([], []))


class ReleaseReviewTests(unittest.TestCase):
    def git(self, *args, data=None):
        return subprocess.check_output(
            ["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", *args],
            cwd=self.repo, text=True, input=data,
            env=dict(m7.git_env(), GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1"),
        ).strip()

    def commit(self, files):
        for name, text in files.items():
            path = self.repo / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        self.git("add", ".")
        self.git("commit", "-qm", "fixture")
        return self.git("rev-parse", "HEAD")

    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.repo = Path(temp.name)
        self.git("init", "-q")
        self.files = fixture()
        self.files[ref.PLAN] += "".join(f"\n| {k} | details | S | A0 | |" for k in m7.M6_SUPPORT)
        # Development already differs from the historical Zone 29 assumption.
        self.files[ZONE] = self.files[ZONE].replace("= 29;", "= 31;")
        self.files[COUNTS] = "baseline\n"
        self.base = self.commit(self.files)
        pin = patch.object(review, "DEVELOPMENT", self.base)
        pin.start()
        self.addCleanup(pin.stop)
        self.args = ["--engine", str(self.repo), "--json"]

    def output(self, *args, status=0):
        with redirect_stdout(StringIO()) as output:
            self.assertEqual(review.main([*self.args, *args]), status)
        return output.getvalue()

    def report(self, *args, status=0):
        result = json.loads(self.output(*args, status=status))
        self.assertEqual(result["release_handoff"], "unverified")
        self.assertEqual(result["baseline"], self.base)
        self.assertEqual(result["review_inputs"], sorted(m7.M6_IDS))
        self.assertEqual(len(result["observations"]), 100)
        inputs = {r["name"]: r["disposition"] for r in result["observations"] if r["group"] == "inputs"}
        self.assertEqual(inputs, dict.fromkeys(m7.M6_IDS, "open"))
        return result

    def rejected(self, *args):
        with redirect_stdout(StringIO()) as output, redirect_stderr(StringIO()), self.assertRaises(SystemExit) as error:
            review.main([*self.args, *args])
        self.assertEqual(error.exception.code, 2)
        self.assertEqual(output.getvalue(), "")

    def test_since_line47_reports_reverts_even_when_baseline_matches(self):
        changed = self.commit({"extra/fixture": "added later"})
        with patch.object(m7, "M6_LINE47", changed):
            result = self.report("--candidate", self.base, "--since-line47", "--check", status=1)
            self.assertEqual(result["tree_diff"], {"covered": [], "unreviewed": []})
            self.assertEqual(result["since_line47"], {"covered": [], "unreviewed": ["extra/fixture"]})
            self.assertNotIn("line47", result)

    def test_since_line78_sees_a_revert_even_when_development_matches(self):
        shader = "crates/sapphire_render/shaders/cover.wgsl"
        pin = self.commit({shader: "trial", COUNTS: "updated\n"})
        self.git("tag", TAG, self.base)
        with patch.object(m7, "M6_LINE78", pin):
            report = self.report("--since-line78", "--check", status=1)
            self.assertEqual(report["tree_diff"], {"covered": [], "unreviewed": []})
            self.assertEqual(report["since_line78"], {"covered": [COUNTS], "unreviewed": [shader]})
            self.assertNotIn("line78", report)
        with patch.object(m7, "M6_LINE78", "a" * len(self.base)):
            self.rejected("--since-line78")

    def test_line78_only_attaches_to_the_exact_commit_even_when_the_tree_is_identical(self):
        paths = [p for row in m7_line78._ALL for p in row["paths"]]
        pin = self.commit({p: self.files.get(p, "") + "\nline 78\n" for p in paths})
        self.git("tag", "-a", TAG, "-m", "fixture")
        self.git("commit", "--allow-empty", "-qm", "same tree, different revision")
        with patch.object(m7, "M6_LINE77", self.base), patch.object(m7, "M6_LINE78", pin):
            report = self.report("--candidate", pin, "--since-line77", "--since-line78", "--check", status=1)
            delta = report["line78"]
            self.assertEqual((delta["baseline"], delta["revision"]), (self.base, pin))
            self.assertEqual((delta["paths"], delta["watched"], delta["outside_watches"]), (63, 9, 54))
            self.assertEqual(report["since_line77"], report["tree_diff"])
            self.assertEqual(report["since_line78"], {"covered": [], "unreviewed": []})
            self.assertNotIn("line77", report)
            self.assertEqual(self.report()["line78"], delta)
            other = self.report("--candidate", "HEAD", "--since-line78")
            self.assertEqual(other["since_line78"], report["since_line78"])
            self.assertNotIn("line78", other)
            with redirect_stdout(StringIO()) as output:
                review.summary(report)
            self.assertIn("63 changed paths. See line78.groups", output.getvalue())
            self.assertEqual(output.getvalue().count("Since line 77 ·"), 1)
            self.assertIn("Since line 78 · 0 changed paths.\n", output.getvalue())
            impact, = [line for line in output.getvalue().splitlines() if " --impact " in line]
            self.assertEqual(set(impact.split(" --impact ")[1].split()),
                             set(report["impact_inputs"]) | {row["owner"] for row in delta["groups"]})

    def test_line78_coverage_is_exact_and_uses_registered_owners(self):
        paths = sorted(p for row in m7_line78._ALL for p in row["paths"])
        groups = m7_line78.coverage(reversed(paths))
        self.assertEqual((len(paths), len(groups)), (63, 19))
        packages, _, scenarios, _, _ = m7.parse()
        for row in groups:
            self.assertTrue(row["check"] and row["paths"])
            self.assertEqual(row["count"], len(row["paths"]))
            self.assertIn(row["owner"], packages)
            self.assertIn(row["owner"], scenarios[row["scenario"]]["packages"])
        owners = {p: row["owner"] for row in groups for p in row["paths"]}
        self.assertEqual(owners["crates/sapphire_render/src/cover_surfaces/lattice.rs"], "WL8")
        self.assertEqual(owners["crates/sapphire_render/tests/gpu/shadows/view_culled.rs"], "HI1")
        self.assertEqual({p for p in paths if p.startswith("tests/golden/")},
                         {"tests/golden/" + name for name in m7_line78.GOLDENS})
        groups[0]["paths"].clear()
        self.assertTrue(m7_line78.coverage(paths)[0]["paths"])
        for invalid in (paths[:-1], paths[1:] + paths[-1:], paths[:-1] + ["unknown.rs"]):
            with self.assertRaises(ValueError):
                m7_line78.coverage(invalid)
            with patch.object(review, "tree_diff", return_value={"covered": invalid, "unreviewed": []}):
                with self.assertRaisesRegex(ValueError, "unexpected paths"):
                    review.line78_delta(self.repo, {})

    def test_line77_owners_are_ordered_and_registered(self):
        # line77_delta pins the path digest. coverage gives each path to its first matching row.
        self.assertEqual((m7_line77.TOTAL, m7_line77.GOLDEN), (1446, 808))
        self.assertEqual(sum(row["count"] for row in m7_line77._ALL), m7_line77.TOTAL)
        self.assertEqual(sum(row["count"] for row in m7_line77._GOLDENS), m7_line77.GOLDEN)
        self.assertEqual(len({row["group"] for row in m7_line77._ALL}), 71)
        packages, _, scenarios, _, _ = m7.parse()
        for row in m7_line77._ALL:
            self.assertIn(row["owner"], packages)
            self.assertIn(row["owner"], scenarios[row["scenario"]]["packages"])
        for path, group in (("crates/sapphire_render/src/vfx/mesh.rs", "effects"),
                            ("crates/sapphire_render/src/view_cull.rs", "view-culling"),
                            ("tests/golden/debug-water-depth.metal.png", "golden-river"),
                            ("tests/golden/rain-face-wet.metal.png", "golden-faces")):
            row = next(row for row in m7_line77._ALL if row["match"].match(path))
            self.assertEqual(row["group"], group)
        with patch.object(review, "tree_diff", return_value={"covered": ["docs/m6-plan.md"], "unreviewed": []}):
            with self.assertRaisesRegex(ValueError, "unexpected paths"):
                review.line77_delta(self.repo, {})
        with self.assertRaisesRegex(ValueError, "distinct paths"):
            m7_line77.coverage(["docs/m6-plan.md"])

    def test_pipeline_inventory_row_is_not_a_second_input(self):
        plan = self.files[ref.PLAN]
        row = "| W9 | none if its uniform term holds | | | | | |\n"
        self.commit({ref.PLAN: plan + "\n| Package | New pipeline keys | a | b | c | d | e |\n|---|---|---|---|---|---|---|\n" + row})
        result = self.report("--candidate", "HEAD")
        self.assertEqual((result["changed_rows"], result["changed_input_text"]), (0, []))

    def test_line47_delta_is_exact_and_preserves_independent_cooks(self):
        # The path digest in line47_delta is independent of the assignment table.
        paths = sorted(p for row in m7_line47._ALL for p in row["paths"])
        self.assertEqual(len(paths), 853)
        observed = {"covered": paths[:621], "unreviewed": paths[621:]}
        with patch.object(review, "tree_diff", return_value=observed):
            groups = review.line47_delta(self.repo, {})["groups"]
        self.assertEqual(len(groups), 74)
        self.assertEqual(groups, m7_line47.coverage(reversed(paths)))
        self.assertEqual(len({r["group"] for r in groups}), 74)
        self.assertTrue(all(r["check"] for r in groups))
        packages, _, scenarios, _, _ = m7.parse()
        for row in groups:
            self.assertIn(row["owner"], packages)
            self.assertIn(row["owner"], scenarios[row["scenario"]]["packages"])
        images = [p for p in paths if p.startswith("tests/golden/")]
        self.assertEqual(len(images), 612)
        golden = m7_line47.golden_coverage(images)
        self.assertEqual([sum(g["count"] for g in golden if g["cook"] == c)
                          for c in ("desktop", "mobile", None)], [604, 7, 1])
        checks = {g["group"]: g["check"] for g in golden}
        self.assertTrue(checks["golden-ocean"].endswith(
            "Time ssr, ssr-lake and ssr-coast for the W10 kill line."))
        self.assertTrue(checks["golden-storms"].endswith("N14 is closed. Qualify N8b + N9."))
        for fn, items in ((m7_line47.coverage, paths), (m7_line47.golden_coverage, images)):
            for invalid in (items[:-1], items + items[-1:], items[:-1] + ["tests/golden/wrong.png"]):
                with self.assertRaises(ValueError):
                    fn(invalid)
        groups[0]["paths"].clear()
        self.assertEqual(m7_line47.coverage(paths)[0]["count"], len(m7_line47.coverage(paths)[0]["paths"]))

    def test_only_exact_release_tag_can_start_default_review(self):
        self.rejected()
        self.git("branch", TAG)
        self.rejected()
        self.git("branch", "refs/tags/" + TAG)
        self.rejected()
        self.git("tag", TAG, "HEAD:" + ZONE)
        self.rejected()

    def test_symbolic_tag_cannot_follow_a_branch_into_the_default_review(self):
        branch = self.git("symbolic-ref", "HEAD")
        self.git("symbolic-ref", review.TAG, branch)
        self.rejected()
        revision = self.commit({ZONE: ""})
        self.rejected()
        self.assertEqual(self.report("--candidate", "HEAD")["revision"], revision)

    def test_descendant_of_the_release_namespace_is_not_the_release(self):
        self.git("tag", TAG + "/rc1")
        self.rejected()

    def test_unknown_or_noncommit_candidate_never_falls_back_to_tag(self):
        self.git("tag", TAG)
        for candidate in ("unknown", "HEAD^{tree}", ""):
            with self.subTest(candidate=candidate):
                self.rejected("--candidate", candidate)
        with patch.object(review, "DEVELOPMENT", "a" * 40):
            self.rejected()

    def test_lightweight_tag_ignores_later_head_and_dirty_tree(self):
        self.git("tag", TAG)
        raw = self.output("--check")
        before = json.loads(raw)
        self.assertEqual(before["mode"], "tag")
        self.assertEqual(before["tag_object"], self.base)
        self.assertEqual(before["revision"], self.base)
        self.assertEqual(before["release_handoff"], "unverified")
        self.assertEqual(before["changed_files"], [])
        self.assertEqual(before["tree_diff"], {"covered": [], "unreviewed": []})
        self.assertEqual(before["changed_rows"], 0)
        self.assertEqual(before["review_writer_versions"], [])
        self.commit({ZONE: ""})
        (self.repo / ref.PLAN).write_text("", encoding="utf-8")
        self.assertEqual(self.output("--check"), raw)

    def test_annotated_tag_identity_and_explicit_rehearsal(self):
        revision = self.commit({ZONE: self.files[ZONE].replace("= 31;", "= 29;")})
        self.git("tag", "-a", TAG, "-m", "annotated")
        tagged = self.report()
        self.assertEqual(tagged["mode"], "tag")
        self.assertEqual(tagged["tag_object"], self.git("rev-parse", "refs/tags/" + TAG))
        self.assertNotEqual(tagged["tag_object"], revision)
        self.assertEqual(tagged["revision"], revision)
        self.assertEqual(tagged["changed_files"], [ZONE])
        self.assertEqual(tagged["changed_rows"], 2)
        changes = {row["group"]: (row["name"], row["baseline"], row["observed"], row["path"], row["line"])
                   for row in tagged["observations"] if row["changed"]}
        self.assertEqual(changes, {group: ("Zone", 31, 29, ZONE, 2) for group in ("source_pins", "cooked_versions")})
        rehearsal = self.report("--candidate", TAG, "--check", status=1)
        self.assertEqual(rehearsal["mode"], "rehearsal")
        self.assertIsNone(rehearsal["tag_object"])
        self.assertEqual(rehearsal["revision"], revision)
        self.assertEqual(rehearsal["observations"], tagged["observations"])

    def test_wording_change_without_status_change(self):
        # A Unicode line separator inside a cell must not shift subsequent Git line numbers.
        self.commit({ref.PLAN: self.files[ref.PLAN].replace("documented.", "new\u2028wording.", 1)})
        wording = self.report("--candidate", "HEAD", "--check", status=1)
        self.assertEqual(wording["changed_files"], [ref.PLAN])
        self.assertEqual(wording["changed_input_text"], ["A1"])
        self.assertEqual(wording["impact_inputs"], ["A1", "A5", "N14", "W10"])
        self.assertEqual(wording["changed_rows"], 0)

    def test_input_trace_keeps_pending_gates_and_the_development_hold(self):
        self.git("tag", TAG)
        self.assertEqual(self.report("--check")["impact_inputs"], ["A5", "N14", "W10"])
        with redirect_stdout(StringIO()) as output:
            self.assertEqual(review.main(["--engine", str(self.repo)]), 0)
        self.assertIn("python3 -ISB designs/tools/m7.py --impact A5 N14 W10\n", output.getvalue())
        self.assertIn("indirect consumers", output.getvalue())
        self.commit({ZONE: self.files[ZONE].replace("= 31;", "= 34;")})
        changed = self.report("--candidate", "HEAD", "--check", status=1)
        self.assertEqual(changed["review_writer_versions"], ["Zone"])
        self.assertEqual(changed["impact_inputs"], ["A5", "N14", "W10"])

    def test_a5c_hold_survives_a_marker_and_detects_source_only_changes(self):
        self.git("tag", TAG)
        source = "crates/sapphire_body_pose/src/graph/v2_tests.rs"
        fixtures = "crates/sapphire_body_pose/tests/fixtures/graphs"
        report = self.report("--check")
        self.assertEqual(list(report["qualification_holds"]), ["A5"])
        hold = report["qualification_holds"]["A5"]
        self.assertIn(hold, report["open_checks"])
        self.assertIn("every_frozen_graph_plays_what_version_1_played", hold)
        self.assertIn("A5", report["impact_inputs"])
        self.assertIn("A5", m7.M6_IDS - m7.M6_PENDING_GATES)
        self.commit({source: "test change", fixtures + "/hero.animgraph.ron": "fixture change"})
        after = self.report("--candidate", "HEAD", "--check", status=1)
        self.assertEqual(after["changed_rows"], 0)
        self.assertEqual(after["changed_files"], [source, fixtures])
        self.assertEqual(after["qualification_holds"], report["qualification_holds"])
        self.assertEqual(after["impact_inputs"], report["impact_inputs"])

    def test_evidence_only_drift_is_sorted_and_checked(self):
        scenes = "tests/golden/scenes.ron"
        self.commit({scenes: "[]\n", COUNTS: "updated\n", "unrelated.txt": "ignored"})
        self.git("tag", TAG)
        evidence = self.report("--check", status=1)
        self.assertEqual(evidence["changed_files"], [COUNTS, "tests/golden"])
        self.assertEqual(evidence["tree_diff"], {"covered": [COUNTS, scenes], "unreviewed": ["unrelated.txt"]})
        self.assertEqual(evidence["changed_rows"], 0)
        self.assertEqual(evidence["objects"]["tests/golden"]["observed"]["oid"],
                         self.git("rev-parse", "HEAD:tests/golden"))

    def test_source_only_drift_outside_watched_paths_fails_check(self):
        shader = "crates/sapphire_render/shaders/froxels.wgsl"
        before = self.commit({shader: "old"})
        self.commit({shader: "new"})
        with patch.object(review, "DEVELOPMENT", before):
            report = json.loads(self.output("--candidate", "HEAD", "--check", status=1))
            self.assertEqual(json.loads(self.output("--candidate", "HEAD")), report)
            with redirect_stdout(StringIO()) as output:
                self.assertEqual(review.main(["--engine", str(self.repo), "--candidate", "HEAD", "--check"]), 1)
            self.assertIn("tree_diff.unreviewed", output.getvalue())
        self.assertEqual(report["changed_rows"], 0)
        self.assertEqual(report["changed_files"], [])
        self.assertEqual(report["review_support"], [])
        self.assertEqual(report["tree_diff"], {"covered": [], "unreviewed": [shader]})

    def test_tree_diff_preserves_both_rename_ends_and_exact_tree_boundary(self):
        source = "tests/golden/sample.png"
        dest = "tests/golden-copy/a b.png"
        if os.name != "nt":
            dest = dest.replace("a b", "a\nb\t")
        before = self.commit({source: "contents"})
        (self.repo / dest).parent.mkdir()
        (self.repo / source).rename(self.repo / dest)
        after = self.commit({})
        with patch.object(review, "DEVELOPMENT", before):
            diff = json.loads(self.output("--candidate", after))["tree_diff"]
        self.assertEqual(diff, {"covered": [source], "unreviewed": [dest]})

    def test_tree_diff_retains_raw_path_bytes_and_rejects_truncation(self):
        raw = b"src/\xff.rs\0src/\xfe.rs\0"
        with patch.object(review, "git", return_value=raw):
            diff = review.tree_diff(self.repo, self.base, "other", set())
            paths = json.loads(json.dumps(diff))["unreviewed"]
            self.assertEqual([p.encode("utf-8", "surrogateescape") for p in paths],
                             [b"src/\xfe.rs", b"src/\xff.rs"])
        for bad in (raw[:-1], raw + b"\0"):
            with patch.object(review, "git", return_value=bad), self.assertRaises(ValueError):
                review.tree_diff(self.repo, self.base, "other", set())

    def test_incomplete_local_tree_cannot_be_confused_with_deleted_input(self):
        # An actual Git tree referring to a missing blob, with no configured remote.
        missing = "a" * len(self.base)
        docs = self.git("mktree", "--missing", data=f"100644 blob {missing}\tm6-plan.md\n")
        tree = self.git("mktree", data=f"040000 tree {docs}\tdocs\n")
        bad = self.git("commit-tree", tree, "-m", "missing local object")
        self.rejected("--candidate", bad)
        self.rejected("--candidate", bad, "--check")
        self.git("rm", "-q", "--", ref.PLAN)
        removed = self.commit({})
        report = self.report("--candidate", removed, "--check", status=1)
        self.assertEqual(report["changed_files"], [ref.PLAN])
        self.assertEqual(report["tree_diff"], {"covered": [ref.PLAN], "unreviewed": []})
        self.assertIn(ref.PLAN, report["missing_or_wrong_type"])

    def test_supporting_rows_track_content_without_inheriting_a_sibling(self):
        before = self.files[ref.PLAN]
        text = before.replace("| Y1 | details", "| Y1 | updated")
        text = text.replace("\n| H6b | details | S | A0 | |", "")
        self.commit({ref.PLAN: text + "\n| W7 | duplicate | S | A0 | |"})
        result = self.report("--candidate", "HEAD", "--check", status=1)
        self.assertEqual(result["changed_rows"], 0)
        self.assertEqual(result["review_support"], ["H6b", "W7", "Y1"])
        self.assertEqual(result["impact_inputs"], ["A5", "H6b", "N14", "W10", "W7", "Y1"])
        rows = result["supporting_rows"]
        self.assertEqual(rows["H6b"]["observed"]["marker"], "missing")
        self.assertEqual(rows["W7"]["observed"]["marker"], "duplicate")
        self.assertIsNotNone(rows["H6"]["observed"]["line"])
        self.assertIsNone(rows["H6b"]["observed"]["row_sha256"])

    def test_missing_and_occupied_writer_versions_require_review(self):
        mesh = ref.rust_path("assets/mesh/mod")
        material = ref.rust_path("assets/material/mod")
        self.commit({mesh: self.files[mesh].replace("= 18;", "= UNKNOWN;"),
                     material: self.files[material].replace("= 18;", "= 21;"),
                     ZONE: self.files[ZONE].replace("= 31;", "= 34;")})
        result = self.report("--candidate", "HEAD", "--check", status=1)
        self.assertCountEqual(result["review_writer_versions"], ["Mesh", "Material", "Zone"])
        writers = {r["name"]: r["reserved_writer"] for r in result["observations"] if "reserved_writer" in r}
        self.assertEqual(len(writers), 26)
        self.assertEqual(writers["Zone"], 34)

    def test_line_77_reservations_follow_the_line_46_formats(self):
        material, foliage = ref.rust_path("assets/material/mod"), ref.rust_path("zone/foliage")
        self.commit({material: self.files[material].replace("= 18;", "= 19;"),
                     foliage: self.files[foliage].replace("= 4;", "= 8;")})
        report = self.report("--candidate", "HEAD", "--check", status=1)
        self.assertEqual(report["review_writer_versions"], [])
        writers = {r["name"]: (r["observed"], r["reserved_writer"])
                   for r in report["observations"] if "reserved_writer" in r}
        self.assertEqual([writers[name] for name in ("Material", "Foliage", "Mesh")],
                         [(19, 21), (8, 9), (18, 20)])
        self.commit({foliage: self.files[foliage].replace("= 4;", "= 9;")})
        self.assertEqual(self.report("--candidate", "HEAD")["review_writer_versions"], ["Foliage"])

    def test_open_checks_reflect_the_line_77_dispositions(self):
        text = "\n".join(review.OPEN)
        self.assertIn("N8b + N9 qualification on matching workloads (N14 killed at line 77)", text)
        self.assertIn("Z2 final run (3c48a7fb6, some windows at 43dee61e0)", text)
        for still_open in ("Z4 docs/m7-handoff.md", "exact tag", "m6_0_3_0_contract.lock"):
            self.assertIn(still_open, text)
        self.assertIn("N14", m7.M6_PENDING_GATES & m7.M6_IDS)

    def test_missing_constant_is_reported_as_unknown(self):
        path = ref.rust_path("assets/pack/mod")
        self.commit({path: "// no PACK_VERSION\n"})
        result = self.report("--candidate", "HEAD", "--check", status=1)
        row, = [r for r in result["observations"] if r["changed"]]
        self.assertEqual((row["name"], row["baseline"], row["observed"], row["line"]),
                         ("PACK_VERSION", 6, None, None))

    def move(self, files):
        for old in files:
            (self.repo / old).unlink()
        return self.commit({ref.MOVED[old]: text for old, text in files.items()})

    def test_moved_formats_keep_their_values(self):
        base = self.report("--candidate", self.base)
        self.assertNotIn("moved_files", base)
        self.move({old: self.files[old] for old in ref.MOVED})
        result = self.report("--candidate", "HEAD")
        self.assertEqual(result["changed_rows"], 0)
        self.assertEqual(result["review_writer_versions"], [])
        self.assertEqual(result["missing_or_wrong_type"], base["missing_or_wrong_type"])
        self.assertEqual(result["moved_files"], ref.MOVED)
        both = sorted([*ref.MOVED, *ref.MOVED.values()])
        self.assertEqual(result["changed_files"], both)
        self.assertEqual(result["tree_diff"], {"covered": both, "unreviewed": []})
        paths = {r["name"]: r["path"] for r in result["observations"] if r["group"] == "cooked_versions"}
        self.assertEqual(paths["Clip"], "crates/sapphire_pose_formats/src/clip.rs")
        with redirect_stdout(StringIO()) as output:
            review.main(["--engine", str(self.repo), "--candidate", "HEAD"])
        self.assertIn("clip.rs → crates/sapphire_pose_formats/src/clip.rs", output.getvalue())

    def test_a_moved_format_still_reports_drift_and_loss(self):
        clip, rig = ref.rust_path("assets/clip"), ref.rust_path("assets/rig")
        self.move({clip: self.files[clip].replace("= 2;", "= 3;")})
        (self.repo / rig).unlink()
        self.commit({})
        result = self.report("--candidate", "HEAD", "--check", status=1)
        changed = {r["name"]: r["observed"] for r in result["observations"] if r["changed"]}
        self.assertEqual({name: changed[name] for name in ("Clip", "Rig")}, {"Clip": 3, "Rig": None})
        self.assertIn("Clip", result["review_writer_versions"])
        base = self.report("--candidate", self.base)["missing_or_wrong_type"]
        self.assertEqual(result["missing_or_wrong_type"], sorted([*base, rig]))
        self.assertEqual(result["moved_files"], {clip: ref.MOVED[clip]})

    def test_registry_change_tracks_the_declaring_module(self):
        self.commit({ref.GRAPH: self.files[ref.GRAPH].replace("sgraph", "other")})
        result = self.report("--candidate", "HEAD", "--check", status=1)
        self.assertEqual(result["changed_files"], [ref.GRAPH])
        row, = [r for r in result["observations"] if r["changed"]]
        self.assertEqual((row["group"], row["name"]), ("asset_slots", "extension"))


if __name__ == "__main__":
    unittest.main()
