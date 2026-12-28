"""Every `#[ignore]`d test, and every test with a harness of its own that runs only with `--ignored`, runs somewhere
someone reads (M6 Z3).

A test is ignored because a plain `cargo test` can't run it: it needs a GPU, a cook, a dev build, minutes or a
person. That made it easy to forget: the editor's cook tests and most of the viewport's stood unrun for a
milestone. So each must be one of:

- **run automatically by CI,** including schedules and reachable reusable workflows: the GPU tests' shards, which list every ignored test of the
  packages they build (`gpu_test_shards.py`), an App tests step (`app_tests_bundle.py run`, its filters applied as
  libtest applies them), or a step's own `cargo test ... -- --ignored` (the nightly `Nightly GPU tests (metal)` among
  them), its packages, targets, filters and skips read as the shell reads the step;
- or **in the table,** `.github/ignored-tests.txt`, which says where it runs, and this test checks what it says:
  - `workflow <file>`: that workflow names the test or runs its target with `--ignored` (including manual lanes);
  - `runbook <doc>`: that document names the test, as a step a person runs;
  - `prints`: it asserts nothing worth a lane, and its `#[ignore]` reason says so (`print`, `measure`);
  - `by-hand`: a person runs it to change the tree, never a lane, and its reason says it `writes`.

An entry is `<file>` with `::<test>` or `::*` for each of the file's ignored tests no rule above already runs.
A table entry that matches nothing fails too, so a renamed or removed test takes its line with it.
"""

from fnmatch import fnmatchcase
from functools import cache
import re
import shlex
import subprocess
import tomllib
import unittest

from test_ci_steps import ROOT, commands, job_body, names, runs, rust_functions
from test_flash_lanes import workspace

TABLE = ROOT / ".github/ignored-tests.txt"
WORKFLOWS = ROOT / ".github/workflows"
CI = WORKFLOWS / "ci.yml"
IGNORE = re.compile(r'(?:#\[\s*|\bcfg_attr\(.*,\s*)ignore\b(?:\s*=\s*"((?:[^"\\]|\\.)*)")?\s*[\])]')
# Cargo's options that take a value, so what follows isn't a filter.
CARGO_VALUED = {
    "-p", "--package", "--test", "--bin", "--example", "--bench", "--features", "-F",
    "--target", "--target-dir", "--profile", "--manifest-path", "-j", "--jobs",
    "--config", "--color", "--message-format", "--exclude", "-Z",
}
PRINTS = re.compile(r"print|measure", re.I)
BY_HAND = re.compile(r"writes", re.I)


def ignored_in(name: str, lines: list[str]) -> tuple[list[tuple[str, str, str]], list[str]]:
    """The `#[ignore]`d tests among `lines` of the file `name` (each its file, its function and its reason), and an
    #[ignore] this can't name a test for: one with no plain `fn` after it, such as a macro's `fn $name`."""
    found, unnamed = [], []
    code = "\n".join(lines)
    if "ignore" in code:
        for test, attributes in rust_functions(ROOT / name, code):
            for offset, attr in attributes:
                if not (match := IGNORE.search(" ".join(attr.splitlines()))):
                    continue
                if not test or "$" in test:
                    line = code.count("\n", 0, offset) + 1
                    unnamed.append(f"{name}:{line}: an #[ignore] with no plain fn after it")
                else:
                    found.append((name, test, match.group(1) or ""))
    return found, unnamed


def rust_sources() -> list[str]:
    """The tracked Rust sources but the M7 kit's: its prototypes are outside the workspace (Cargo.toml's `exclude`),
    so no `cargo test` here reaches them, and the kit's own checks run them (docs/m7/designs/m7-checks.md)."""
    files = subprocess.run(["git", "ls-files", "-z", "*.rs", ":!docs/m7/"], cwd=ROOT, capture_output=True, text=True,
                           check=True)
    return files.stdout.split("\0")[:-1]


def ignored_tests() -> tuple[list[tuple[str, str, str]], list[str]]:
    """Every `#[ignore]`d test in the workspace's tracked sources, and every #[ignore] that names none."""
    found, unnamed = [], []
    for name in rust_sources():
        tests, missed = ignored_in(name, (ROOT / name).read_text(encoding="utf-8").splitlines())
        found += tests
        unnamed += missed
    return found, unnamed


