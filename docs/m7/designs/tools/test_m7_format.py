"""Controls for the normalized B1–B8 review. No external formatter required."""
from contextlib import redirect_stdout
from hashlib import sha256
from io import StringIO
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_format as fmt
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_format as fmt


class FormattedExamples(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.source = fmt.bench.m7_api.D35.read_bytes().decode()
        cls.report = fmt.review(cls.source)

    def test_capture_offline_and_threshold(self):
        with patch.object(subprocess, "run", side_effect=AssertionError), redirect_stdout(StringIO()) as result:
            fmt.main(["--json"])
        self.assertEqual(json.loads(result.getvalue()), self.report)
        self.assertFalse(self.report["reproduced"])
        self.assertEqual(self.report["totals"], dict(
            intent=79, loc=116, min_intent=80, within_152=True,
            at_least_68_4_percent=False, without_wiring_or_test_only=63))
        tasks = self.report["tasks"]
        self.assertEqual([t["id"] for t in tasks], [f"B{i}" for i in range(1, 9)])
        self.assertEqual([(t["intent"], t["loc"]) for t in tasks],
                         [(7, 13), (10, 12), (12, 19), (3, 4), (6, 7), (9, 23), (16, 20), (16, 18)])
        self.assertEqual([t["lines"][0]["line"] for t in tasks[3:6]], [3, 7, 15])
        self.assertEqual(len({t["normalized_sha256"] for t in tasks}), 6)

    def test_paired_sample_keeps_setup_checks_and_all_other_lines(self):
        short = self.report["short"]
        self.assertEqual(short["totals"], dict(
            intent=71, loc=90, min_intent=62, within_152=True,
            at_least_68_4_percent=True, without_wiring_or_test_only=55))
        tasks = short["tasks"]
        self.assertEqual([t["id"] for t in tasks], [f"B{i}" for i in range(1, 9)])
        for old, new in zip(self.report["tasks"], tasks):
            for key in ("title", "setup", "required_check", "guard"):
                self.assertEqual(old[key], new[key])
            if old["id"] not in ("B1", "B6"):
                self.assertEqual(old["lines"], new["lines"])
                self.assertEqual(old["block_sha256"], new["block_sha256"])
        self.assertEqual(len({t["input_sha256"] for t in tasks[3:6]}), 1)
        self.assertEqual(len({t["normalized_sha256"] for t in tasks}), 6)
        for task, name, marks in ((tasks[0], "knell_atomic.luau", "DBP-BBDD-"), (tasks[5], "consent.luau", "D")):
            data = (fmt.bench.m7_api.PILOT / name).read_bytes()
            self.assertEqual(task["source"], "designs/luau/" + name)
            self.assertEqual(task["block_sha256"], sha256(data).hexdigest())
            self.assertEqual([r["text"] for r in task["lines"]], data.decode().splitlines()[2:])
            self.assertEqual("".join(r["kind"] for r in task["lines"]), marks)
        self.assertEqual(tasks[5]["lines"], [
            dict(line=15, kind="D", text='Stage.ui.bind_consent_prompt("hierarchical_mandate")')])
        with redirect_stdout(StringIO()) as output:
            fmt.main(["--lines"])
        text = output.getvalue()
        for value in ("79/116", "71/90", "63/116", "55/90", "knell_atomic.luau", "consent.luau",
                      "15 D  Stage.ui.bind_consent_prompt", self.report["status"]):
            self.assertIn(value, text)
        self.assertEqual(text.count(tasks[5]["required_check"]), 2)
        self.assertEqual(text.count(tasks[0]["guard"]), 2)
        self.assertEqual(text.count(tasks[5]["guard"]), 2)

    def test_marks_have_independent_witnesses(self):
        _, index = fmt.bench.m7_api.inventory()
        for task in self.report["tasks"] + self.report["short"]["tasks"]:
            for row in task["lines"]:
                text = row["text"].strip()
                with self.subTest(line=text):
                    if re.match(r"^(end|[}]|local function |if |return$)", text):
                        expected = "-"
                    elif text == "return ev.phase == 1 and ev.health > 0":
                        expected = "P"
                    elif re.match(r"^(?:\{ )?[\w.]+ \+?= ", text):
                        expected = "T" if task["id"] == "B8" else "F"
                    else:
                        calls = re.findall(r"(\b[A-Z]\w*(?:\.\w+)+|\btx?:\w+|:\w+)\(", text)
                        self.assertTrue(calls)
                        names = [index[c.lower()]["canonical_member"] for c in calls]
                        if all(n.startswith(("Test.", "t:")) for n in names):
                            expected = "T"
                        elif all(n in (":atomic", ":run", ":where", ":each", "Tx.run") for n in names):
                            expected = "B"
                        else:
                            expected = "D"
                    self.assertEqual(row["kind"], expected)

    def test_source_directives_config_and_marks_are_pinned(self):
        for body in ("-- stylua: ignore\n", "--[[ stylua: ignore start ]]\n", "local x = 0 -- stylua: ignore\n"):
            with self.assertRaises(ValueError):
                fmt.check_body("--!strict\n--@sim\n" + body)
        for bad in ("--@sim\n-- stylua: ignore", "--@stage", "--@sim\r", "--@sim\n"):
            with self.assertRaisesRegex(ValueError, "B1"):
                fmt.review(self.source.replace("--@sim", bad))
        with tempfile.TemporaryDirectory() as work:
            for key, old, new in (("CONFIG", b"100", b"120"), ("CAPTURE", b"B1 -", b"B1 D"),
                                  ("CAPTURE", b"ev.phase", b"ev.health"),
                                  ("SHORT_CAPTURE", b"B1 B", b"B1 D"),
                                  ("SHORT_CAPTURE", b"B6 D", b"B6 B"),
                                  ("ATOMIC", b":atomic()", b""),
                                  ("CONSENT", b"--@stage", b"--@sim"),
                                  ("CONSENT", b"hierarchical_mandate", b"other"),
                                  ("CONSENT", b"\n", b"\r\n")):
                path = getattr(fmt, key)
                changed = Path(work) / path.name
                changed.write_bytes(path.read_bytes().replace(old, new, 1))
                with patch.object(fmt, key, changed), self.assertRaisesRegex(ValueError, path.name):
                    fmt.review(self.source)

    def samples(self):
        rows = (fmt.CAPTURE.read_text() + fmt.SHORT_CAPTURE.read_text()).splitlines()
        captures = {}
        for row in rows:
            if row.startswith("@ "):
                _, digest, normalized = row.split()
                captures[digest] = bytearray()
            else:
                captures[digest].extend((row[5:] + "\n").encode())
        api = fmt.bench.m7_api
        originals = {sha256(b.encode()).hexdigest(): b.encode() for b in api.luau_blocks(api.D35)}
        stage = api.receipt_example(api.luau_blocks(api.D35)).encode()
        prefix = stage[:stage.index(b"Stage.events.tick_receipts")]
        prompt = (api.PILOT / "consent.luau").read_bytes().split(b"\n", 2)[2]
        for data in ((api.PILOT / "knell_atomic.luau").read_bytes(), prefix + prompt):
            originals[sha256(data).hexdigest()] = data
        return captures, originals

    def test_both_passes_verify_every_complete_body(self):
        captures, originals = self.samples()
        responses = [b"stylua 2.6.0\n"] + [bytes(b) for b in captures.values() for _ in range(2)]
        with patch.object(fmt, "invoke", side_effect=responses) as run:
            report = fmt.review(self.source, sys.executable, separate=True)
        self.assertEqual(report, dict(self.report, reproduced=True))
        self.assertEqual(run.call_count, 17)
        binary = Path(sys.executable).resolve()
        self.assertEqual(run.call_args_list[0].args, ([binary, "--version"],))
        private = run.call_args_list[1].args[0][2]
        self.assertNotEqual(private, fmt.CONFIG)
        self.assertFalse(private.exists())
        cmd = [binary, "--config-path", private, "--no-editorconfig", "--verify", "-"]
        for i, (digest, body) in enumerate(captures.items()):
            self.assertEqual(run.call_args_list[2*i+1].args, (cmd, originals[digest]))
            self.assertEqual(run.call_args_list[2*i+2].args, (cmd, bytes(body)))

    def test_grouped_verification_checks_all_captures_and_reuses_only_the_checked_snapshot(self):
        captures, originals = self.samples()
        binary = Path(sys.executable).resolve()
        for failure in (None, "differs", "idempotent", "config"):
            visits = []

            def run(cmd, *, cwd, input, capture_output, timeout):
                visits.append(cwd)
                self.assertEqual((input, capture_output, timeout), (b"", True, 30))
                self.assertEqual(cmd[:5], [binary, "--config-path", "authoring.toml", "--no-editorconfig", "--verify"])
                self.assertEqual((cwd / "authoring.toml").read_bytes(), fmt.CONFIG.read_bytes())
                self.assertEqual(set(cmd[-8:]), {p.name for p in cwd.glob("*.luau")})
                for name, (digest, target) in zip(cmd[-8:], captures.items()):
                    path = cwd / name
                    self.assertEqual(path.read_bytes(), originals[digest] if len(visits) == 1 else target)
                    path.write_bytes(target)
                if (len(visits) == 1 and failure == "differs") or (len(visits) == 2 and failure == "idempotent"):
                    (cwd / cmd[-1]).write_bytes(b"changed")
                if failure == "config":
                    (cwd / "authoring.toml").write_bytes(b"changed")
                return subprocess.CompletedProcess([], 0, b"", self.log(cmd[-8:]))

            with patch.object(fmt, "invoke", return_value=b"stylua 2.6.0\n"), \
                    patch.object(subprocess, "run", side_effect=run):
                if failure:
                    with self.assertRaisesRegex(ValueError, "authoring.toml" if failure == "config" else failure):
                        fmt.review(self.source, binary)
                else:
                    self.assertEqual(fmt.review(self.source, binary), dict(self.report, reproduced=True))
                    self.assertEqual(len(visits), 2)
            self.assertEqual(len(set(visits)), 1)
            self.assertFalse(visits[0].exists())

    @staticmethod
    def log(names):
        options = ("debug: resolved options: Opt {\n    verify: true,\n    no_editorconfig: true,\n"
                   "    respect_ignores: false,\n}\n"
                   "debug: config: explicit config path provided at authoring.toml\n"
                   "debug: creating a pool with 4 threads\n")
        return (options + "".join(f"debug: formatted {name} in 30.5µs\n" for name in reversed(names))).encode()

    def test_verification_requires_a_distinct_success_per_argument(self):
        names = ["s0.luau", "s1.luau"]
        ok = self.log(names)
        for status, out, err in ((1, b"", ok), (0, b"extra", ok), (0, b"", b""),
                                 (0, b"", ok.replace(b"verify: true", b"verify: false")),
                                 (0, b"", ok.replace(b"s0", b"s1")), (0, b"", self.log(names[:1])),
                                 (0, b"", ok.replace(b"s0", b"s2")), (0, b"", ok + b"warn: skipped\n")):
            result = subprocess.CompletedProcess([], status, out, err)
            with patch.object(subprocess, "run", return_value=result), self.assertRaises(ValueError):
                fmt._group_pass(Path("."), [], names)
        with self.assertRaisesRegex(ValueError, "requires --stylua"):
            fmt.review(self.source, separate=True)

    def test_reproduction_rejects_version_warnings_errors_instability_and_stale_output(self):
        ok = b"stylua 2.6.0\n"
        for responses, reason in [([b"stylua 2.5.2\n"], "Expected"),
                                  ([ok, b"a", b"b"], "idempotent"),
                                  ([ok, b"a", b"a"], "differs")]:
            with patch.object(fmt, "invoke", side_effect=responses), self.assertRaisesRegex(ValueError, reason):
                fmt.review(self.source, sys.executable, separate=True)
        for status, stderr in ((1, b""), (0, b"warning")):
            bad = subprocess.CompletedProcess([], status, ok, stderr)
            with patch.object(subprocess, "run", return_value=bad), self.assertRaisesRegex(ValueError, "failed"):
                fmt.review(self.source, sys.executable)


if __name__ == "__main__":
    unittest.main()
