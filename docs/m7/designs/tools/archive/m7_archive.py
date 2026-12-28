#!/usr/bin/env python3
"""Verify frozen ARM64 archive observations or compare a trusted native probe.

The capture contains two complete reports in historical then development order.
The benchmark and development revisions reproduce the same second report.
A native rerun reads the chosen immutable Git tree into a private temporary
directory and supplies three independently checked short segments on stdin, with
the version numbers that the capture used.
"""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
from struct import pack
import subprocess
import sys
from tempfile import TemporaryDirectory


HERE = Path(__file__).resolve().parent
TOOLS = HERE.parent
SOURCE = "c7b6e21bd459ec7bf7ee8a864cf1fd2ee83e30bff9263f925b03a94beffc7084"
CAPTURE = "1eb19dedf3563e61e45cef8bfdb3488a33e6a856b84b7ae9acf93f4f7bcf667d"
ORDER = ("historical", "development")
BLOCK = 65536
U32_MAX = (1 << 32) - 1
U64_MAX = (1 << 64) - 1


def framed_bound(raw):
    """Sum libzstd 1.5.7 ZSTD_COMPRESSBOUND over separate blocks of one segment."""
    if type(raw) is not int or not 0 < raw <= U64_MAX:
        raise ValueError("invalid segment extent")
    full, tail = divmod(raw, BLOCK)
    # No frame for an empty tail. ZSTD_COMPRESSBOUND's margin applies below 128 KiB.
    stored = full * 65824
    if tail:
        stored += tail + (tail >> 8) + ((131072 - tail) >> 11)
    if stored > U64_MAX:
        raise OverflowError("framed extent exceeds u64")
    return stored


def check_caps(batch_cap, terminal_cap):
    if (type(batch_cap) is not int or not 31 <= batch_cap <= U32_MAX
            or type(terminal_cap) is not int or not 0 <= terminal_cap <= U32_MAX):
        raise ValueError("missing or invalid profile caps")


def cut_reservation(controls, segments, batch_cap, terminal_cap):
    """Safe payload bounds without a fixed cut schedule. Segments is an upper limit."""
    check_caps(batch_cap, terminal_cap)
    if (type(controls) is not int or not 0 <= controls <= U64_MAX
            or type(segments) is not int or not 1 <= segments <= max(controls, 1)
            or controls > 864000 * segments):
        raise ValueError("inconsistent control and segment limits")
    raw = controls * (12 + batch_cap) + 188 * segments + 12 + terminal_cap
    # The codec adds floor(n/256), plus 32 per full frame and <=63 per tail.
    stored = raw + raw // 256 + (raw // BLOCK) * 32 + segments * 63
    if stored > U64_MAX:
        raise OverflowError("run exceeds u64")
    return raw, stored


def reservation(counts, batch_cap, terminal_cap):
    """Raw and framed payload bounds for a frozen sequence of segment counts.

    Caps exclude enclosing lengths and digests. Counts include every cut.
    Only an empty run can have a zero-length segment.
    """
    check_caps(batch_cap, terminal_cap)
    if not isinstance(counts, (tuple, list)) or not counts:
        raise ValueError("missing terminal")
    raw = stored = 0
    for index, count in enumerate(counts, 1):
        if type(count) is not int or not 0 <= count <= 864000 or (not count and len(counts) != 1):
            raise ValueError("invalid segment count")
        size = 188 + count * (12 + batch_cap)
        if index == len(counts):
            size += 12 + terminal_cap
        raw += size
        stored += framed_bound(size)
        if max(raw, stored) > U64_MAX:
            raise OverflowError("run exceeds u64")
    return raw, stored


def pinned(name, digest):
    path = HERE / name
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 32768:
        raise ValueError(f"expected a small regular file at {path}")
    data = path.read_bytes()
    if sha256(data).hexdigest() != digest:
        raise ValueError(f"{name} SHA-256 mismatch")
    return data


def check():
    """Return the exact per-pin stdout. No native build or execution."""
    pinned("m7_archive.rs", SOURCE)
    lines = pinned("m7_archive_arm64.txt", CAPTURE).splitlines(keepends=True)
    if len(lines) != 14:
        raise ValueError("expected two seven-line ARM64 archive reports")
    return dict(zip(ORDER, (b"".join(lines[:7]), b"".join(lines[7:]))))


def vectors():
    if __package__ and "." in __package__:
        from .. import test_m7_handoff as t
    else:
        import test_m7_handoff as t
    first = t.segment(0, t.TRACE[:2], 4)
    last = t.segment(2, t.TRACE[2:], 15, first[-32:], t.TERMINAL)
    empty = t.segment(0, (), 4, terminal=())
    t.verify((first, last), t.Manifest(last[-32:]))
    t.verify((empty,), t.Manifest(empty[-32:], 0, 1, terminal=()))

    def captured(part, previous=t.ZERO):
        """The capture predates SREPLAY 6. Restore its version words, link and seal."""
        body = part[:8] + pack("<III", 5, 2, 11) + part[20:116] + previous + part[148:-32]
        return body + t.short_root(b"SREPLAY5" + body)

    head = captured(first)
    return head + captured(last, head[-32:]) + captured(empty)