def own_harness_lanes() -> list[tuple[str, str, str]]:
    """The integration tests with a harness of their own (`harness = false`) that run only with `--ignored`, as the
    game's lanes do (`game_app`'s `drive::main`): each as its file, its target and no reason."""
    found = []
    for directory in package_dirs().values():
        package = ROOT / directory
        manifest = tomllib.loads((package / "Cargo.toml").read_text(encoding="utf-8"))
        for target in manifest.get("test", []):
            if target.get("harness", True):
                continue
            source = package / target.get("path", f"tests/{target['name']}.rs")
            code = source.read_text(encoding="utf-8")
            if 'argument == "--ignored"' in code or "drive::main" in code:
                found.append((source.relative_to(ROOT).as_posix(), target["name"], ""))
    return found


def package_dirs() -> dict[str, str]:
    """Each package's directory, by its name."""
    return {name: directory for name, (directory, _) in workspace().items()}


LIB = ""
# Keep integration-test names plain. Cargo can also build a binary with the
# very same name. Its test harness belongs to a distinct target.
TARGETS = {"--bin": "bin:", "--example": "example:", "--bench": "bench:", "--test": ""}
GROUPS = {"--bins": "bin:*", "--examples": "example:*", "--benches": "bench:*", "--lib": LIB}


@cache
def targets_of(path: str) -> set[str]:
    """The targets compiling this file, including a test shared by several harnesses."""
    parts = path.split("/")
    if "src" in parts:
        at = parts.index("src")
        rest = parts[at + 1:]
        if rest[0] == "bin":
            return {"bin:" + rest[1].removesuffix(".rs")}
        package = ROOT.joinpath(*parts[:at])
        manifest = package / "Cargo.toml"
        if manifest.is_file():
            data = tomllib.loads(manifest.read_text(encoding="utf-8"))
            for target in data.get("bin", []):
                if target.get("path") == "/".join(parts[at:]):
                    return {"bin:" + target["name"]}
            if rest == ["main.rs"]:
                return {"bin:" + data["package"]["name"]}
        if rest == ["main.rs"]:
            return {"bin:" + parts[at - 1]}
        return {LIB}
    for folder, prefix in [("examples", "example:"), ("benches", "bench:")]:
        if folder in parts:
            return {prefix + parts[parts.index(folder) + 1].removesuffix(".rs")}
    if "tests" not in parts:
        return {LIB}
    at = parts.index("tests")
    tests = ROOT.joinpath(*parts[:at + 1])
    rest = parts[at + 1:]
    if len(rest) == 1:
        return {rest[0].removesuffix(".rs")}
    folder = rest[0]
    if (tests / folder / "main.rs").is_file():
        return {folder}
    declares = re.compile(rf"^\s*(?:pub\s+)?mod\s+{re.escape(folder)}\s*;", re.M)
    return {
        file.stem for file in tests.glob("*.rs") if declares.search(file.read_text(encoding="utf-8"))
    } or {folder}


def package_of(path: str, dirs: dict[str, str]) -> str | None:
    """The directory of the package holding `path`."""
    return next((directory for directory in dirs.values() if path.startswith(directory + "/")), None)


def has_dev(arguments: list[str]) -> bool:
    """Check the shared dev feature the suites request for all selected packages."""
    for index, token in enumerate(arguments):
        flag, _, value = token.partition("=")
        if flag in ("-F", "--features") and "dev" in re.split(r"[,\s]+", value or arguments[index + 1]):
            return True
    return "--all-features" in arguments


DEV_LIBS = {"sapphire_sandbox", "sapphire_stage", "game_combat", "game_ui"}
DEV_SANDBOX_TESTS = {"audio_link", "capture_sequence", "live_tuning", "replays", "terrain_link"}


