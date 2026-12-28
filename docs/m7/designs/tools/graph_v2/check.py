#!/usr/bin/env python3
"""Reproduce the M6 graph failure and run both profiles on source and archived v8."""
from pathlib import Path
import argparse
import re
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import m7
import m7_frozen_graphs as graph
from m7_check import HISTORICAL, DEVELOPMENT, LINE47, PINS, SOURCE_PINS


EXPORT = "graph::v2_tests::v8_handoff::export_v8"
REPLAY = "graph::v2_tests::v8_handoff::read_v8"


def resolve_commit(repo, rev):
    """Resolve any Git ref/tag/rev safely to a validated hex commit SHA."""
    if not rev or not rev.strip():
        raise ValueError("revision cannot be empty")
    oid = subprocess.check_output(
        ["git", "--no-replace-objects", "--no-lazy-fetch", "-C", str(repo),
         "rev-parse", "--verify", "--end-of-options", f"{rev}^{{commit}}"],
        env=m7.git_env(), text=True, stderr=subprocess.PIPE,
    ).strip()
    if not re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", oid):
        raise ValueError(f"cannot resolve commit OID for {rev!r}: {oid!r}")
    return oid


def snapshot(repo, root, pin):
    oid = resolve_commit(repo, pin)
    tree = root / oid
    tree.mkdir()
    tar = root / "source.tar"
    subprocess.run(["git", "--no-replace-objects", "--no-lazy-fetch", "-C", str(repo),
                    "archive", "-o", str(tar), oid], env=m7.git_env(), check=True)
    subprocess.run(["tar", "-xf", str(tar)], cwd=tree, check=True)
    tar.unlink()
    return tree


def add_probe(tree):
    source = tree / graph.SOURCE
    shutil.copyfile(HERE / "v8_handoff.rs", source.with_name("v8_handoff.rs"))
    with source.open("a", encoding="utf-8") as file:
        file.write('\n#[path = "v8_handoff.rs"]\nmod v8_handoff;\n')


def test(tree, archives, release, cases, *, failure=False, toolchain="+1.99.0", jobs=3,
         exhaustive=False):
    env = dict(m7.git_env(), CARGO_NET_OFFLINE="true", CARGO_TARGET_DIR=str(tree / "target"),
               CARGO_INCREMENTAL="0", M7_GRAPH_ARCHIVES=str(archives))
    if exhaustive:
        env["M7_GRAPH_EXHAUSTIVE"] = "1"
    args = ["cargo", *([toolchain] if toolchain else []), "test", "--frozen", "-j", str(jobs),
            "-p", "sapphire_body_pose", "--lib"]
    if release:
        args.append("--release")
    args += ["--", "--exact", "--test-threads=1", *cases]
    if EXPORT in cases or REPLAY in cases:
        args += ["--include-ignored", "--nocapture"]
    result = subprocess.run(args, cwd=tree, env=env, stdout=subprocess.PIPE, text=True)
    status = 101 if failure else 0
    summary = "FAILED. 0 passed; 1 failed" if failure else f"ok. {len(cases)} passed; 0 failed"
    if (result.returncode != status or f"test result: {summary}; 0 ignored;" not in result.stdout
            or any(f"test {name} ... " not in result.stdout for name in cases)):
        print(result.stdout, file=sys.stderr)
        raise ValueError(f"unexpected test result for {tree.name} release={release} {cases}")
    return result.stdout


def run(repo, root, *, line47=False, expect_fixed=False, rev=None, toolchain="+1.99.0", jobs=3,
        exhaustive=False):
    rows = graph.records()
    target_rev = rev or (LINE47 if line47 else DEVELOPMENT)
    if expect_fixed:
        graph.check(repo, (resolve_commit(repo, target_rev),), expect_fixed=True)
    else:
        graph.check(repo, SOURCE_PINS[:SOURCE_PINS.index(LINE47) + 1] if line47 else PINS)
    archives = root / "v8"
    archives.mkdir()
    with tempfile.TemporaryDirectory(dir=root) as writer:
        tree = snapshot(repo, Path(writer), HISTORICAL)
        add_probe(tree)
        test(tree, archives, False, [EXPORT], toolchain=toolchain, jobs=jobs, exhaustive=exhaustive)
        graph.verify_archives(archives, rows)
        print("Seven historical v8 archive hashes match.", flush=True)
    tree = snapshot(repo, root, target_rev)
    print(f"Testing {tree.name}", flush=True)
    if expect_fixed:
        # Upstream v0.3.0+ dual-mode: skip pre-patch BEFORE SHA check and verify unmodified
        # dev and release both pass 7/7 against the historical v8 archives.
        add_probe(tree)
        for release in (False, True):
            output = test(tree, archives, release, [graph.TEST, REPLAY],
                          toolchain=toolchain, jobs=jobs, exhaustive=exhaustive)
            graph.verify_pass(output, rows)
            graph.verify_playback(output, rows)
            graph.verify_archives(archives, rows)
            print(("Release" if release else "Dev") + " passed unmodified on fresh compiles and historical archives.")
        return
    test(tree, archives, False, [graph.TEST], toolchain=toolchain, jobs=jobs)
    graph.verify_failure(
        test(tree, archives, True, [graph.TEST], failure=True, toolchain=toolchain, jobs=jobs),
        rows,
    )
    print("Reproduced stock dev success and the seven stock release mismatches.", flush=True)
    graph.apply_patch(tree)
    add_probe(tree)
    for release in (False, True):
        output = test(tree, archives, release, [graph.TEST, REPLAY],
                      toolchain=toolchain, jobs=jobs, exhaustive=exhaustive)
        graph.verify_pass(output, rows)
        graph.verify_playback(output, rows)
        graph.verify_archives(archives, rows)
        print(("Release" if release else "Dev") + " passed on fresh compiles and historical archives.")
    print("The release-tag qualification remains open.")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--engine", type=Path, required=True, help="trusted local Sapphire Git repository")
    cli.add_argument("--line47", action="store_true", help="test 4aee1aae against the historical archives")
    cli.add_argument("--expect-fixed", action="store_true",
                     help="verify upstream v0.3.0+ passes 7/7 in release without patching")
    cli.add_argument("--rev", default=None,
                     help="target Git commit/tag to test (e.g. v0.3.0 with --expect-fixed)")
    cli.add_argument("--exhaustive", action="store_true",
                     help="run full 11,004-prefix byte truncation sweep instead of structural cutpoints")
    cli.add_argument("--toolchain", default="+1.99.0", help="rustup toolchain selector (empty for default)")
    cli.add_argument("--jobs", "-j", type=int, default=3, help="Cargo parallel build jobs")
    args = cli.parse_args()
    with tempfile.TemporaryDirectory(prefix="m7-graph-") as scratch:
        run(args.engine.resolve(), Path(scratch), line47=args.line47,
            expect_fixed=args.expect_fixed, rev=args.rev, toolchain=args.toolchain,
            jobs=args.jobs, exhaustive=args.exhaustive)
