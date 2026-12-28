#!/usr/bin/env python3
"""Build the optional sharp-box differential from a local pinned M6 export."""
import argparse
import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

PIN = "a73ae4fcc6ec799488fe037bdacd6dceb476742e"
REFERENCE = "a6981049890158e9eb7cbbe5200e9a30877ea92ed1b9d1cb2dd420b0df3c9da6"
HERE = Path(__file__).resolve().parent


def check_counts(data):
    expected = (HERE / "reference.txt").read_bytes()
    if hashlib.sha256(expected).hexdigest() != REFERENCE:
        raise SystemExit("reference.txt SHA-256 mismatch")
    if data != expected:
        raise SystemExit("Counts differ from the ARM64 reference.")


def run(repo, root):
    # Source and manifests only. No game content, existing build or working-tree changes.
    archive = root / "source.tar"
    subprocess.run(["git", "--no-replace-objects", "-C", repo, "archive", "--format=tar",
                    "-o", archive, PIN, "Cargo.lock", ".cargo/config.toml", "*Cargo.toml", "*.rs"],
                   check=True, env=dict(os.environ, GIT_NO_LAZY_FETCH="1"))
    subprocess.run(["tar", "-xf", archive, "-C", root], check=True)
    # Place the diagnostic next to the unmodified library in the temporary export.
    # Both halves then use the exact same glam instance and target flags.
    binary = root / "crates/sapphire_physics/src/bin/sharp"
    binary.mkdir(parents=True)
    for name in ("main.rs", "compat.rs"):
        shutil.copyfile(HERE / name, binary / name)
    subprocess.run(["rustup", "run", "1.99.0", "cargo", "build", "--frozen", "--profile", "tools",
                    "-j", "2", "-p", "sapphire_physics", "--bin", "sharp", "--target-dir", root / "target"],
                   cwd=root, check=True)
    result = subprocess.run([root / "target/tools/sharp"], cwd=root, check=True, stdout=subprocess.PIPE)
    sys.stdout.buffer.write(result.stdout)
    check_counts(result.stdout)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("engine", type=Path)
    args = parser.parse_args(argv)
    if sys.platform != "darwin" or platform.machine() != "arm64":
        raise SystemExit("This reference requires native macOS arm64.")
    with tempfile.TemporaryDirectory(prefix="sharp-m6-") as scratch:
        run(args.engine.resolve(), Path(scratch).resolve())


if __name__ == "__main__":
    main()
