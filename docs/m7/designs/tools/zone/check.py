#!/usr/bin/env python3
"""Run the S28 Zone handoff regression against trusted, already local M6 objects."""

import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
if __package__ and "." in __package__:
    from ..m7_check import DEVELOPMENT, PINS
else:
    if not __package__:
        sys.path.insert(0, str(HERE.parent))
    from m7_check import DEVELOPMENT, PINS

BAKED = "crates/sapphire_gameplay/baked/zones"
CART = "content/zones/proving_ground/cart_yard.encounter.ron"
REQUIRED = [
    "a_version_29_zone_upgrades_to_one_without_floaters",
    "a_version_30_zone_upgrades_to_one_without_froxels",
    "every_shipped_zones_simulation_digest_holds",
    "the_list_is_every_shipped_zone",
    "retained_zone_cooks",
    "v31_froxel_share",
]


def verify_output(version, stdout):
    if type(version) is not int or version not in range(29, 29 + len(PINS)):
        raise ValueError("unregistered gameplay pin")
    expected = [f"{version} proving_ground a718805421f1f279", f"{version} proving_hub f86cfde088b0ae1b"]
    if stdout.splitlines() != expected:
        raise ValueError(f"unexpected gameplay digests for v{version}: {stdout!r}")
    print(stdout, end="", flush=True)


def build_probe(git, env, root, folder, pin, version, *, toolchain="+1.99.0", jobs=3):
    # Let Cargo resolve this revision's dependencies. An rlib filename alone
    # cannot identify the rest of the feature- and profile-specific build.
    with tempfile.TemporaryDirectory(prefix=f"gameplay-{version}-", dir=root) as tmp:
        tree = Path(tmp)
        target = tree / "target"
        archive = tree / "source.tar"
        subprocess.run([*git, "archive", "-o", archive, pin], env=env, check=True)
        subprocess.run(["tar", "-xf", archive], cwd=tree, check=True)
        archive.unlink()
        probe = tree / "crates/sapphire_gameplay/src/bin/m7_zone_probe.rs"
        probe.parent.mkdir(exist_ok=True)
        shutil.copyfile(HERE / "verify_gameplay.rs", probe)
        shutil.copytree(folder, tree / "cases" / str(version))
        cargo = ["cargo", *([toolchain] if toolchain else []), "run", "--frozen", "-j", str(jobs),
                 "-p", "sapphire_gameplay", "--bin", "m7_zone_probe", "--", str(version)]
        result = subprocess.run(
            cargo,
            cwd=tree, env=dict(env, CARGO_TARGET_DIR=str(target), CARGO_PROFILE_DEV_DEBUG="0"),
            check=True, stdout=subprocess.PIPE, text=True)
        verify_output(version, result.stdout)


def run(engine, root, gameplay, *, build_gameplay=False, toolchain="+1.99.0", jobs=3,
        allow_extra_tests=False):
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(CARGO_NET_OFFLINE="true", CARGO_INCREMENTAL="0", CARGO_PROFILE_TEST_DEBUG="0",
               CARGO_TARGET_DIR=str(root / "target"))
    git = ["git", "--no-replace-objects", "--no-lazy-fetch", "-C", engine]
    tree = root / "source"
    tree.mkdir()
    snapshot = root / "source.tar"
    subprocess.run([*git, "archive", "-o", snapshot, DEVELOPMENT, "Cargo.lock", "*.toml",
                    "*.rs", "crates/sapphire_zone/testdata", "content/zones/*/*.zone.ron"],
                   env=env, check=True)
    subprocess.run(["tar", "-xf", snapshot], cwd=tree, check=True)
    shutil.copyfile(HERE / "zone_handoff.rs", tree / "crates/sapphire_zone/tests/zone_handoff.rs")
    for version, pin in enumerate(PINS, 29):
        folder = tree / "cases" / str(version)
        folder.mkdir(parents=True)
        paths = [f"{BAKED}/{stem}.{ext}" for stem in ("proving_ground", "proving_hub")
                 for ext in ("szone", "scol", "snav")]
        for path in [*paths, CART, CART + ".meta"]:
            data = subprocess.check_output([*git, "cat-file", "blob", f"{pin}:{path}"], env=env)
            (folder / Path(path).name).write_bytes(data)
        if build_gameplay:
            build_probe(git, env, root, folder, pin, version, toolchain=toolchain, jobs=jobs)
        elif gameplay:
            library = gameplay[version - 29].resolve(strict=True)
            probe = root / "verify_gameplay"
            try:
                rustc = ["rustc", *([toolchain] if toolchain else []), "--edition", "2024", "-L",
                         f"dependency={library.parent}", "--extern", f"sapphire_gameplay={library}",
                         HERE / "verify_gameplay.rs", "-o", probe]
                subprocess.run(rustc, cwd=tree, env=env, check=True)
            except subprocess.CalledProcessError as exc:
                raise ValueError(f"cannot link v{version} gameplay library {library}. "
                                 "Retry with --build-gameplay for isolated builds.") from exc
            result = subprocess.run([probe, str(version)], cwd=tree, env=env, check=True,
                                    stdout=subprocess.PIPE, text=True)
            verify_output(version, result.stdout)

    cargo = ["cargo", *([toolchain] if toolchain else []), "test", "--frozen", "-j", str(jobs),
             "-p", "sapphire_zone", "--tests", "--", "--test-threads=1", "--nocapture"]
    result = subprocess.run(cargo, cwd=tree, env=env, stdout=subprocess.PIPE, text=True)
    if result.returncode:
        print(result.stdout, file=sys.stderr)
        result.check_returncode()
    return verify_report(result.stdout, allow_extra_tests=allow_extra_tests)


