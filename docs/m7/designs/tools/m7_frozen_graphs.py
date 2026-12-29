"""Check the two independent halves of the A5c reproduction without invoking Cargo."""
import argparse
from hashlib import sha256
from pathlib import Path
import csv
import io
import re
import subprocess
import sys
import tempfile

if __package__:
    from . import m7
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7


HERE = Path(__file__).resolve().parent / "graph_v2"
SOURCE = "crates/sapphire_body_pose/src/graph/v2_tests.rs"
SUPPORT = "crates/sapphire_body_pose/tests/support/humanoid.rs"
FIXTURES = "crates/sapphire_body_pose/tests/fixtures/graphs"
TEST = "graph::v2_tests::every_frozen_graph_plays_what_version_1_played"
BEFORE = "b206e6a8224d7e9626198c03c6186cf7083da19759e9f219b81a1ca2f62f1ce7"
AFTER = "be02071ab76ca8b4d14b121379f6745230dbd1772b0144b0e33896e84f24e642"
PATCH = "205d50fa90613d929168868ea950fa2f2d4b35337e7817f497fb6c1a4cd7a593"
SCRIPT = "2c9df1df7a5880e10ed3d29c6ecd1f9b7d7ca4b34daaf4b9b53bebefd31348b8"
# The same session at v0.3.0: 381c0cffa moved the pose types to their own crate, which changed the
# file's `use` lines and nothing else.
FIXED_SCRIPT = "f8e2839d8b4324eb31b75a2c3d2400a06828ea1f28b1fdc48a5005a38614cb6a"
TREE = "b80cba5a952c60ca3f7c68defe48ec98975bad52"
RECORD = "d047d772ec668c321ed0602a22624a21ab159b62dbc97b21cf158dc2d95f8d61"


def require(condition, message):
    if not condition:
        raise ValueError(f"A5c: {message}")


def records():
    raw = (HERE / "v8_arm64.csv").read_bytes()
    require(sha256(raw).hexdigest() == RECORD, "changed native observations")
    return list(csv.DictReader(io.StringIO(raw.decode("ascii"))))


def check_sources(source, support, rows):
    # Compare every row by position. The seven v1 pairs have no embedded graph names.
    names = re.search(r'pub const FROZEN: \[&str; 7\] = \[(.*?)\];', support)
    pins = re.search(r'const PLAYED: \[\(u64, u64\); 7\] = \[(.*?)\];', source, re.S)
    require(names and pins, "missing graph order or v1 digests")
    names = re.findall(r'"(\w+)"', names[1])
    pairs = re.findall(r'\(0x([0-9a-f]{16}), 0x([0-9a-f]{16})\)', pins[1].replace("_", ""))
    require(len(rows) == len(names) == len(set(names)) == len(pairs) == 7, "incomplete graph set")
    require(names == [row["name"] for row in rows], "graph order changed")
    require(pairs == [(r["fixed"], r["presentation"]) for r in rows], "v1 digests changed")
    require(all(r["presentation"] != r["stock_release"] for r in rows), "expected seven release differences")


def apply_patch(tree):
    """Only for a scratch copy. Verify both sides of the single test-only edit."""
    source = tree / SOURCE
    diff = (HERE / "state-label.patch").read_bytes()
    require(sha256(diff).hexdigest() == PATCH, "unexpected patch")
    require(sha256(source.read_bytes()).hexdigest() == BEFORE, "unexpected original source")
    subprocess.run(["git", "apply", "--whitespace=error-all", "-"], cwd=tree,
                   input=diff, check=True, env=m7.git_env())
    require(sha256(source.read_bytes()).hexdigest() == AFTER, "unexpected patched source")


def check_fixed_source(source_text, pin):
    """Structural verification for --expect-fixed (tolerant of comments/formatting in v0.3.0+)."""
    require("player.label(" in source_text, f"missing player.label(...) fix at {pin}")
    require(".state().to_string()" not in source_text,
            f"release-divergent .state().to_string() still present at {pin}")