def app_builds(text: str, dirs: dict[str, str]) -> dict[str, set[str]]:
    """The App tests producer's builds: each `--test` target and the packages' directories it's built from."""
    built: dict[str, set[str]] = {}
    for line in commands(job_body(text, "app-tests-build")):
        if not line.startswith("tests "):
            continue
        packages = re.findall(r"--package (\w+)", line)
        for target in re.findall(r"--test (\w+)", line):
            for package in packages:
                if package == "sapphire_sandbox" and target in DEV_SANDBOX_TESTS and not has_dev(shlex.split(line)):
                    continue
                built.setdefault(target, set()).add(dirs[package])
    return built


def gpu_shard_scopes(text: str, dirs: dict[str, str]) -> list[tuple[str, bool]]:
    """What the GPU tests' shards run: each built package's directory and whether its integration tests come too
    (`--tests`) or its library's alone (`--lib`). Every ignored test there is listed and run."""
    scopes = []
    for line in commands(job_body(text, "gpu-tests-build")):
        if not line.startswith("cargo test ") or "--no-run" not in line:
            continue
        everything = " --tests " in f" {line} "
        for package in re.findall(r"--package (\w+)", line):
            if package in DEV_LIBS and not has_dev(shlex.split(line)):
                continue
            scopes.append((dirs[package], everything))
    return scopes


def cargo_commands(text: str):
    """Expand the WARP smoke tests' two positional arguments and stop at a tee pipeline."""
    steps = commands(text)
    for command in steps:
        if not command.startswith("cargo ") or "ignored" not in command:
            continue
        tokens = shlex.split(command)
        if "|" in tokens:
            tokens = tokens[:tokens.index("|")]
        if "$1" in tokens and "$2" in tokens:
            for step in steps:
                if step.startswith("live_edit "):
                    _, target, name = shlex.split(step)
                    bindings = {"$1": target, "$2": name}
                    yield [bindings.get(token, token) for token in tokens]
        else:
            yield tokens


def step_runs(
    text: str, dirs: dict[str, str]
) -> list[tuple[set[str] | None, set[str] | None, list[str], list[str], bool]]:
    """Each step's own `cargo test ... -- --ignored`, folded or continued as the shell reads it: its packages'
    directories (None for the workspace), its targets (None for every one), its
    filters, what it skips and whether they're exact."""
    found = []
    for tokens in cargo_commands(text):
        if "test" not in tokens or "--" not in tokens:
            continue
        split = tokens.index("--")
        cargo, rest = tokens[tokens.index("test") + 1:split], tokens[split + 1:]
        if "--no-run" in cargo or not {"--ignored", "--include-ignored"}.intersection(rest) or "--list" in rest:
            continue
        packages, targets, filters, every = set(), set(), [], False
        excluded = set()
        options = iter(cargo)
        for token in options:
            flag, equals, value = token.partition("=")
            if flag in CARGO_VALUED:
                if not equals:
                    value = next(options)
                if flag in ("-p", "--package"):
                    packages.add(dirs[value])
                elif flag == "--exclude":
                    excluded.add(dirs[value])
                elif flag in TARGETS:
                    targets.add(TARGETS[flag] + value)
            elif flag in GROUPS:
                targets.add(GROUPS[flag])
            elif flag == "--tests":
                targets.update((LIB, "bin:*", "integration:*"))
            elif flag == "--all-targets":
                every = True
            elif flag == "--doc":
                targets.add("doc:*")
            elif not token.startswith("-"):
                filters.append(token)
        if not has_dev(cargo):
            if dirs.get("sapphire_sandbox") in packages and targets & DEV_SANDBOX_TESTS:
                targets -= DEV_SANDBOX_TESTS
                if not targets:
                    continue
            if LIB in targets and any(dirs.get(package) in packages for package in DEV_LIBS):
                continue
        skips = [rest[i + 1] for i, argument in enumerate(rest[:-1]) if argument == "--skip"]
        skips.extend(arg.split("=", 1)[1] for arg in rest if arg.startswith("--skip="))
        filters += [name for name in names(rest) if name not in skips]
        selected = (packages or set(dirs.values())) - excluded if excluded else packages or None
        found.append((selected, None if every or not targets else targets, filters, skips, "--exact" in rest))
    return found


