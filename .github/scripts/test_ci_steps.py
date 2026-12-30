"""Every App tests step in ci.yml names a test target the producer builds and tests that exist (M6 Z3).

`app_tests_bundle.py run` fails a run that matches no test, but only on the runner, after an hour's build: this
reads the workflow and the test sources and fails at once on a target or a name that isn't there, a renamed test
among them. Each step's command is read as the shell runs it, with the job's `env:` names put in; a name still
holding a shell expansion (the exit day's tier) must match some test with the expansion as any text.
"""

from fnmatch import fnmatchcase
from pathlib import Path
import re
import shlex
import subprocess
import unittest

import flash_lanes

ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = ROOT / ".github/workflows/ci.yml"
# Where Cargo finds an integration test target of each package the lanes run.
TEST_DIRS = ("apps/*/tests", "crates/*/tests", "game/*/tests", "tools/*/tests")
# libtest's options that take a value.
VALUED = {"--skip", "--format", "--color", "--logfile", "--test-threads", "--shuffle-seed", "-Z"}


def commands(text: str) -> list[str]:
    """Each command of each step's `run:`, as the shell takes it: a folded block (`>-`) one command, a literal one's
    lines one each but where a line ends with a backslash."""
    lines = text.splitlines()
    found = []
    index = 0
    while index < len(lines):
        match = re.match(r"^(\s*)(?:- )?run: ?(.*)$", lines[index])
        index += 1
        if not match:
            continue
        style = match.group(2).strip()
        if style not in (">-", ">", "|", "|-"):
            found.append(style)
            continue
        block = []
        indent = None
        while index < len(lines):
            line = lines[index]
            if line.strip() and indent is None:
                indent = len(line) - len(line.lstrip())
            if line.strip() and len(line) - len(line.lstrip()) < (indent or 0):
                break
            block.append(line.strip())
            index += 1
        if style.startswith(">"):
            found.append(" ".join(line for line in block if line))
        else:
            joined = "\n".join(block).replace("\\\n", " ")
            found.extend(line for line in joined.splitlines() if line.strip())
    return found


def environment(text: str) -> dict[str, str]:
    """Every `NAME: value` an `env:` block sets to a plain word: the test names the steps use."""
    return dict(re.findall(r"^\s+([A-Z][A-Z0-9_]*): ([a-z0-9_]+)\s*$", text, re.M))


def job_body(text: str, name: str) -> str:
    """A job's fields up to the next job or comment at its indentation."""
    match = re.search(rf"^  {re.escape(name)}:\n((?:(?:    .*)?\n)*)", text, re.M)
    return match[1] if match else ""


def scheduled_steps(text: str) -> str:
    """Check each App tests lane guard and expand the tier substitution in the steps it selects."""
    job = job_body(text, "app-tests")
    if not job:
        return text
    header, *steps = re.split(r"(?=^      - )", job, flags=re.M)
    matrix = re.search(r"\blane: \[([^]]+)\]", header)
    lanes = re.findall(r"[\w-]+", matrix[1]) if matrix else []
    expanded = [header]
    for step in steps:
        guard = re.search(r"^ +(?:- )?if: (.*matrix\.lane.*)$", step, re.M)
        if not guard:
            expanded.append(step)
            continue
        literal = re.search(r"""matrix\.lane\s*==\s*['"]([^'"]+)['"]""", guard[1])
        prefix = re.search(r"""startsWith\(matrix\.lane,\s*['"]([^'"]+)['"]\)""", guard[1])
        selected = [lane for lane in lanes if (literal and lane == literal[1])
                    or (prefix and lane.startswith(prefix[1]))]
        if not selected:
            raise ValueError(f"App tests: no matching matrix lane for {guard[1]}")
        if "${tier//-/_}" not in step:
            expanded.append(step)
            continue
        if not prefix or 'tier="${LANE#' + prefix[1] + '}"' not in step:
            raise ValueError(f"App tests: tier prefix differs from {guard[1]}")
        for lane in selected:
            tier = lane.removeprefix(prefix[1]).replace("-", "_")
            expanded.append(step.replace("${tier//-/_}", tier))
    return text.replace(job, "".join(expanded), 1)


