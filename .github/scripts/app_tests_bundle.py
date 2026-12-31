#!/usr/bin/env python3
"""Bundle App tests by lane and verify each archive on its runner.

CI builds once and splits the test executables between `the-rest` and the walk, replay and flash lanes.
Both bundles contain the dev sandbox, live-link tool, pipeline and desktop cook with the benchmark's `ci` district.
A lane restores each file where Cargo put it, so the absolute paths the tests were
compiled with (`CARGO_BIN_EXE_*`, `CARGO_MANIFEST_DIR`, `CARGO_TARGET_TMPDIR`) hold on any runner with the
same checkout path, and runs a test executable from its package's directory, as `cargo test` does.

The sandbox mounts `target/bench/ci/with-content/desktop`, which adds the district, nature zone and traversal
course packs and a combined manifest to the desktop cook. Each archive includes the cook only once.
`create` checks the remaining files against the cook's bytes and `unpack` restores them by hard link or copy.

`create --tests-only` packages the test executables alone, with no sandbox, tool or cook: the GPU tests'
shards on lavapipe and on WARP run them that way (`gpu_test_shards.py`). `--symbols` adds the PDB MSVC
wrote for each, which a backtrace on the shard finds beside it, and fails if one is missing.
"""

import argparse
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
import tarfile

from golden_bundle import digest, verify_checkout

FORMAT = 3
# What the lanes run beside the tests: the sandbox the tests start (`CARGO_BIN_EXE_sapphire_sandbox`, the
# editor's tests and the live-link smoke), the live-link tool, and the pipeline the cook was made with, which an
# editor's test cooks an edited copy of `content/` with, into a cache of the lane's own (M6 Z1).
BINARIES = ("target/debug/sapphire_sandbox", "target/debug/sapphire_livelink", "target/tools/sapphire_pipeline")
CONTENT = "target/content/desktop"
TESTS = "target/debug/deps"
# The desktop cook with the `ci` benchmark's zones beside it (M5 B5, M6 W1, M6 W5), and the files of it that
# aren't the cook's: each zone's pack (`xtask::bench::ZONE_PACKS`: the district, the nature zone and the traversal
# course) and the folder's own release manifest, which names them all. The cook's own manifest isn't laid out in it.
DISTRICT = "target/bench/ci/with-content/desktop"
DISTRICT_OWN = ("release.smanifest", "zone_district.spack", "zone_nature.spack", "zone_course.spack")
# A zone over the packer's 128 MiB cap is in parts (M6 K2): its other parts beside the first, its own too.
DISTRICT_PART = re.compile(r"zone_(district|nature|course)\.[1-9][0-9]*\.spack")
COOK_MANIFEST = "release.smanifest"
# Written by `unpack` for `run`; `target/tmp` is `CARGO_TARGET_TMPDIR`, which Cargo makes as it builds.
MANIFEST = "target/app-tests.json"
TMPDIR = "target/tmp"


def safe_relative(name: str) -> bool:
    path = PurePosixPath(name)
    return (
        bool(name)
        and not path.is_absolute()
        and ".." not in path.parts
        and "\\" not in name
        and ":" not in name
        and str(path) == name
    )


def tests_from_messages(workspace: Path, messages: list[Path]) -> dict:
    """Each test executable in Cargo's JSON messages (an integration test's, or a library's unit tests'), by
    target name: where it is and its package."""
    tests = {}
    for path in messages:
        # Cargo writes UTF-8, a message a line. A diagnostic may quote what `splitlines` takes for a line's end.
        for line in path.read_text(encoding="utf-8").split("\n"):
            if not line.startswith("{"):
                continue
            message = json.loads(line)
            if message.get("reason") != "compiler-artifact" or not message["profile"]["test"]:
                continue
            if not message.get("executable"):
                continue
            entry = {
                "path": Path(message["executable"]).relative_to(workspace).as_posix(),
                "package": Path(message["manifest_path"]).parent.relative_to(workspace).as_posix(),
            }
            name = message["target"]["name"]
            if tests.setdefault(name, entry) != entry:
                raise ValueError(f"Two executables for the test {name}: {tests[name]['path']} and {entry['path']}")
    if not tests:
        raise ValueError("Cargo's messages name no test executable")
    return tests


def district_members() -> set[str]:
    """The district folder's files every bundle holds; its other parts, if it has any, travel too."""
    return {f"{DISTRICT}/{name}" for name in DISTRICT_OWN}


def district_own(name: str) -> bool:
    """Whether `name`, in the district's folder, is the district's own: its manifest, its pack or a part of it."""
    return name in DISTRICT_OWN or DISTRICT_PART.fullmatch(name) is not None