def matches(test: str, filters: list[str], skips: list[str], exact: bool) -> bool:
    """Whether libtest runs `test` given `filters` and `skips`; a name still holding a shell expansion (`${tier}`)
    matches with the expansion as any word."""
    def hit(name: str) -> bool:
        pattern = re.sub(r"\\\$\\\{[^}]*\\\}", r"\\w*", re.escape(name))
        return bool(re.fullmatch(pattern, test) if exact else re.search(pattern, test))
    return (not filters or any(hit(name) for name in filters)) and not any(hit(name) for name in skips)


@cache
def lanes(text: str, directories: tuple[tuple[str, str], ...]):
    """Parse a workflow once for all tests that may run there."""
    dirs = dict(directories)
    return gpu_shard_scopes(text, dirs), app_builds(text, dirs), runs(text), step_runs(text, dirs)


def run_by_ci(path: str, test: str, text: str, dirs: dict[str, str]) -> bool:
    """Whether a CI job runs the ignored test `test` of `path`."""
    targets = targets_of(path)
    package = package_of(path, dirs)
    gpu, built, app, cargo = lanes(text, tuple(dirs.items()))
    for directory, everything in gpu:
        if package == directory and (everything or LIB in targets):
            return True
    for name, arguments in app:
        if "--ignored" not in arguments or name not in targets or package not in built.get(name, set()):
            continue
        exact = "--exact" in arguments
        skips = [arguments[i + 1] for i, argument in enumerate(arguments[:-1]) if argument == "--skip"]
        filters = [name for name in names(arguments) if name not in skips]
        if matches(test, filters, skips, exact):
            return True
    for packages, chosen, filters, skips, exact in cargo:
        if packages is not None and package not in packages:
            continue
        if chosen is not None and not targets & chosen:
            groups = {target.partition(":")[0] + ":*" if ":" in target else "integration:*"
                      for target in targets if target != LIB}
            if not groups & chosen:
                continue
        if matches(test, filters, skips, exact):
            return True
    return False


def triggers(text: str) -> set[str]:
    """Read top-level events in the scalar, list and mapping forms of on:."""
    header = re.search(r"""^['"]?on['"]?:[ \t]*([^#\n]*)""", text, re.M)
    if not header:
        return set()
    inline = header[1].strip()
    if inline.startswith("{"):
        return set(re.findall(r"""(?:\{|,)\s*['"]?(\w+)['"]?\s*:""", inline))
    if inline:
        return set(re.findall(r"\w+", inline))
    events = set()
    indent = None
    for line in text[header.end():].splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if not line.startswith(" "):
            break
        match = re.match(r"""^( +)(?:- )?['"]?(\w+)['"]?(?::|$)""", line)
        if match and (indent is None or match[1] == indent):
            indent = match[1]
            events.add(match[2])
    return events


def automatic_jobs(text: str) -> str:
    """Remove dispatch-only jobs and steps, even from a mixed-trigger file."""
    lines = text.splitlines()
    manual = set()
    for index, line in enumerate(lines):
        guard = re.match(r"^(\s*)(- )?if:\s*(.*)", line)
        if not guard:
            continue
        condition = guard[3].split("#")[0].strip().removeprefix("${{").removesuffix("}}").strip()
        if condition != "false" and not re.fullmatch(
            r"""github\.event_name\s*==\s*['"]workflow_dispatch['"]""", condition
        ):
            continue
        # A job's name or a step's dash is one indentation level above its fields.
        width = len(guard[1]) if guard[2] else len(guard[1]) - 2
        start = index
        while start and (not lines[start].strip() or lines[start].startswith(" " * (width + 1))):
            start -= 1
        end = index + 1
        while end < len(lines) and (not lines[end].strip() or lines[end].startswith(" " * (width + 1))):
            end += 1
        manual.update(range(start, end))
    return "\n".join(line for i, line in enumerate(lines) if i not in manual) + "\n"


def automatic_workflows(files: dict[str, str]) -> dict[str, str]:
    """Follow local reusable workflow calls from automatic events, including schedules."""
    events = {name: triggers(text) for name, text in files.items()}
    pending = [name for name, kinds in events.items() if kinds - {"workflow_dispatch", "workflow_call"}]
    reached = {}
    while pending:
        name = pending.pop()
        if name in reached:
            continue
        text = reached[name] = automatic_jobs(files[name])
        for called in re.findall(r"""^\s*uses:\s*['"]?\./\.github/workflows/([\w.-]+)""", text, re.M):
            if "workflow_call" in events.get(called, set()):
                pending.append(called)
    return reached


