"""Shared parser and D35 review, independent edited sources, checks and diagnostics."""
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import re
import shutil
from statistics import median
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import luau_check, m7_api as api, m7_edit as edit, m7_needs as needs
    from .luau_types import batch_parser
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api as api
    import m7_edit as edit
    import m7_needs as needs
    from luau_types import batch_parser


COMMAND = [sys.executable, "-ISB", needs.__file__]


class BatchMeasurements(unittest.TestCase):
    """Replay the archived measurements offline, without timing the current host."""

    @classmethod
    def setUpClass(cls):
        tools = Path(__file__).resolve().parent
        cls.capture = json.loads((tools / "luau_types/batch_parser_arm64.json").read_text(encoding="utf-8"))
        review = (tools.parent / "m7-integrated-review.md").read_text(encoding="utf-8")
        cls.section = review.split("### Parse and check batches", 1)[1].split("\n#", 1)[0]

    def test_raw_trials_reproduce_medians_paired_savings_and_wins(self):
        for suite, arms in (("base", ("individual", "analyzer", "both")),
                            ("diagnostics", ("one", "four", "eight"))):
            diagnostics = suite == "diagnostics"
            with tempfile.TemporaryDirectory() as folder:
                cases = batch_parser.cases(Path(folder), diagnostics)
            rows = self.capture[suite]
            self.assertCountEqual([(r["case"], r["files"]) for r in rows],
                                  [(case, len(jobs)) for case, (jobs, _) in cases.items()])
            for row in rows:
                with self.subTest(suite=suite, case=row["case"]):
                    trials = row["ns"]
                    self.assertEqual(len(trials), 12)  # Two rounds of all six orders.
                    for trial in trials:
                        self.assertEqual(len(trial), 3)
                        self.assertTrue(all(type(ns) is int and ns > 0 for ns in trial))
                    ms = {arm: round(median(times) / 1_000_000, 3) for arm, times in zip(arms, zip(*trials))}
                    paired = {}
                    for i, arm in enumerate(arms[:2]):
                        savings = [100 * (t[i] - t[2]) / t[i] for t in trials]
                        paired[arm] = dict(percent=round(median(savings), 2), wins=sum(v > 0 for v in savings))
                    self.assertEqual(row["ms"], ms)
                    self.assertEqual(row["paired"], paired)
                    self.assertEqual(batch_parser.compare(trials, diagnostics),
                                     dict(ms=ms, paired=paired, ns=trials))

    def test_review_tables_match_capture(self):
        expected = []
        for row in self.capture["base"]:
            ms, paired = row["ms"], row["paired"]
            expected.append([row["files"], ms["individual"], ms["analyzer"], ms["both"],
                             paired["individual"]["percent"], paired["analyzer"]["percent"]])
        for row in self.capture["diagnostics"]:
            ms, paired = row["ms"], row["paired"]["one"]
            expected.append([ms["one"], ms["four"], ms["eight"], paired["percent"],
                             f'{paired["wins"]}/{len(row["ns"])}'])
        actual = []
        for line in self.section.replace("−", "-").splitlines():
            if line.lstrip().startswith("|") and re.search(r"\d%", line):
                cells = line.strip(" |").split("|")[1:]
                actual.append([c.strip() if "/" in c else float(c.strip().removesuffix("%")) for c in cells])
        self.assertCountEqual(actual, expected)

    def test_dense_trials_and_published_peak_bytes(self):
        memory = self.capture["memory"]
        self.assertCountEqual([row["files"] for row in memory], [2, 8, 16])
        numbers = set(re.findall(r"\b\d+\b", self.section.replace(",", "")))
        for row in memory:
            self.assertTrue(0 < row["source_bytes"] <= edit.LIMIT)
            self.assertEqual(row["source_bytes"] % row["files"], 0)  # Repeated copies of one source.
            for key in ("separate_peak_bytes", "capped_peak_bytes"):
                peaks = row[key]
                self.assertEqual(len(peaks), 4)
                self.assertTrue(all(type(n) is int and n > 0 for n in peaks))
                self.assertIn(str(max(peaks)), numbers)