def is_district_member(name: str) -> bool:
    prefix = DISTRICT + "/"
    return name.startswith(prefix) and district_own(name[len(prefix):])


def district_files(workspace: Path) -> dict:
    """The district folder's own files, after checking that every other file in it is the desktop cook's, byte
    for byte, and that it holds every file of the cook but the cook's manifest: what `unpack` lays out again."""
    content, district = workspace / CONTENT, workspace / DISTRICT
    own = {}
    for name in DISTRICT_OWN:
        if not (district / name).is_file() or (district / name).is_symlink():
            raise ValueError(f"The district's folder must hold {name}: run `cargo xtask bench-content --with-content`")
        own[f"{DISTRICT}/{name}"] = district / name
    for path in sorted(district.glob("zone_*.*.spack")):
        if DISTRICT_PART.fullmatch(path.name) and path.is_file() and not path.is_symlink():
            own[f"{DISTRICT}/{path.name}"] = path
    laid = set()
    for path in sorted(district.rglob("*")):
        if path.is_symlink():
            raise ValueError(f"Symbolic links are not app test inputs: {path}")
        name = path.relative_to(district).as_posix()
        if not path.is_file() or district_own(name):
            continue
        cooked = content / name
        if name == COOK_MANIFEST or not cooked.is_file() or digest(cooked) != digest(path):
            raise ValueError(f"The district's folder holds {name}, which isn't the desktop cook's")
        laid.add(name)
    cook = {path.relative_to(content).as_posix() for path in content.rglob("*") if path.is_file()}
    if cook - {COOK_MANIFEST} != laid:
        raise ValueError(f"The district's folder lacks the desktop cook's {sorted(cook - {COOK_MANIFEST} - laid)}")
    return own


def lay_out_district(workspace: Path, records: dict) -> None:
    """Puts every file of the unpacked desktop cook but its manifest in the district's folder, linked (or copied
    where links can't be made), beside the district's own files, as `bench-content --with-content` made it."""
    for name in sorted(records):
        if not name.startswith(CONTENT + "/") or name == f"{CONTENT}/{COOK_MANIFEST}":
            continue
        source = workspace / name
        path = workspace / DISTRICT / name[len(CONTENT) + 1:]
        path.parent.mkdir(parents=True, exist_ok=True)
        try:
            os.link(source, path)
        except OSError:
            with source.open("rb") as src, path.open("xb") as dst:
                shutil.copyfileobj(src, dst)


def binaries(tests_only: bool) -> set[str]:
    return set() if tests_only else set(BINARIES)


def symbols(path: str) -> str:
    """Where MSVC puts the PDB of the test executable at `path`."""
    return str(PurePosixPath(path).with_suffix(".pdb"))


def create(workspace: Path, archive: Path, commit: str, messages: list[Path], tests_only: bool = False,
           with_symbols: bool = False) -> dict:
    tests = tests_from_messages(workspace, messages)
    files = {} if tests_only else {name: workspace / name for name in BINARIES}
    for test in tests.values():
        files[test["path"]] = workspace / test["path"]
    if with_symbols:
        # One missing is an error below: it would be learnt of from the next empty backtrace.
        files.update({name: workspace / name for name in (symbols(test["path"]) for test in tests.values())})
    if not tests_only:
        content = workspace / CONTENT
        if not (content / "shared.spack").is_file():
            raise ValueError("The completed desktop cook must contain shared.spack")
        for path in sorted(content.rglob("*")):
            if path.is_symlink():
                raise ValueError(f"Symbolic links are not app test inputs: {path}")
            if path.is_file():
                files[path.relative_to(workspace).as_posix()] = path
        files.update(district_files(workspace))
    executables = binaries(tests_only) | {test["path"] for test in tests.values()}
    records = {}
    for name, path in files.items():
        if not safe_relative(name) or not path.is_file() or path.is_symlink():
            raise ValueError(f"Missing or invalid app test input: {path}")
        records[name] = {
            "bytes": path.stat().st_size,
            "sha256": digest(path),
            # Artifact transport loses filesystem modes; the inner tar restores these.
            "mode": 0o755 if name in executables else 0o644,
        }
    manifest = {"format": FORMAT, "commit": commit, "tests_only": tests_only, "tests": tests, "files": records}
    encoded = (json.dumps(manifest, indent=2, sort_keys=True) + "\n").encode()
    archive.parent.mkdir(parents=True, exist_ok=True)
    with tarfile.open(archive, "w:gz", compresslevel=1) as target:
        metadata = tarfile.TarInfo("manifest.json")
        metadata.size = len(encoded)
        metadata.mode = 0o644
        target.addfile(metadata, io.BytesIO(encoded))
        for name, path in files.items():
            entry = tarfile.TarInfo(name)
            entry.size = records[name]["bytes"]
            entry.mode = records[name]["mode"]
            with path.open("rb") as source:
                target.addfile(entry, source)
    print(f"App test bundle: {commit}, {len(tests)} tests, {len(records)} files, {archive.stat().st_size} compressed bytes")
    print(f"Manifest SHA256: {hashlib.sha256(encoded).hexdigest()}")
    for name, test in sorted(tests.items()):
        print(f"Test {name}: {test['path']} from {test['package']}, SHA256 {records[test['path']]['sha256']}")
    return manifest