def ci_workflows() -> dict[str, str]:
    return automatic_workflows({
        path.name: path.read_text(encoding="utf-8") for path in WORKFLOWS.iterdir()
        if path.suffix in (".yml", ".yaml")
    })


def table() -> list[tuple[str, str, str, int]]:
    """The table's entries: its pattern, where, what and its line."""
    entries = []
    for number, line in enumerate(TABLE.read_text(encoding="utf-8").splitlines(), 1):
        line = line.split("#", 1)[0].strip()
        if not line:
            continue
        pattern, kind, *what = line.split(maxsplit=2)
        entries.append((pattern, kind, what[0] if what else "", number))
    return entries


def placed(entry: tuple[str, str, str, int], path: str, test: str, reason: str) -> str | None:
    """Why `entry` doesn't place the test where it says, or None if it does."""
    _, kind, what, number = entry
    if kind == "workflow":
        workflow = (WORKFLOWS / what).read_text(encoding="utf-8")
        ran = re.search(rf"\b{re.escape(test)}\b", workflow) or any(
            re.search(rf"--test {re.escape(target)}\b[^\n]*--ignored", workflow) for target in targets_of(path)
        )
        return None if ran else f"line {number}: {what} neither names {test} nor runs its target with --ignored"
    if kind == "runbook":
        document = (ROOT / what).read_text(encoding="utf-8")
        return None if re.search(rf"\b{re.escape(test)}\b", document) else f"line {number}: {what} doesn't name {test}"
    if kind == "prints":
        return None if PRINTS.search(reason) else f"line {number}: {test}'s #[ignore] reason doesn't say it prints"
    if kind == "by-hand":
        return None if BY_HAND.search(reason) else f"line {number}: {test}'s #[ignore] reason doesn't say it writes"
    return f"line {number}: no such place as {kind}"


def plain_runs(text: str) -> list[list[str]]:
    """Each `cargo test` a step runs for its plain tests: its arguments before libtest's own."""
    found = []
    for command in commands(text):
        if not command.startswith("cargo test "):
            continue
        tokens = shlex.split(command.partition(" | ")[0])
        split = tokens.index("--") if "--" in tokens else len(tokens)
        if "--no-run" not in tokens[:split] and "--ignored" not in tokens[split:]:
            found.append(tokens[2:split])
    return found


def picks(arguments: list[str], flag: str, value: str) -> bool:
    return any(pair == (flag, value) for pair in zip(arguments, arguments[1:]))