def runs(text: str) -> list[tuple[str, list[str]]]:
    """Each `app_tests_bundle.py run <target> -- <arguments>`, with the environment's names put in, and the flash
    lanes' filters (`flash_lanes.py`), which their step passes through `$FLASH_FILTER`."""
    env = environment(text)
    found = []
    for command in commands(scheduled_steps(text)):
        match = re.search(r"app_tests_bundle\.py run (\w+)(?: --)?(.*)$", command)
        if not match:
            continue
        rest = match.group(2)
        for name, value in env.items():
            rest = rest.replace("${" + name + "}", value).replace("$" + name, value)
        if "$FLASH_FILTER" in rest:
            for lane in flash_lanes.LANES:
                if lane["test"] == match.group(1):
                    found.append((match.group(1), rest.replace("$FLASH_FILTER", lane["filter"]).split()))
            continue
        found.append((match.group(1), shlex.split(rest)))
    return found


def names(arguments: list[str]) -> list[str]:
    """The test names among libtest's arguments: its filters and what it skips."""
    named, after = [], None
    for argument in arguments:
        if after is not None:
            if after == "--skip":
                named.append(argument)
            after = None
        elif argument in VALUED:
            after = argument
        elif not argument.startswith("-"):
            named.append(argument)
    return named


# Ignore comments and literals so quoted braces and example tests cannot
# open or close a namespace. Keep each attribute with its following item.
RUST = re.compile(
    r"""'["{}]'|"""
    r'//[^\n]*|/\*.*?\*/|\b(?:br|r)(?P<hashes>#{0,255})".*?"(?P=hashes)|"(?:\\.|[^"\\])*"'
    r"""|(?P<attribute>#\[(?:[^\]"]|"(?:\\.|[^"\\])*")*\])"""
    r"|\bmod\s+(?P<module>\w+)\s*\{|[{}]|\bfn\s+(?P<function>\$?\w+)", re.S,
)


def module_base(path: Path) -> list[str]:
    """Rust's normal module layout below a crate or integration-test root."""
    if path.name in ("lib.rs", "main.rs"):
        return []
    for directory in path.parents:
        if directory.name in ("src", "tests", "bin", "benches", "examples"):
            parts = list(path.relative_to(directory).with_suffix("").parts)
            if directory.name != "src":
                if len(parts) == 1:
                    return []
                if (directory / parts[0] / "main.rs").is_file():
                    parts = parts[1:]
            if parts and parts[-1] == "mod":
                parts.pop()
            return parts
    return []


def rust_functions(path: Path, code: str):
    """Yield a function's libtest name and its attributes, including inline modules."""
    base = module_base(path)
    stack, attributes = [], []
    for token in RUST.finditer(code):
        if token["attribute"]:
            attributes.append((token.start(), token["attribute"]))
            continue
        if attributes and not token["function"] and (token["module"] or token[0] in ("{", "}")):
            yield None, attributes
        if token["function"]:
            full = [*base, *(part for part in stack if part), token["function"]]
            yield "::".join(full), attributes
        elif token["module"] or token[0] == "{":
            stack.append(token["module"])
        elif token[0] == "}" and stack:
            stack.pop()
        else:
            continue
        attributes = []
    if attributes:
        yield None, attributes


def sources(target: str) -> list[Path]:
    """The integration test `target`'s sources: its file and, beside it, its folder's modules."""
    files = []
    for pattern in TEST_DIRS:
        for directory in ROOT.glob(pattern):
            root = directory / f"{target}.rs"
            if root.is_file():
                files.append(root)
                for module in re.findall(r"^\s*(?:pub\s+)?mod\s+(\w+)\s*;", root.read_text(), re.M):
                    files.extend(sorted((directory / module).rglob("*.rs")))
            elif (directory / target / "main.rs").is_file():
                files.extend(sorted((directory / target).rglob("*.rs")))
    return files


