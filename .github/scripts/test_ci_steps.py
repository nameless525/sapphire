"""Every App tests step in ci.yml names a test target the producer builds and tests that exist (M6 Z3).

`app_tests_bundle.py run` fails a run that matches no test, but only on the runner, after an hour's build: this
reads the workflow and the test sources and fails at once on a target or a name that isn't there, a renamed test
among them. Each step's command is read as the shell runs it, with the job's `env:` names put in; a name still
holding a shell expansion (the exit day's tier) must match some test with the expansion as any text.
"""

from pathlib import Path
import re
import shlex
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


def runs(text: str) -> list[tuple[str, list[str]]]:
    """Each `app_tests_bundle.py run <target> -- <arguments>`, with the environment's names put in, and the flash
    lanes' filters (`flash_lanes.py`), which their step passes through `$FLASH_FILTER`."""
    env = environment(text)
    found = []
    for command in commands(text):
        match = re.search(r"app_tests_bundle\.py run (\w+)(?: --)?(.*)$", command)
        if not match:
            continue
        rest = match.group(2)
        for name, value in env.items():
            rest = rest.replace("${" + name + "}", value).replace("$" + name, value)
        if "${tier//-/_}" in rest:
            # The step strips its lane prefix and turns the tier into the test's suffix.
            prefix = "nature" if "${EVERY_FEATURE_WALK}" in command else "exit-day"
            lanes = " ".join(re.findall(r"\blane: \[([^]]+)\]", text))
            for tier in sorted(re.findall(rf"\b{prefix}-([a-z]+(?:-[a-z]+)*)", lanes)):
                found.append((match.group(1), shlex.split(rest.replace("${tier//-/_}", tier.replace("-", "_")))))
            continue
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


def sources(target: str) -> list[Path]:
    """The integration test `target`'s sources: its file and, beside it, its folder's modules."""
    files = []
    for pattern in TEST_DIRS:
        for directory in ROOT.glob(pattern):
            if (directory / f"{target}.rs").is_file():
                files.append(directory / f"{target}.rs")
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
            "        lane: [walk-desktop-low, exit-day-desktop-high, exit-day-mobile-low]\n"
            "      - name: day\n        run: |\n"
            "          python3 .github/scripts/app_tests_bundle.py run replays -- --exact \"d_on_${tier//-/_}\"\n"
        )
        self.assertEqual(
            runs(text), [("replays", ["--exact", "d_on_desktop_high"]), ("replays", ["--exact", "d_on_mobile_low"])]
        )

    def test_both_nature_walks_run_once_per_tier(self):
        text = WORKFLOW.read_text()
        selectors = [names(args) for target, args in runs(text) if target == "replays" and "--exact" in args]
        for walk in ("EVERY_FEATURE_WALK", "EXIT_RUNS_DAY"):
            for tier in ("desktop_high", "mobile_low"):
                self.assertEqual(selectors.count([f"{environment(text)[walk]}_on_{tier}"]), 1)

    def test_every_step_runs_a_built_target_and_names_tests_that_exist(self):
        text = WORKFLOW.read_text()
        # What the App tests' producer builds, not what another job's `cargo test` names.
        producer = "".join(re.findall(r"^  app-tests-build:\n((?:(?:    .*)?\n)*)", text, re.M))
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
            code = "\n".join(path.read_text() for path in files)
            for name in names(arguments):
                last = name.rsplit("::", 1)[-1]
                pattern = re.sub(r"\\\$\\\{[^}]*\\\}", r"\\w*", re.escape(last))
                # Without `--exact` libtest matches a filter or a skip anywhere in a test's name.
                if "--exact" not in arguments:
                    pattern = rf"\w*{pattern}\w*"
                if not re.search(rf"\bfn {pattern}\s*\(", code):
                    problems.append(f"{target}: no test named {name}")
        self.assertEqual(problems, [])


if __name__ == "__main__":
    unittest.main()