def allowed(name: str, test_paths: set[str], tests_only: bool) -> bool:
    """Only the binaries, the cook, the district's own files and the tests with their symbols, each where the build
    put it; only the tests and their symbols if tests only."""
    if name in binaries(tests_only) or name in test_paths or name in map(symbols, test_paths):
        return True
    return not tests_only and (name.startswith(CONTENT + "/") or is_district_member(name))


def unpack(workspace: Path, archive: Path, commit: str) -> dict:
    target = workspace / "target"
    if target.exists():
        raise ValueError("App test inputs need a fresh checkout with no target/; refusing to mix builds")
    with tarfile.open(archive, "r:gz") as source:
        members = source.getmembers()
        if len({member.name for member in members}) != len(members):
            raise ValueError("Duplicate archive members")
        metadata = source.getmember("manifest.json")
        if not metadata.isfile() or metadata.size > 4 * 1024 * 1024:
            raise ValueError("Invalid app test manifest")
        with source.extractfile(metadata) as stream:
            encoded = stream.read()
            manifest = json.loads(encoded)
        if (manifest.get("format"), manifest.get("commit")) != (FORMAT, commit):
            raise ValueError("App test inputs belong to a different commit or format")
        records = manifest.get("files")
        tests = manifest.get("tests")
        tests_only = manifest.get("tests_only")
        if not isinstance(tests_only, bool):
            raise ValueError("The app test manifest must say whether it holds the tests only")
        if not isinstance(records, dict) or set(records) != {m.name for m in members if m.name != "manifest.json"}:
            raise ValueError("App test manifest and archive inventory differ")
        if not isinstance(tests, dict) or not tests:
            raise ValueError("The app test manifest names no test")
        test_paths = set()
        for name, test in tests.items():
            if (
                not isinstance(test, dict)
                or not re.fullmatch("[a-z0-9_]+", name)
                or not isinstance(test.get("path"), str)
                or PurePosixPath(test["path"]).parent != PurePosixPath(TESTS)
                or not safe_relative(test["path"])
                or not isinstance(test.get("package"), str)
                or not safe_relative(test["package"])
                or not (workspace / test["package"]).is_dir()
            ):
                raise ValueError(f"Invalid app test entry: {name}")
            test_paths.add(test["path"])
        executables = binaries(tests_only) | test_paths
        required = executables if tests_only else executables | {CONTENT + "/shared.spack"} | district_members()
        if not required.issubset(records):
            raise ValueError("Required app test inputs are missing")
        folded = [name.casefold() for name in records]
        if len(folded) != len(set(folded)):
            raise ValueError("Case-colliding app test inputs")
        for member in members:
            if member.name == "manifest.json":
                continue
            record = records[member.name]
            if (
                not isinstance(record, dict)
                or not safe_relative(member.name)
                or not allowed(member.name, test_paths, tests_only)
                or not member.isfile()
                or member.size != record.get("bytes")
                or record.get("mode") != (0o755 if member.name in executables else 0o644)
                or not re.fullmatch("[a-f0-9]{64}", record.get("sha256", ""))
            ):
                raise ValueError(f"Invalid app test input: {member.name}")
        target.mkdir()
        try:
            for member in members:
                if member.name == "manifest.json":
                    continue
                path = workspace / member.name
                path.parent.mkdir(parents=True, exist_ok=True)
                with source.extractfile(member) as src, path.open("xb") as dst:
                    shutil.copyfileobj(src, dst)
                record = records[member.name]
                if digest(path) != record["sha256"]:
                    raise ValueError(f"App test input checksum mismatch: {member.name}")
                path.chmod(record["mode"])
            if not tests_only:
                lay_out_district(workspace, records)
            (workspace / TMPDIR).mkdir(parents=True)
            (workspace / MANIFEST).write_bytes(encoded)
        except BaseException as error:
            try:
                shutil.rmtree(target)
            except FileNotFoundError:
                pass
            except OSError as cleanup:
                error.add_note(f"Could not remove {target}: {cleanup}")
            raise
    print(f"Verified app test inputs: {commit}, {len(tests)} tests, {len(records)} files")
    print(f"Manifest SHA256: {hashlib.sha256(encoded).hexdigest()}")
    return manifest