def check_session(script, tree, pin, *, expect_fixed=False):
    known = (SCRIPT, FIXED_SCRIPT) if expect_fixed else (SCRIPT,)
    require(sha256(script).hexdigest() in known and tree == TREE, f"session or inputs changed at {pin}")


def check(repo, pins, *, expect_fixed=False):
    require(pins, "no engine revisions supplied")
    rows = records()
    for pin in pins:
        def git(*args):
            return subprocess.check_output(
                ["git", "--no-replace-objects", "--no-lazy-fetch", "-C", str(repo), *args],
                env=m7.git_env(), stderr=subprocess.PIPE)
        source = git("cat-file", "blob", f"{pin}:{SOURCE}")
        script = git("cat-file", "blob", f"{pin}:{SUPPORT}")
        tree = git("rev-parse", "--verify", f"{pin}:{FIXTURES}").decode("ascii").strip()
        source_text = source.decode("utf-8")
        if expect_fixed:
            check_fixed_source(source_text, pin)
        else:
            require(sha256(source).hexdigest() == BEFORE, f"test changed at {pin}")
        check_session(script, tree, pin, expect_fixed=expect_fixed)
        check_sources(source_text, script.decode("utf-8"), rows)
    if expect_fixed:
        print(f"A5c fix already landed on all {len(pins)} revisions. Seven v1 digest pairs preserved. "
              "Offline source checks only. Verify release playback passes 7/7.")
        return
    with tempfile.TemporaryDirectory(prefix="m7-a5c-") as scratch:
        path = Path(scratch) / SOURCE
        path.parent.mkdir(parents=True)
        path.write_bytes(source)
        apply_patch(Path(scratch))
        check_sources(path.read_text(encoding="utf-8"), script.decode(), rows)
    print(f"A5c patch applies to all {len(pins)} pinned sources. Seven v1 digest pairs preserved. "
          "Offline source checks only. Retest both profiles on the release tag.")


def verify_failure(output, rows):
    """Accept only the known failure, including all fixed and presentation digests."""
    def pairs(column):
        return str([(int(row["fixed"], 16), int(row[column], 16)) for row in rows])

    require(f"test {TEST} ... FAILED" in output, "stock release did not fail the intended test")
    require(re.findall(r"^ *(?:left|right): (.*)$", output, re.M) ==
            [pairs("stock_release"), pairs("presentation")], "unexpected stock mismatch")


def verify_pass(output, rows):
    """Verify fixed upstream release passes the frozen graph test for all 7 graphs."""
    require(len(rows) == 7, "incomplete graph set")
    require(f"test {TEST} ... ok" in output, "fixed release did not pass the frozen graph test")
    require(f"test {TEST} ... FAILED" not in output, "unexpected failure in fixed release output")


def verify_archives(folder, rows):
    require(sorted(p.name for p in folder.iterdir()) == sorted(row["name"] + ".sgraph" for row in rows),
            "archive inventory differs")
    for row in rows:
        data = (folder / (row["name"] + ".sgraph")).read_bytes()
        require(len(data) == int(row["bytes"]) and sha256(data).hexdigest() == row["sha256"],
                f'other v8 archive for {row["name"]}')


def verify_playback(output, rows):
    actual = re.findall(r"M7v8 ([^\n]*)", output)
    expected = [" ".join(row[key] for key in ("name", "bytes", "frames", "fixed", "presentation"))
                for row in rows]
    require(actual == expected, "missing, changed or reordered archive playback")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--engine", required=True, type=Path, help="local Git checkout containing the pinned revisions")
    parser.add_argument("--rev", action="append", required=True, metavar="REV", help="commit SHA to verify (repeatable)")
    parser.add_argument("--expect-fixed", action="store_true",
                        help="verify revisions where state-label.patch has already landed (e.g. v0.3.0+)")
    args = parser.parse_args(argv)
    try:
        check(args.engine.expanduser().resolve(), tuple(args.rev), expect_fixed=args.expect_fixed)
    except (OSError, ValueError, subprocess.SubprocessError) as exc:
        parser.error(str(exc))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