class CiStepsTests(unittest.TestCase):
    def test_the_reader_finds_folded_literal_and_continued_commands(self):
        text = (
            "env:\n  A_TEST: the_a_test\nsteps:\n"
            "  - name: one\n    run: python3 .github/scripts/app_tests_bundle.py run t -- --exact x\n"
            "  - name: two\n    run: >-\n      python3 .github/scripts/app_tests_bundle.py run u -- --exact\n"
            "      y z\n"
            "  - name: three\n    run: |\n      python3 .github/scripts/app_tests_bundle.py run v -- --skip \"$A_TEST\" \\\n"
            "        --exact w\n      python3 .github/scripts/app_tests_bundle.py run v -- --ignored\n"
        )
        self.assertEqual(
            runs(text),
            [("t", ["--exact", "x"]), ("u", ["--exact", "y", "z"]), ("v", ["--skip", "the_a_test", "--exact", "w"]),
             ("v", ["--ignored"])],
        )
        self.assertEqual(names(["--ignored", "--test-threads=1", "--skip", "a", "--exact", "b"]), ["a", "b"])

    def test_the_exit_days_tier_is_each_lanes(self):
        text = (
            "  app-tests:\n        lane: [walk-desktop-low, exit-day-desktop-high, exit-day-mobile-low]\n"
            "      - name: day\n        if: startsWith(matrix.lane, 'exit-day-')\n"
            '        run: |\n          tier="${LANE#exit-day-}"\n'
            "          python3 .github/scripts/app_tests_bundle.py run replays -- --exact \"d_on_${tier//-/_}\"\n"
        )
        self.assertEqual(
            runs(text), [("replays", ["--exact", "d_on_desktop_high"]), ("replays", ["--exact", "d_on_mobile_low"])]
        )

    def test_unreachable_lane_guards_fail(self):
        text = WORKFLOW.read_text()
        for guard in ("if: matrix.lane == 'the-rest'", "startsWith(matrix.lane, 'nature-')"):
            with self.assertRaisesRegex(ValueError, "never-scheduled"):
                runs(text.replace(guard, guard.replace("'", "'never-scheduled-", 1), 1))

        with self.assertRaisesRegex(ValueError, "tier prefix"):
            runs(text.replace("startsWith(matrix.lane, 'nature-')", "startsWith(matrix.lane, 'exit-day-')"))

    def test_both_nature_walks_run_once_per_tier(self):
        text = WORKFLOW.read_text()
        selectors = [names(args) for target, args in runs(text) if target == "replays" and "--exact" in args]
        for walk in ("EVERY_FEATURE_WALK", "EXIT_RUNS_DAY"):
            for tier in ("desktop_high", "mobile_low"):
                self.assertEqual(selectors.count([f"{environment(text)[walk]}_on_{tier}"]), 1)

    def test_a_push_never_cancels_a_waiting_nightly(self):
        # GitHub keeps one waiting run a concurrency group: a newer one cancels it, whatever `cancel-in-progress` says.
        group = re.search(r"^concurrency:\n(?: +#.*\n)*  group: (.+)$", WORKFLOW.read_text(), re.M).group(1)

        def named(event, ref):
            filled = group.replace("${{ github.event_name }}", event).replace("${{ github.ref }}", ref)
            self.assertNotIn("${{", filled, "this test reads the event and the ref alone")
            return filled

        main = "refs/heads/main"
        self.assertEqual(len({named(event, main) for event in ("push", "schedule", "workflow_dispatch")}), 3)
        self.assertNotEqual(named("pull_request", "refs/pull/1/merge"), named("pull_request", "refs/pull/2/merge"))

    def test_each_app_bundle_carries_just_its_lanes_targets(self):
        text = WORKFLOW.read_text()
        built = {"shared": set(), "rest": set()}
        archives = {}
        log = None
        for line in commands(job_body(text, "app-tests-build")):
            if line.startswith("messages="):
                log = Path(shlex.split(line)[0]).stem
            elif line.startswith("tests "):
                built[log].update(re.findall(r"--test (\w+)", line))
            elif "app_tests_bundle.py create" in line:
                args = shlex.split(line)
                folder = Path(args[args.index("--archive") + 1]).parent.name
                archives[folder] = args[args.index("--messages") + 1:]
        self.assertEqual(archives, {name: [f"$RUNNER_TEMP/{name}.jsonl"] for name in built})

        needed = {"shared": {target for target, _ in runs(job_body(text, "app-tests-flashes"))}, "rest": set()}
        for step in re.split(r"^      - ", job_body(text, "app-tests"), flags=re.M):
            group = "rest" if "matrix.lane == 'the-rest'" in step else "shared"
            needed[group].update(target for target, _ in runs(step))
        self.assertEqual(built, needed)
        self.assertFalse(built["shared"] & built["rest"])

    def test_app_lanes_download_their_own_bundles(self):
        text = WORKFLOW.read_text()
        steps = re.split(r"^      - ", job_body(text, "app-tests-build"), flags=re.M)
        uploads = [dict(re.findall(r"^          (name|path): (.+)$", step, re.M))
                   for step in steps if "uses: actions/upload-artifact@" in step]
        self.assertCountEqual(uploads, [
            {"name": f"app-test-inputs-{group}", "path": "${{ runner.temp }}/" + group + "/app-tests.tar.gz"}
            for group in ("rest", "shared")
        ])
        matrix = "${{ matrix.lane != 'the-rest' && 'app-test-inputs-shared' || 'app-test-inputs-rest' }}"
        for job, expected in (("app-tests", matrix), ("app-tests-flashes", "app-test-inputs-shared")):
            steps = re.split(r"^      - ", job_body(text, job), flags=re.M)
            downloads = [step for step in steps if "uses: actions/download-artifact@" in step
                         and "/app-tests-download" in step]
            self.assertEqual(len(downloads), 1, job)
            self.assertEqual(re.findall(r"^          name: (.+)$", downloads[0], re.M), [expected], job)

    def test_what_a_later_job_downloads_is_kept_a_week(self):
        kept = {}
        for path in WORKFLOW.parent.glob("*.yml"):
            text = path.read_text()
            steps = re.split(r"^      - ", text, flags=re.M)
            # By name or by pattern, or through the `golden-capture` action's `artifact`.
            reads = [name for step in steps if "download-artifact@" in step or "golden-capture" in step
                     for name in re.findall(r"^          (?:name|pattern|artifact): (.+)$", step, re.M)]
            for step in steps:
                if "upload-artifact@" in step and (days := re.search(r"retention-days: (.+)$", step, re.M)):
                    name = re.search(r"^          name: (.+)$", step, re.M)[1]
                    if any(name in read or fnmatchcase(name, read) for read in reads):
                        # The workflow's own variable, which may choose between numbers: the least of them.
                        named = re.fullmatch(r"\$\{\{ env\.(\w+) \}\}", days[1])
                        value = re.search(rf"^  {named[1]}: (.+)$", text, re.M)[1] if named else days[1]
                        kept[name] = min(map(int, re.findall(r"\b\d+\b", value)))
        self.assertLessEqual({"cooked-mobile-metal", "package-linux"}, set(kept))
        self.assertEqual({name: days for name, days in kept.items() if days < 7}, {})

    def test_a_failure_after_an_upload_leaves_the_jobs_that_read_it_running(self):
        text = WORKFLOW.read_text()
        jobs = {name: job_body(text, name) for name in re.findall(r"^  ([\w-]+):$", text, re.M)}
        producers = set()
        for name, body in jobs.items():
            header, *steps = re.split(r"^      - ", body, flags=re.M)
            uploads = [at for at, step in enumerate(steps) if "uses: actions/upload-artifact@" in step]
            # Each leg of a matrix uploads its own part, which one output can't speak for.
            if "matrix:" in header or not uploads or uploads[-1] + 1 == len(steps):
                continue
            readers = {
                reader: re.search(r"^    if: (.+)$", other, re.M) for reader, other in jobs.items()
                if re.search(rf"^    needs: .*(?<![\w-]){re.escape(name)}(?![\w-])", other, re.M)
            }
            if not readers:
                continue
            producers.add(name)
            self.assertIn("uploaded: ${{ steps.upload.outcome == 'success' }}", header, name)
            self.assertRegex(steps[uploads[-1]], r"(?m)^        id: upload$", name)
            for reader, guard in readers.items():
                self.assertIsNotNone(guard, f"{reader} is skipped when {name} fails after its upload")
                # With nothing more, a job runs whatever its needs came to, and has to read their results itself.
                if guard[1] != "${{ !cancelled() }}" or f"needs.{name}.result" not in jobs[reader]:
                    self.assertIn("!cancelled()", guard[1], reader)
                    self.assertIn(f"needs.{name}.outputs.uploaded == 'true'", guard[1], reader)
        self.assertEqual(producers, {"golden-build-windows", "gpu-tests-build", "mobile-build-android"})

    def leg_uploads(self, text: str, name: str) -> set[str]:
        """The matrix job `name`'s outputs, each the ID of one leg's artifact, whose step runs after a failure."""
        header, *steps = re.split(r"^      - ", job_body(text, name), flags=re.M)
        self.assertIn("matrix:", header, name)
        found = set()
        for output, step_id in re.findall(r"^      (\w+): \$\{\{.*?steps\.(\w+)\.outputs\.artifact-id\b.*\}\}$", header, re.M):
            step = next((step for step in steps if re.search(rf"^        id: {step_id}$", step, re.M)), "")
            self.assertIn("uses: actions/upload-artifact@", step, f"{name}: {output}")
            self.assertRegex(step, r"(?m)^        if: \$\{\{ (always|!cancelled)\(\)", f"{name}: {output}")
            found.add(output)
        return found

    def test_a_failed_metal_golden_leaves_the_cooks_compared(self):
        text = WORKFLOW.read_text()
        self.assertEqual(self.leg_uploads(text, "golden-metal"), {"desktop_cook", "mobile_cook"})
        header, *steps = re.split(r"^      - ", job_body(text, "cooks-agree-architectures"), flags=re.M)
        guard = re.search(r"^    if: (.+)$", header, re.M)
        self.assertIsNotNone(guard, "any failed Metal golden or Android build skips it")
        self.assertIn("!cancelled()", guard[1])
        for cook, other in (("desktop", "needs.golden-build-linux.result == 'success'"),
                            ("mobile", "needs.mobile-build-android.outputs.uploaded == 'true'")):
            made = f"{other} && needs.golden-metal.outputs.{cook}_cook != ''"
            self.assertIn(f"({made})", guard[1])
            self.assertIn(f"{cook.upper()}: ${{{{ {made} }}}}", header)
        # Each cook's downloads and comparison run whenever both its sides are there, whatever the other's did.
        for folder, variable in (("linux", "DESKTOP"), ("macos", "DESKTOP"), ("mobile", "MOBILE")):
            reading = [step for step in steps if f"/{folder}" in step]
            self.assertEqual(len(reading), 2, folder)
            for step in reading:
                self.assertRegex(step, rf"(?m)^        if: \$\{{\{{ !cancelled\(\) && env\.{variable} == 'true' \}}\}}$")

    def test_a_late_test_failure_leaves_the_digests_compared(self):
        text = WORKFLOW.read_text()
        outputs = {"linux_digests": "ubuntu-24.04", "macos_digests": "macos-26", "windows_digests": "windows-2025"}
        self.assertEqual(self.leg_uploads(text, "test"), set(outputs))
        header = job_body(text, "test").split("      - ", 1)[0]
        systems = re.search(r"^        os: \[(.+)\]$", header, re.M)[1].split(", ")
        self.assertCountEqual(outputs.values(), systems)
        # Every leg uploads digests, so each output is its own leg's alone.
        for output, system in outputs.items():
            self.assertRegex(header, rf"(?m)^      {output}: \$\{{\{{ matrix\.os == '{system}' && .+ \|\| '' \}}\}}$")
        guard = re.search(r"^    if: (.+)$", job_body(text, "test-digests"), re.M)
        self.assertIsNotNone(guard, "any failed test skips it")
        self.assertIn("!cancelled()", guard[1])
        for output in outputs:
            self.assertIn(f"needs.test.outputs.{output} != ''", guard[1])

    def test_every_python_test_runs(self):
        text = WORKFLOW.read_text()
        self.assertIn("python3 .github/scripts/run_tests.py", text)
        discovered = set(re.findall(r"unittest discover -s (\S+) -p 'test_\*\.py'", text))
        # The M7 kit's own full check runs its tests (docs/m7/designs/m7-checks.md); Lint runs its quick checks.
        for check in ("m7.py", "check_links.py", "m7_carryover.py"):
            self.assertIn(f"python3 -ISB designs/tools/{check}", commands(job_body(text, "lint")))
        files = subprocess.run(["git", "ls-files", "-z", "test_*.py", "*/test_*.py", ":!docs/m7/"], cwd=ROOT,
                               capture_output=True, text=True, check=True).stdout.split("\0")[:-1]
        self.assertIn(".github/scripts/test_ci_steps.py", files)
        # `run_tests.py` discovers its own folder's; Blender runs its tests by name.
        unrun = [name for name in files if str(Path(name).parent) not in discovered | {".github/scripts"}
                 and not re.search(rf'"\$\{{blender\[@\]\}}" {re.escape(name)}(?!\S)', text)]
        self.assertEqual(unrun, [])

    def test_one_nightly_failure_hides_no_other_step(self):
        steps = re.split(r"^      - ", job_body(WORKFLOW.read_text(), "nightly-metal"), flags=re.M)
        cook = next(at for at, step in enumerate(steps) if re.search(r"^        id: cook$", step, re.M))
        # The step after the cook runs only when it was made. Each one past that has a test step before it.
        for step in steps[cook + 2:]:
            self.assertRegex(step, r"(?m)^        if: \$\{\{ !cancelled\(\)", step.splitlines()[0])

    def test_every_step_runs_a_built_target_and_names_tests_that_exist(self):
        text = WORKFLOW.read_text()
        # What the App tests' producer builds, not what another job's `cargo test` names.
        producer = job_body(text, "app-tests-build")
        built = set(re.findall(r"--test (\w+)", producer))
        found = runs(text)
        self.assertGreater(len(found), 20, "the reader found too few steps: has the workflow's shape changed?")
        problems = []
        for target, arguments in found:
            if "--ignored" not in arguments:
                problems.append(f"{target}: missing --ignored")
            if target not in built:
                problems.append(f"{target}: not among the producer's `--test` builds")
            files = sources(target)
            if not files:
                problems.append(f"{target}: no tests/{target}.rs in any package")
                continue
            tests = {
                name for path in files for name, attrs in rust_functions(path, path.read_text())
                if name and any(re.match(r"#\[\s*test\s*\]", attr) for _, attr in attrs)
            }
            for name in names(arguments):
                pattern = re.sub(r"\\\$\\\{[^}]*\\\}", r"\\w*", re.escape(name))
                match = re.fullmatch if "--exact" in arguments else re.search
                if not any(match(pattern, test) for test in tests):
                    problems.append(f"{target}: no test named {name}")
        self.assertEqual(problems, [])


if __name__ == "__main__":
    unittest.main()