# libtest's last line, which a harness of the test's own (`harness = false`) doesn't print.
RESULT = re.compile(r"^test result: (\w+)\. (\d+) passed; (\d+) failed; \d+ ignored; \d+ measured; \d+ filtered out", re.M)
# libtest's options that take the next argument as their value: what follows them isn't a filter.
VALUED = {"--skip", "--format", "--color", "--logfile", "--test-threads", "--shuffle-seed", "-Z"}


def filters(arguments: list[str]) -> list[str]:
    """The filters among libtest's arguments: the names a run with `--exact` must each run one test of."""
    names, skip = [], False
    for argument in arguments:
        if skip:
            skip = False
        elif argument in VALUED:
            skip = True
        elif not argument.startswith("-"):
            names.append(argument)
    return names


def judged(status: int, output: str, arguments: list[str]) -> tuple[int, str | None]:
    """The run's status, and why a run that exited 0 still fails: libtest exits 0 when its filters match nothing,
    so a test renamed or removed would leave its step passing with nothing run (M6 Z3). A run that printed
    libtest's result must have run a test. Named --exact lanes require a successful summary with one test
    for each name. Custom harnesses run with --ignored without exact names and answer by their status."""
    if status != 0:
        return status, None
    names = filters(arguments)
    results = RESULT.findall(output)
    if "--exact" in arguments and names:
        if len(results) != 1:
            return 1, f"expected one complete libtest result for --exact {' '.join(names)}, found {len(results)}"
        verdict, _, failed = results[0]
        if verdict != "ok" or int(failed):
            return 1, f"libtest reported {verdict} with {failed} failed for --exact {' '.join(names)}"
    if not results:
        return (0, None) if "--ignored" in arguments else (1, "custom app harness needs --ignored")
    ran = sum(int(passed) + int(failed) for _, passed, failed in results)
    if ran == 0:
        return 1, f"ran no test: no test matches {' '.join(names) or 'the arguments'}"
    # With only skips there is no name to count: every test but those runs.
    if "--exact" in arguments and names and ran != len(names):
        return 1, f"ran {ran} test(s) for the {len(names)} name(s) it was given with --exact: {' '.join(names)}"
    return status, None


def run(workspace: Path, name: str, arguments: list[str]) -> int:
    """Runs the unpacked test `name` from its package's directory, as `cargo test` does, echoing its output, and
    returns its status, or a failure if it ran fewer tests than it was asked to ([`judged`])."""
    tests = json.loads((workspace / MANIFEST).read_text())["tests"]
    if name not in tests:
        raise ValueError(f"No app test named {name}; the inputs hold {', '.join(sorted(tests))}")
    test = tests[name]
    print(f"Running {test['path']} from {test['package']} {' '.join(arguments)}", flush=True)
    with subprocess.Popen(
        [workspace / test["path"], *arguments], cwd=workspace / test["package"], stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace",
    ) as process:
        lines = []
        for line in process.stdout:
            lines.append(line)
            print(line, end="", flush=True)
    status = process.returncode
    # A test killed by a signal fails as a shell reports it.
    status, why = judged(128 - status if status < 0 else status, "".join(lines), arguments)
    if why:
        print(f"::error::{name} {why}", flush=True)
    return status


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    create_command = commands.add_parser("create")
    create_command.add_argument("--archive", required=True, type=Path)
    create_command.add_argument("--commit", required=True)
    create_command.add_argument("--messages", required=True, type=Path, nargs="+")
    create_command.add_argument("--tests-only", action="store_true", help="the test executables alone")
    create_command.add_argument("--symbols", action="store_true", help="each test executable's PDB too")
    unpack_command = commands.add_parser("unpack")
    unpack_command.add_argument("--archive", required=True, type=Path)
    unpack_command.add_argument("--commit", required=True)
    run_command = commands.add_parser("run")
    run_command.add_argument("test")
    run_command.add_argument("arguments", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    workspace = Path.cwd()
    if args.command == "run":
        arguments = args.arguments[1:] if args.arguments[:1] == ["--"] else args.arguments
        return run(workspace, args.test, arguments)
    verify_checkout(args.commit)
    if args.command == "create":
        create(workspace, args.archive, args.commit, args.messages, args.tests_only, args.symbols)
    else:
        unpack(workspace, args.archive, args.commit)
    return 0


if __name__ == "__main__":
    sys.exit(main())