class IgnoredTestsTests(unittest.TestCase):
    def test_a_plain_test_behind_a_feature_has_a_lane(self):
        # `cargo test --workspace` builds an integration test behind `dev` empty, and the lanes that build it with
        # `dev` run only its ignored tests.
        steps = plain_runs(CI.read_text(encoding="utf-8"))
        unrun = []
        for package, directory in package_dirs().items():
            for path in sorted((ROOT / directory / "tests").glob("*.rs")):
                code = path.read_text(encoding="utf-8")
                gate = re.search(r'^#!\[cfg\(feature = "(\w+)"\)\]', code, re.M)
                if gate and any(
                    any(re.match(r"#\[\s*test\s*\]", attr) for _, attr in attributes)
                    and not any(IGNORE.search(attr) for _, attr in attributes)
                    for _, attributes in rust_functions(path, code)
                ) and not any(
                    picks(step, "--package", package) and picks(step, "--features", gate[1])
                    and picks(step, "--test", path.stem) for step in steps
                ):
                    unrun.append(path.relative_to(ROOT).as_posix())
        self.assertEqual(unrun, [])

    def test_a_test_without_a_default_feature_has_a_lane(self):
        steps = [step for step in plain_runs(CI.read_text(encoding="utf-8")) if "--no-default-features" in step]
        gated, unrun = set(), []
        for package, directory in package_dirs().items():
            manifest = tomllib.loads((ROOT / directory / "Cargo.toml").read_text(encoding="utf-8"))
            for feature in manifest.get("features", {}).get("default", []):
                absent = f'#[cfg(all(test, not(feature = "{feature}")))]'
                if any(absent in path.read_text(encoding="utf-8") for path in (ROOT / directory / "src").rglob("*.rs")):
                    gated.add(package)
                    if not any(picks(step, "--package", package) for step in steps):
                        unrun.append(package)
        self.assertEqual(gated, {"sapphire_hot_reload", "sapphire_watch"})
        self.assertEqual(unrun, [])

    def test_the_filters_match_as_libtest_matches_them(self):
        self.assertTrue(matches("the_exit_runs_day_on_x", [], [], False))
        self.assertFalse(matches("the_exit_runs_day_on_x", [], ["the_exit_runs_day"], False))
        self.assertFalse(matches("a_b", ["a"], [], True))
        self.assertTrue(matches("a_b", ["a"], [], False))
        self.assertTrue(matches("day_on_mobile_low", ["day_on_${tier//-/_}"], [], True))

    def test_a_steps_own_run_is_read_as_the_shell_reads_it(self):
        text = (
            "  - name: a lane\n    run: >-\n      cargo test --package sapphire_editor --locked --test viewport_stage\n"
            "      -- --ignored --exact --skip a_run --skip b_run\n"
            "  - name: another\n    run: cargo test --package sapphire_audio --test device -- --ignored\n"
        )
        dirs = {"sapphire_editor": "tools/sapphire_editor", "sapphire_audio": "crates/sapphire_audio"}
        self.assertEqual(
            step_runs(text, dirs),
            [
                ({"tools/sapphire_editor"}, {"viewport_stage"}, [], ["a_run", "b_run"], True),
                ({"crates/sapphire_audio"}, {"device"}, [], [], False),
            ],
        )
        packages, targets, filters, skips, exact = step_runs(text, dirs)[0]
        self.assertTrue(matches("c_run", filters, skips, exact))
        self.assertFalse(matches("a_run", filters, skips, exact))

    def test_an_ignore_is_found_as_rustc_reads_it(self):
        lines = [
            '#[test] #[ignore = "needs a GPU"] fn on_one_line() {}',
            "#[test]",
            '#[cfg_attr(not(feature = "gpu"), ignore = "no GPU here")]',
            "fn under_a_cfg_attr() {}",
            "#[test]",
            "#[ignore]",
            "pub(crate) fn plain() {}",
            "/// #[ignore] in a doc isn't one",
            "fn documented() {}",
        ]
        found, unnamed = ignored_in("a.rs", lines)
        self.assertEqual(
            found,
            [("a.rs", "on_one_line", "needs a GPU"), ("a.rs", "under_a_cfg_attr", "no GPU here"), ("a.rs", "plain", "")],
        )
        self.assertEqual(unnamed, [])

    def test_exact_filters_keep_inline_and_file_modules(self):
        path = "p/src/math.rs"
        found, missed = ignored_in(path, [
            'mod first { #[test] #[ignore] fn same() { let _ = "}"; } }',
            'mod second { #[test] #[ignore] fn same() {} }',
        ])
        self.assertEqual(missed, [])
        cases = [test for _, test, _ in found]
        self.assertEqual(cases, ["math::first::same", "math::second::same"])
        for name, expected in [("same", 0), (cases[0], 1), (cases[1], 1)]:
            step = f"    run: cargo test --package p --lib -- --ignored --exact {name}"
            self.assertEqual(sum(run_by_ci(path, test, step, {"p": "p"}) for test in cases), expected)

    def test_a_multiline_attribute_still_needs_a_lane(self):
        lines = ["#[cfg_attr(", '    feature = "dev",', '    ignore = "needs a GPU"', ")]", "fn draw() {}"]
        self.assertEqual(ignored_in("a.rs", lines), ([("a.rs", "draw", "needs a GPU")], []))
        self.assertIn("xtask", package_dirs())

    def test_an_ignore_with_no_plain_fn_after_it_fails(self):
        found, unnamed = ignored_in("m.rs", ["macro_rules! t { ($name:ident) => {", "#[ignore]", "fn $name() {}"])
        self.assertEqual(found, [])
        self.assertEqual(unnamed, ["m.rs:2: an #[ignore] with no plain fn after it"])

    def test_the_m7_kits_prototypes_are_outside_the_workspace_and_this_scan(self):
        manifest = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertIn("docs/m7", manifest["workspace"]["exclude"])
        sources = rust_sources()
        self.assertEqual([name for name in sources if name.startswith("docs/m7/")], [])
        # The kit alone is left out.
        tracked = subprocess.run(["git", "ls-files", "-z", "*.rs"], cwd=ROOT, capture_output=True, text=True,
                                 check=True).stdout.split("\0")[:-1]
        self.assertEqual(sources, [name for name in tracked if not name.startswith("docs/m7/")])

    def test_a_shared_module_belongs_to_the_targets_that_declare_it(self):
        targets = targets_of("tools/sapphire_editor/tests/foliage_cook/mod.rs")
        self.assertIn("viewport_stage", targets)
        self.assertNotIn("foliage_cook", targets)
        self.assertEqual(targets_of("tools/sapphire_editor/tests/viewport_stage.rs"), {"viewport_stage"})
        self.assertEqual(targets_of("crates/sapphire_crash/src/backtrace.rs"), {LIB})

    def test_a_lib_run_runs_no_integration_test(self):
        text = "    run: cargo test --package sapphire_crash --locked --lib -- --ignored modules_survive\n"
        dirs = {"sapphire_crash": "crates/sapphire_crash"}
        self.assertEqual(step_runs(text, dirs), [({"crates/sapphire_crash"}, {LIB}, ["modules_survive"], [], False)])
        self.assertTrue(run_by_ci("crates/sapphire_crash/src/backtrace.rs", "modules_survive_x", text, dirs))
        self.assertFalse(run_by_ci("crates/sapphire_crash/tests/t.rs", "modules_survive_x", text, dirs))

    def test_binary_selection_consumes_its_name_and_selects_only_that_target(self):
        def selected(flags, path, test):
            text = f"    run: cargo test --package=p {flags} -- --ignored"
            return run_by_ci("p/" + path, test, text, {"p": "p"})

        for flags in ("--bin alpha", "--bin=alpha"):
            for name in ("one", "another"):
                self.assertTrue(selected(flags, "src/bin/alpha.rs", name))
            self.assertFalse(selected(flags, "src/bin/beta/main.rs", "alpha"))
            self.assertFalse(selected(flags, "tests/alpha.rs", "alpha"))
        self.assertTrue(selected("--bins", "src/bin/beta/main.rs", "one"))
        self.assertFalse(selected("--bins", "src/lib.rs", "one"))
        self.assertFalse(selected("--lib", "src/main.rs", "one"))
        self.assertFalse(selected("--test alpha", "src/bin/alpha.rs", "one"))
        self.assertFalse(selected("--example alpha", "src/bin/alpha.rs", "one"))
        self.assertFalse(selected("--no-run", "src/bin/alpha.rs", "one"))

    def test_an_app_tests_target_is_its_packages(self):
        text = (
            "  app-tests-build:\n    steps:\n      - run: |\n"
            "          tests --package game_app --features dev --test zone_trip\n"
            "  app-tests:\n    steps:\n"
            "      - run: python3 .github/scripts/app_tests_bundle.py run zone_trip -- --ignored\n"
        )
        dirs = {"game_app": "game/game_app", "sapphire_gameplay": "crates/sapphire_gameplay"}
        self.assertTrue(run_by_ci("game/game_app/tests/zone_trip.rs", "a_trip", text, dirs))
        self.assertFalse(run_by_ci("crates/sapphire_gameplay/tests/zone_trip.rs", "a_trip", text, dirs))

        inactive = text.replace("--ignored", "")
        self.assertFalse(run_by_ci("game/game_app/tests/zone_trip.rs", "a_trip", inactive, dirs))

    def test_dev_only_tests_need_the_feature_in_each_build(self):
        dirs = package_dirs()
        ci = CI.read_text()
        sandbox, combat = dirs["sapphire_sandbox"], dirs["game_combat"]
        self.assertIn(sandbox, app_builds(ci, dirs)["live_tuning"])
        self.assertNotIn("live_tuning", app_builds(ci.replace("--features dev", ""), dirs))
        for job, path, test in [
            ("golden-build-windows", f"{sandbox}/tests/audio_link.rs",
             "a_pushed_cue_plays_at_the_next_start_and_a_playing_voice_plays_on"),
            ("nightly-metal", f"{sandbox}/tests/audio_link.rs",
             "a_disk_recook_reaches_the_same_mixer_as_a_push"),
            ("nightly-metal", f"{combat}/src/fight/content_tests.rs",
             "fight::content_tests::every_look_of_the_heroine_stands_the_same_fight"),
        ]:
            body = job_body(ci, job)
            self.assertTrue(run_by_ci(path, test, body, dirs), job)
            self.assertFalse(run_by_ci(path, test, body.replace("--features dev", ""), dirs), job)

    def test_gpu_shards_run_each_package_built_for_their_backend(self):
        dirs = package_dirs()
        reached = ci_workflows()
        for workflow in (CI, WORKFLOWS / "gpu-tests-warp.yml"):
            self.assertIn(workflow.name, reached)
            text = reached[workflow.name]
            built = {directory for directory, _ in gpu_shard_scopes(text, dirs)}
            selected = set()
            for command in commands(text):
                if "gpu_test_shards.py" in command:
                    selected.update(set(shlex.split(command)) & set(dirs.values()))
            self.assertTrue(built, workflow.name)
            self.assertEqual(selected, built, workflow.name)
            no_dev = gpu_shard_scopes(text.replace("--features dev", ""), dirs)
            self.assertNotEqual(selected, {directory for directory, _ in no_dev}, workflow.name)

    def test_dispatch_is_manual_but_schedules_and_reachable_calls_are_automatic(self):
        job = "jobs:\n  tests:\n    steps:\n      - run: cargo test -p p --lib -- --ignored\n"
        files = {
            "manual.yml": "on: workflow_dispatch\n" + job,
            "nightly.yml": "on:\n  schedule:\n    - cron: '0 0 * * *'\n" + job,
            "unused.yml": "on: [workflow_dispatch, workflow_call]\n" + job,
            "run.yml": "on:\n  workflow_call:\n" + job,
            "pr.yml": "on: [pull_request]\njobs:\n  invoke:\n    uses: ./.github/workflows/run.yml\n",
        }
        reached = automatic_workflows(files)
        self.assertEqual(set(reached), {"nightly.yml", "pr.yml", "run.yml"})
        for name in ("nightly.yml", "run.yml"):
            self.assertTrue(run_by_ci("p/src/lib.rs", "test", reached[name], {"p": "p"}))
        files["pr.yml"] = files["pr.yml"].replace("    uses:", "    if: github.event_name == 'workflow_dispatch'\n    uses:")
        self.assertNotIn("run.yml", automatic_workflows(files))
        mixed = "on: [push, workflow_dispatch]\n" + job.replace(
            "      - run:", "      - name: manual\n        if: ${{ github.event_name == 'workflow_dispatch' }}\n        run:"
        )
        self.assertFalse(commands(automatic_jobs(mixed)))

    def test_every_ignored_test_runs_somewhere(self):
        workflows = ci_workflows()
        dirs = package_dirs()
        entries = table()
        used = set()
        problems: list[str] = []
        found, unnamed = ignored_tests()
        tests = found + own_harness_lanes()
        self.assertGreater(len(tests), 1000, "the reader found too few ignored tests")
        problems += unnamed
        for path, test, reason in tests:
            if any(run_by_ci(path, test, text, dirs) for text in workflows.values()):
                continue
            entry = next(
                (entry for entry in entries
                 if fnmatchcase(f"{path}::{test}", entry[0]) or entry[0] in (path, f"{path}::*")),
                None,
            )
            if entry is None:
                problems.append(f"{path}::{test} runs nowhere: run it in a lane or add it to {TABLE.name}")
                continue
            used.add(entry[3])
            why = placed(entry, path, test, reason)
            if why:
                problems.append(why)
        for pattern, _, _, number in entries:
            if number not in used:
                problems.append(f"line {number}: {pattern} names no ignored test that needs a place")
        self.assertEqual(problems, [])


if __name__ == "__main__":
    unittest.main()