class BatchOptions(unittest.TestCase):
    def test_bad_or_incomplete_requests_fail_before_opening_even_the_first_file(self):
        with patch.object(needs, "EditSession") as session, patch.object(edit, "read_source") as read:
            for args in (
                    [], ["--preview-many", "a", "--jobs", "1"], ["--source", "b", "--jobs", "2"],
                    ["--check", "sim", "a", "--analyzer", "a", "--jobs", "2", "--jobs", "2"],
                    ["--check", "sim", "a", "--analyzer", "a", "--jobs", "0"],
                    ["--check", "sim", "a", "--analyzer", "a", "--jobs", "9"],
                    ["--preview-many"], ["--preview-many", "a", "--preview-many", "b"],
                    ["--preview-many", "a", "--analyzer", "ignored"],
                    ["--preview-many", "a", "--check-example", "sim"],
                    ["--preview-many", "a", "--source", "b"], ["--preview-many", "a", ""],
                    ["--preview-many", "a", "--check", "sim", "b", "--analyzer", "unused"],
                    ["--check", "sim"], ["--check", "sim", "a"],
                    ["--check", "sim", "a", "--check", "cook", "b", "--analyzer", "unused"],
                    ["--check", "sim", "a", "--check", "missing", "b", "--analyzer", "unused"],
                    ["--check", "sim", "a", "--check", "stage", "", "--analyzer", "unused"],
                    ["--check", "sim", "a", "--analyzer", ""],
                    ["--check", "sim", "a", "--analyzer", "x", "--analyzer", "x"],
                    ["--check", "sim", "a", "--source", "a", "--analyzer", "x"],
                    ["--check", "sim", "a", "--check-example", "sim", "--analyzer", "x"],
                    ["--source", "a", "--source", "b"], ["--source", "a", "--analyzer", "unused"],
                    ["--source", "a", "--check-example", "sim", "--check-example", "sim", "--analyzer", "x"],
                    ["--preview", "a"]):
                out, err = StringIO(), StringIO()
                with self.subTest(args=args), redirect_stderr(err), redirect_stdout(out), \
                        self.assertRaises(SystemExit) as stop:
                    needs.main([*args, "--json"])
                self.assertEqual((stop.exception.code, out.getvalue()), (2, ""))
                self.assertIn("error:", err.getvalue())
                self.assertNotIn("Traceback", err.getvalue())
            session.assert_not_called()
            read.assert_not_called()

    def test_parallel_rechecks_are_opt_in_and_bounded(self):
        with patch.object(edit, "read_body") as read:
            for jobs in (0, -1, 9, True, 2.0, "1"):
                with self.subTest(jobs=jobs), self.assertRaises(ValueError):
                    needs.batch([("sim", "a")], "tool", jobs=jobs)
            self.assertRaises(ValueError, needs.batch, [(None, "a")], jobs=2)
            read.assert_not_called()
        edits = [edit.StrictEdit(str(i), "sim", Path(f"{i}.luau"), ("p", "s")) for i in range(3)]

        def analyze(body, wrapper, path, analyzer, template):
            if body == "1":
                raise ValueError(f"{path}:5:16: error {body}")

        with patch.object(edit, "clean_indices", return_value={2}), \
                patch.object(edit, "analyze", side_effect=analyze) as review:
            expected = needs._strict_errors(edits, "tool", 1)
            self.assertEqual(list(expected), [0, 1])
            self.assertIsNone(expected[0])
            self.assertEqual(expected[1][0]["source"], "1.luau")
            with patch("concurrent.futures.ThreadPoolExecutor", side_effect=RuntimeError("unavailable")) as pool:
                self.assertEqual(needs._strict_errors(edits, "tool", 8), expected)
                pool.assert_called_once_with(max_workers=2)
                self.assertEqual(review.call_count, 4)
                with patch.object(edit, "clean_indices", return_value={0, 1, 2}):
                    self.assertFalse(needs._strict_errors(edits, "tool", 8))
                pool.assert_called_once()

    def test_each_published_selection_rechecks_the_exact_document(self):
        session = needs.EditSession()
        spec = api.RUNTIME_STARTERS["surge"]
        source = spec.source.read_text(encoding="utf-8")
        change = source.replace("max_hits = 8", "max_hits = 9")
        self.assertNotEqual(source, change)
        outputs = [api.starter(key).rstrip("\n") for key in ("surge", "quest", "receipts")]
        with patch.object(Path, "read_text", side_effect=[source] * 3 + [change, "\0", source]) as read, \
                patch.object(api, "read_design", wraps=api.read_design) as extract:
            self.assertEqual([session.published(key) for key in ("surge", "quest", "receipts")], outputs)
            extract.assert_called_once()
            self.assertIn("max_hits = 9", session.published("surge"))
            with self.assertRaisesRegex(ValueError, "NUL"):
                session.published("surge")
            self.assertEqual(session.published("surge"), outputs[0])
            self.assertEqual((read.call_count, extract.call_count), (6, 4))
        self.assertEqual(len(session._designs), 1)
        for key in api.RUNTIME_STARTERS:
            self.assertEqual(session.published(key), api.starter(key).rstrip("\n"))
        self.assertEqual(set(session._designs), {s.source for s in api.RUNTIME_STARTERS.values() if s.select})

    def test_invalid_inputs_keep_independent_diagnostics_without_toolchain_work(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(needs, "parser_binary") as binary, \
                patch.object(api, "inventory") as inventory:
            paths = [Path(folder, "missing.luau")]
            for i, data in enumerate((b"--!strict\n--@cook\n", b"\xff", b"\0", b" " * (edit.LIMIT + 1))):
                path = Path(folder, str(i))
                path.write_bytes(data)
                paths.append(path)
            result = needs.batch((None, path) for path in paths)
            self.assertFalse(result["ok"])
            self.assertEqual([row["source"] for row in result["results"]], list(map(str, paths)))
            for row in result["results"]:
                self.assertFalse(row["ok"])
                self.assertEqual(row["phase"], "input")
                self.assertIsNone(row["mode"])
                self.assertTrue(row["diagnostics"])
                self.assertNotIn("namespace_mask", row)
            self.assertEqual(result["results"][1]["diagnostics"][0]["line"], 2)
            binary.assert_not_called()
            inventory.assert_not_called()


class BatchEdits(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            raise unittest.SkipTest("Luau preview needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            raise unittest.SkipTest(str(error))

    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.folder = Path(work.name)
        self.sim = self.write("boss é.luau", api.starter("sim"))
        self.stage = self.write("hud.luau", api.starter("stage"))

    def write(self, name, source):
        path = self.folder / name
        path.write_text(source, encoding="utf-8")
        return path

    def failure(self, row, phase):
        self.assertFalse(row["ok"])
        self.assertEqual(row["phase"], phase)
        self.assertTrue(row["diagnostics"])
        self.assertFalse(set(row) & {"sites", "grants", "subscriptions", "contexts", "namespace_mask",
                                     "combined_mask", "stage_event_mask", "scope"})

    def test_all_runtime_previews_match_single_reports_including_exact_sites(self):
        paths = [self.write(name, api.starter(name)) for name in api.RUNTIME_STARTERS]
        result = json.loads(subprocess.check_output([*COMMAND, "--preview-many", *paths, "--json"]))
        self.assertEqual(set(result), {"ok", "results"})
        self.assertTrue(result["ok"])
        expected = [dict(needs.preview(path), source=str(path), ok=True, diagnostics=[]) for path in paths]
        self.assertEqual(result["results"], expected)
        self.assertEqual(sum(len(report["sites"]) for report in expected), 120)

    def test_one_session_per_batch_rereads_duplicates_and_revalidates_the_next_batch(self):
        jobs = [(None, self.sim)] * 3
        sources = [api.starter("sim"), api.starter("stage"), api.starter("sim")]
        with patch.object(edit, "read_source", side_effect=sources) as read, \
                patch.object(needs, "parser_binary", wraps=needs.parser_binary) as binary, \
                patch.object(api, "inventory", wraps=api.inventory) as inventory, \
                patch.object(edit, "analyze") as analyzer:
            first, other, last = needs.batch(jobs)["results"]
            self.assertEqual(read.call_count, len(jobs))
            binary.assert_called_once()
            inventory.assert_called_once()
            analyzer.assert_not_called()
            self.assertEqual(first, last)
            self.assertEqual([first["mode"], other["mode"], last["mode"]], ["sim", "stage", "sim"])
            first["subscriptions"][0]["producer"].clear()
            first["sites"].clear()
            self.assertTrue(last["subscriptions"][0]["producer"])
            self.assertTrue(last["sites"])
            inventory.side_effect = ValueError("unreviewed catalogue")
            read.side_effect = [sources[0]]
            failed, = needs.batch(jobs[:1])["results"]
            self.failure(failed, "grants")
            self.assertIn("unreviewed catalogue", failed["diagnostics"][0]["message"])
            self.assertEqual((binary.call_count, inventory.call_count), (2, 2))
        self.assertTrue(needs.batch(jobs[:1])["ok"])

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_parallel_diagnostics_preserve_order_paths_and_no_failed_grants(self):
        analyzer = os.environ["LUAU_ANALYZER"]
        typo = api.starter("sim").replace("ev.health", "ev.heath")
        errors = [("sim", self.write(f"error {i}.luau", typo.replace("ev.heath", f"ev.heath{i}")))
                  for i in range(5)]
        jobs = [errors[2], ("stage", self.stage), *errors, ("sim", self.sim),
                ("sim", self.stage), ("sim", self.write("syntax.luau", typo + "\nlocal tail = ("))]
        baseline = needs.batch(jobs, analyzer)
        self.assertEqual([row.get("phase") for row in baseline["results"]],
                         ["strict", None] + ["strict"] * 5 + [None, "input", "pilot"])
        for row in baseline["results"]:
            if not row["ok"]:
                self.failure(row, row["phase"])
        self.assertEqual(needs.batch(jobs, analyzer, jobs=2), baseline)
        cmd = [*COMMAND, "--jobs", "8", "--json", "--analyzer", analyzer]
        for name, path in jobs:
            cmd.extend(["--check", name, path])
        result = subprocess.run(cmd, capture_output=True, timeout=60)
        self.assertEqual((result.returncode, result.stderr), (1, b""))
        self.assertEqual(result.stdout, (json.dumps(baseline, indent=2) + "\n").encode())

    def test_group_validation_before_dispatch_and_exact_input_budget(self):
        session = needs.EditSession()
        with patch.object(needs, "parser_binary") as build:
            for sources in ({}, {0: "x"}, {i: "x" for i in range(edit.GROUP_LIMIT + 1)},
                            {0: "--" + "é" * ((edit.LIMIT - 2)//2), 2: "x"}):
                self.assertEqual(needs._group_trees(sources, session), {})
            build.assert_not_called()
        sources = {9: "--" + "é" * ((edit.LIMIT - 4)//2), 2: "--"}
        for preview in (False, True):
            roots = needs._group_trees(sources, session, preview=preview)
            self.assertEqual(list(roots), [9, 2])
            self.assertIsNot(roots[9], roots[2])
            self.assertEqual([node.children for node in roots.values()], [[], []])

    def test_bad_helper_packets_cannot_mix_neighboring_reports(self):
        session = needs.EditSession()
        binary = session.binary
        items = {0: api.starter("sim"), 2: api.starter("stage")}
        line = b'["root",1,1,""]\n'
        for status, response, err in ((1, line * 2, b""), (0, line * 2, b"warning"),
                                      (0, line, b""), (0, line * 3, b""),
                                      (0, line + line.rstrip(), b""),
                                      (0, line + b'{"kind":"root"}\n', b""),
                                      (0, line + b'["not_root",1,1,""]\n', b""),
                                      (0, line + b'["root",1,1,"",["global",1,1,[]]]\n', b""),
                                      (0, line + b'["root",1,1,"",["global",true,1,"x"]]\n', b""),
                                      (0, line + b" " * edit.LIMIT + line, b""),
                                      (0, line + b"{bad json}\n", b"")):
            failed = subprocess.CompletedProcess([binary], status, response, err)
            with self.subTest(size=len(response)), patch.object(subprocess, "run", return_value=failed):
                self.assertEqual(needs._group_trees(items, session), {})
        for exc in (OSError("missing helper"), subprocess.TimeoutExpired("helper", 5)):
            with patch.object(subprocess, "run", side_effect=exc):
                self.assertEqual(needs._group_trees(items, session), {})

    def test_malformed_operands_and_markers_discard_the_whole_group(self):
        session = needs.EditSession()
        binary = session.binary
        # Real nodes with all fixed operand counts must stay on the grouped path.
        items = {
            0: "local x = f()\nif not x then x = -2 end\nt[k] = if x == nil then a.b else x / 2\nt:m((x :: number))",
            1: "local val = if t[key] ~= nil then false else true\nlocal function put() t.field = 'ok' end\nput()",
        }
        for preview in (False, True):
            self.assertEqual(list(needs._group_trees(items, session, preview=preview)), [0, 1])

        leaf = ["global", 1, 1, "x"]
        for node in (["call", 1, 1, ""], ["statement", 1, 1, ""], ["initializer", 1, 1, "", ["end", 1, 2]],
                     ["field", 1, 1, "x"], ["group", 1, 1, "", leaf, leaf], ["write", 1, 1, ""],
                     ["index", 1, 1, "", leaf], ["choice", 1, 1, "", leaf, leaf], [*leaf, leaf],
                     [*leaf, ["binding", 0, 0, []]], [*leaf, ["condition"]], [*leaf, ["end", 1, False]]):
            packet = b'["root",1,1,""]\n' + json.dumps(["root", 1, 1, "", node]).encode() + b"\n"
            result = subprocess.CompletedProcess([binary], 0, packet, b"")
            with self.subTest(node=node), patch.object(subprocess, "run", return_value=result):
                self.assertEqual(needs._group_trees(items, session), {})

    def test_missing_callee_replays_both_snapshots_in_preview_and_strict_checks(self):
        run = subprocess.run

        def bad_group(command, **kwargs):
            if command[-1] in ("--batch-edit", "--batch-preview"):
                packet = b'["root",1,1,""]\n["root",1,1,"",["call",1,1,""]]\n'
                return subprocess.CompletedProcess(command, 0, packet, b"")
            return run(command, **kwargs)

        for analyzer in (None, "trusted"):
            jobs = [("sim", self.sim), ("stage", self.stage)] if analyzer else [(None, self.sim), (None, self.stage)]
            with self.subTest(analyzer=analyzer), patch.object(edit, "clean_indices", return_value={0, 1}):
                expected = needs.batch(jobs, analyzer)
                self.assertTrue(expected["ok"])
                with patch.object(subprocess, "run", side_effect=bad_group), \
                        patch.object(needs, "parse", wraps=needs.parse) as parse, \
                        patch.object(edit, "read_source", wraps=edit.read_source) as read:
                    self.assertEqual(needs.batch(jobs, analyzer), expected)
                self.assertEqual((read.call_count, parse.call_count), (2, 2))

    def test_retry_exact_snapshot_after_late_rejection_in_both_modes(self):
        one, two = api.starter("sim"), api.starter("stage")
        sources = [one, one + "\nlocal x = (", two, one]
        strict = [("sim", self.sim), ("sim", self.sim), ("stage", self.stage), ("sim", self.sim)]
        for analyzer in ("trusted", None):
            jobs = strict if analyzer else [(None, p) for _, p in strict]
            with patch.object(edit, "read_source", side_effect=sources) as read, \
                    patch.object(edit, "clean_indices", return_value={0, 1, 2}), \
                    patch.object(needs, "parse", wraps=needs.parse) as parse:
                rows = needs.batch(jobs, analyzer)["results"]
            self.assertEqual(read.call_count, len(jobs))
            self.assertEqual([p.args[0] for p in parse.call_args_list],
                             [s.rstrip("\n") for s in sources] if analyzer else sources)
            self.assertEqual(rows[0], rows[3])
            self.assertTrue(rows[2]["ok"])
            self.failure(rows[1], "pilot" if analyzer else "grants")
            self.assertIn("syntax", rows[1]["diagnostics"][0]["message"])

    def test_mixed_reference_warmup_rechecks_bytes_and_keeps_errors_in_place(self):
        clean = {name: api.starter(name).rstrip("\n") for name in ("sim", "stage")}
        a, b = clean.values()
        changed = a.replace("ev.phase == 1", "ev.phase == 2")
        jobs = [("sim", self.sim), ("stage", self.stage), ("sim", self.sim), ("sim", self.sim)]
        expected = [a, b, changed, ValueError("invalid published example")]
        session = needs.EditSession()
        with patch.object(edit, "read_source", side_effect=[a + " ", b + " ", a + " ", a]), \
                patch.object(session, "published", side_effect=expected) as get, \
                patch.object(edit, "clean_indices", return_value={0, 1, 2}), \
                patch.object(needs, "parse", wraps=needs.parse) as parse, \
                patch.object(needs, "_group_trees", wraps=needs._group_trees) as group:
            rows = needs._check_group(jobs, "trusted", session)
        self.assertEqual([row["ok"] for row in rows], [True, True, True, False], rows)
        self.failure(rows[3], "pilot")
        self.assertEqual(rows[3]["diagnostics"][0]["message"], "invalid published example")
        self.assertEqual(get.call_count, 4)
        self.assertEqual(group.call_count, 2)
        self.assertEqual(group.call_args_list[-1].args[0], {"sim": changed, "stage": b})
        self.assertEqual([call.args[0] for call in parse.call_args_list], [a, changed])
        self.assertEqual({name: row[0] for name, row in session._references.items()},
                         {"sim": changed, "stage": b})

    def test_repeated_references_reparse_edits_but_only_one_unchanged_reference(self):
        original = api.starter("surge").rstrip("\n")
        session = needs.EditSession()
        jobs = [self.write(str(i), original.replace("max_hits = 8", "max_hits = " + str(n)))
                for i, n in enumerate((9, 100, 10, 9))]
        with patch.object(needs, "parse", wraps=needs.parse) as parse, patch.object(edit, "analyze") as strict:
            rows = [needs.check_example("surge", p, "unused", session=session) for p in jobs]
            self.assertEqual([row["ok"] for row in rows], [True, False, True, True], rows)
            self.failure(rows[1], "pilot")
            self.assertEqual(strict.call_count, 3)
            inputs = [call.args[0] for call in parse.call_args_list]
            self.assertEqual(len(inputs), 5)
            self.assertEqual(inputs.count(original), 1)
            self.assertEqual(inputs.count(original.replace("max_hits = 8", "max_hits = 9")), 2)
            first = session.reference("surge", original)
            self.assertEqual(parse.call_count, 5)
            changed = original.replace("max_hits = 8", "max_hits = 9")
            second = session.reference("surge", changed)
            self.assertIsNot(first, second)
            with self.assertRaisesRegex(ValueError, "syntax"):
                session.reference("surge", "if then")
            self.assertIs(session.reference("surge", changed), second)
            self.assertIsNot(session.reference("surge", original), first)
            self.assertEqual(len(session._references), 1)
            self.assertEqual(parse.call_count, 8)

    def test_first_middle_and_last_failures_keep_order_and_release_no_masks(self):
        bad = self.write("bad", "--!strict\n--@sim\nCombat.damage()\nlocal hidden = Combat\n")
        missing = self.folder / "missing"
        paths = [missing, self.sim, bad, self.stage, self.sim, bad]
        command = [*COMMAND, "--preview-many", *paths]
        process = subprocess.run([*command, "--json"], capture_output=True)
        self.assertEqual((process.returncode, process.stderr), (1, b""))
        report = json.loads(process.stdout)
        self.assertFalse(report["ok"])
        results = report["results"]
        self.assertEqual([r["source"] for r in results], list(map(str, paths)))
        self.assertEqual([r["ok"] for r in results], [False, True, False, True, True, False])
        self.assertEqual(results[1], results[4])
        self.assertEqual(results[2], results[5])
        self.failure(results[0], "input")
        for index in (2, 5):
            self.failure(results[index], "grants")
            self.assertEqual(results[index]["mode"], "sim")
            item = results[index]["diagnostics"][0]
            self.assertEqual((item["source"], item["line"], item["column"]), (str(bad), 4, 16))
        plain = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        self.assertEqual(plain.returncode, 1)
        offsets = [plain.stdout.index(f"[{i}/6] {path}") for i, path in enumerate(paths, 1)]
        self.assertEqual(offsets, sorted(offsets))
        self.assertEqual(plain.stdout.count("Namespace mask"), 3)
        self.assertIn(f"{bad}:4:16:", plain.stdout)

    def test_checks_do_not_share_modes_source_snapshots_or_strict_failures(self):
        bad = self.write("bad", api.starter("stage").replace("hp =", '--[[é]] hp_foo = 9, hp ='))
        jobs = [("stage", self.sim), ("sim", self.sim), ("stage", bad), ("sim", self.sim), ("stage", self.stage)]
        with patch.object(edit, "analyze", side_effect=[ValueError(f"{self.sim}:5:13: first\ncontinued"), None, None]) as analyze, \
                patch.object(edit, "read_source", wraps=edit.read_source) as read, \
                patch.object(needs, "parser_binary", wraps=needs.parser_binary) as binary, \
                patch.object(api, "inventory", wraps=api.inventory) as inventory:
            result = needs.batch(jobs, analyzer="trusted")
        self.assertFalse(result["ok"])
        self.assertEqual(read.call_count, len(jobs))
        self.assertEqual(analyze.call_count, 3)
        binary.assert_called_once()
        inventory.assert_called_once()
        wrong, failed, shape, checked, stage = result["results"]
        self.failure(wrong, "input")
        self.assertEqual((wrong["mode"], wrong["diagnostics"][0]["line"]), ("stage", 2))
        self.failure(failed, "strict")
        self.assertEqual(failed["diagnostics"][0]["message"], "first\ncontinued")
        self.failure(shape, "pilot")
        self.assertEqual(shape["diagnostics"][0]["column"], 14)
        self.assertTrue(checked["ok"])
        self.assertTrue(stage["ok"])

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_strict_cli_preserves_single_context_results_and_late_failure(self):
        analyzer = os.environ["LUAU_ANALYZER"]
        bad = self.write("bad", api.starter("sim").replace("ev.health", "ev.heath"))
        jobs = [("stage", self.stage), ("sim", self.sim), ("stage", self.stage), ("sim", bad)]
        command = [*COMMAND, "--analyzer", analyzer, "--json"]
        for name, path in jobs:
            command.extend(["--check", name, path])
        process = subprocess.run(command, capture_output=True)
        self.assertEqual((process.returncode, process.stderr), (1, b""))
        report = json.loads(process.stdout)
        self.assertFalse(report["ok"])
        self.assertEqual(report["results"], [needs.check_example(name, path, analyzer) for name, path in jobs])
        self.failure(report["results"][-1], "strict")
        self.assertEqual(report["results"][-1]["diagnostics"][0]["line"], 5)


if __name__ == "__main__":
    unittest.main()