def verify_report(output, *, allow_extra_tests=False):
    # --nocapture prints the first observation on the test's status line
    # and the terminal "ok" after the last observation. Parse dynamically
    # until the terminal "ok" line so added v32 rows never desync parsing.
    names = ["cooked::tests::" + n for n in REQUIRED[:2]] + REQUIRED[2:]
    passed, seen, rows = [], set(), []
    lines = iter(output.splitlines())
    for line in lines:
        if line.startswith("test result:"):
            summary = re.fullmatch(
                r"test result: ok\. ([1-9][0-9]*) passed; 0 failed; 0 ignored;"
                r"(?: 0 measured; 0 filtered out; finished in [0-9]+(?:\.[0-9]+)?s)?", line)
            if not summary:
                raise ValueError(f"invalid native result: {line}")
            passed.append(int(summary[1]))
        elif line.startswith("test "):
            name, sep, status = line[5:].partition(" ... ")
            if name == "retained_zone_cooks" and re.match(r"v\d+ ", status):
                rows.append(status)
                status = ""
                for nxt in lines:
                    if nxt == "ok":
                        status = "ok"
                        break
                    if "proving_" in nxt or "digest=" in nxt:
                        rows.append(nxt)
                    else:
                        status = nxt
                        break
            if not sep or status != "ok" or name in seen:
                raise ValueError(f"missing, failed or duplicate native test: {line}")
            seen.add(name)
        elif "proving_" in line or "digest=" in line:
            rows.append(line)
    if allow_extra_tests:
        if len(passed) < 4 or sum(passed) < 237 or min(passed) < 1:
            raise ValueError(f"unexpected unit and integration suite counts: {passed}")
    elif sorted(passed) != [1, 2, 2, 232]:
        raise ValueError(f"unexpected unit and integration suite counts: {passed}")
    if not seen.issuperset(names):
        raise ValueError(f"missing native tests: {sorted(set(names) - seen)}")
    report = "\n".join([*rows, "PASS 235 upstream + 2 handoff tests", ""])
    if not allow_extra_tests and (len(rows) != 6 or report != (HERE / "zone_arm64.txt").read_text()):
        raise ValueError(f"Zone handoff differs from the recorded run: {rows}")
    if allow_extra_tests and len(rows) < 6:
        raise ValueError(f"Zone handoff missing expected observations: {rows}")
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=Path, required=True, help="trusted Sapphire Git repository")
    parser.add_argument("--toolchain", default="+1.99.0", help="rustup toolchain selector (empty for default)")
    parser.add_argument("--jobs", "-j", type=int, default=3, help="Cargo parallel build jobs")
    parser.add_argument("--allow-extra-tests", action="store_true",
                        help="allow additional v32 tests/observations beyond the pinned v29-v31 suite")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--build-gameplay", action="store_true",
                       help="also build and check gameplay in a fresh temporary archive per pin")
    group.add_argument("--gameplay", type=Path, nargs=3, metavar=("V29", "V30", "V31"),
                       help="also check three trusted sapphire_gameplay rlibs in pin order")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="m7-zone-") as tmp:
        report = run(args.engine.resolve(), Path(tmp), args.gameplay,
                     build_gameplay=args.build_gameplay, toolchain=args.toolchain,
                     jobs=args.jobs, allow_extra_tests=args.allow_extra_tests)
    print(report, end="")