def parse_cargo_rlibs(stdout):
    """Extract unambiguous crate-name -> .rlib paths from `cargo --message-format=json`."""
    rlibs = {}
    for line in stdout.splitlines():
        if not line.strip():
            continue
        msg = json.loads(line)
        if msg.get("reason") != "compiler-artifact":
            continue
        target_info = msg.get("target") or {}
        if "lib" not in target_info.get("kind", ()) and "rlib" not in target_info.get("kind", ()):
            continue
        crate_name = target_info.get("name", "").replace("-", "_")
        for filename in msg.get("filenames", ()):
            if filename.endswith(".rlib"):
                if crate_name in rlibs and rlibs[crate_name] != Path(filename):
                    raise ValueError(f"ambiguous .rlib artifact for crate {crate_name}")
                rlibs[crate_name] = Path(filename)
    return rlibs


def build(engine, pin, root):
    """Compile trusted pinned sources in a new, private directory."""
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.pop("ZSTD_SYS_USE_PKG_CONFIG", None)
    env.update(CARGO_INCREMENTAL="0", CARGO_PROFILE_DEV_DEBUG="0")
    tree = root / "source"
    tree.mkdir()
    snapshot = root / "source.tar"
    subprocess.run(["git", "--no-replace-objects", "--no-lazy-fetch", "-C", engine,
                    "archive", "--format=tar", "-o", snapshot, pin], env=env, check=True)
    subprocess.run(["tar", "-xf", snapshot], cwd=tree, check=True)
    target = root / "cargo"
    proc = subprocess.run(
        ["cargo", "+1.99.0", "build", "--frozen", "--message-format=json", "--lib",
         "-p", "sapphire_replay", "--target-dir", target],
        cwd=tree, env=env, capture_output=True, text=True, check=True,
    )
    rlibs = parse_cargo_rlibs(proc.stdout)
    deps = target / "debug/deps"
    runner = root / "probe"
    rust = ["rustc", "+1.99.0", "--edition", "2024", "-O", "-L", f"dependency={deps}"]
    for name in ("sapphire_core", "sapphire_gameplay", "sapphire_replay",
                 "xxhash_rust", "blake3", "zstd_safe"):
        library = rlibs.get(name)
        if library is None:
            raise ValueError(f"missing .rlib artifact for {name} in cargo JSON output")
        rust.extend(["--extern", f"{name}={library}"])
    subprocess.run([*rust, HERE / "m7_archive.rs", "-o", runner], cwd=tree, env=env, check=True)
    return runner


def compare(engine, runner, revision):
    if __package__ and "." in __package__:
        from .. import m7_check, m7_replays
    else:
        import m7_check
        import m7_replays
    pin = {"historical": m7_check.HISTORICAL, "benchmark": m7_check.BENCHMARK,
           "development": m7_check.DEVELOPMENT}[revision]
    expected = check()["development" if revision == "benchmark" else revision]
    print(f"Comparing {revision} against Git objects at {pin}.")
    inputs = m7_replays.archive(engine, pin)
    if m7_replays.validate(inputs, m7_check.REPLAYS[pin]) != 90558:
        raise ValueError("unexpected replay tick count")
    with TemporaryDirectory(prefix="m7-archive-") as tmp:
        if runner is None:
            runner = build(engine, pin, Path(tmp))
        root = Path(tmp) / "fixtures"
        root.mkdir()
        for name, data in inputs.items():
            (root / name).write_bytes(data)
        result = subprocess.run([runner.resolve(), root], cwd=root, input=vectors(), capture_output=True)
        if result.returncode or result.stderr:
            detail = result.stderr.decode(errors="replace").strip()
            raise ValueError(f"archive probe failed ({result.returncode}) {detail}")
        if {p.name for p in root.iterdir()} != inputs.keys() or any(
                (root / key).is_symlink() or (root / key).read_bytes() != data
                for key, data in inputs.items()):
            raise ValueError("archive probe changed its inputs")
        if result.stdout != expected:
            raise ValueError(f"{revision} archive probe differs from the ARM64 capture")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=Path, help="local Git repository with the chosen M6 pin")
    native = parser.add_mutually_exclusive_group()
    native.add_argument("--runner", type=Path, help="trusted ARM64 archive probe for that pin")
    native.add_argument("--build", action="store_true", help="build a trusted M6 pin offline in scratch")
    parser.add_argument("--revision", choices=("historical", "benchmark", "development"))
    args = parser.parse_args()
    try:
        if any(vars(args).values()):
            if not (args.engine and args.revision and (args.build or args.runner)):
                parser.error("native comparison requires --engine, --revision and --build or --runner")
            compare(args.engine, args.runner, args.revision)
            print(f"{args.revision} ARM64 native archive report matched.")
        else:
            for revision, report in check().items():
                print(revision)
                print(report.decode("ascii"), end="")
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    sys.path.insert(0, str(TOOLS))
    main()
