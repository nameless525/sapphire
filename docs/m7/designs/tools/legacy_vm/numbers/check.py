"""Check the M6 numeric fixture, optionally rerunning against trusted prebuilt artifacts."""
import argparse
from fractions import Fraction
import json
import os
from pathlib import Path
import platform
import struct
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from check import dependencies, digest, require

M6 = "a73ae4fcc6ec799488fe037bdacd6dceb476742e"
PIN = "d76d4275761a3f562ebd67c79646ef9f8ffd76cdd426f81a523c55e0db3be9ed"


def retained():
    require(digest(HERE, ("probe.rs", "result.txt")) == PIN, "source or capture drift")
    raw = (HERE / "result.txt").read_bytes()
    # Exact arithmetic on the two binary64 inputs. Round once or twice, without a host FMA.
    a, b = map(Fraction, (3.7, 1.11))
    product = int(float(a) / float(b)) * b
    split = struct.pack(">d", float(a - Fraction(float(product)))).hex()
    fused = struct.pack(">d", float(a - product)).hex()
    require(split != fused and f"mod split={split} fused={fused} vm={split} fold={split}"
            in raw.decode().splitlines(), "modulo controls changed")
    return raw


def replay(engine, target, expected):
    require((sys.platform, platform.machine()) == ("darwin", "arm64"), "requires arm64 macOS")
    git = ["git", "--no-optional-locks", "-C", engine]
    require(subprocess.check_output([*git, "rev-parse", "HEAD"]).decode().strip() == M6, "wrong pin")
    subprocess.run([*git, "diff", "--quiet", "HEAD", "--", "Cargo.lock", "Cargo.toml", ".cargo",
                    "crates/sapphire_script", "crates/sapphire_gameplay", "crates/sapphire_math",
                    "crates/sapphire_bytecode"], check=True)
    libs = target / "debug"
    stamp, = (libs / ".fingerprint").glob("mlua-sys-*/run-*.json")
    flags = {"var": "LUAU_CXXFLAGS", "val": "-ffp-contract=off"}
    require({"RerunIfEnvChanged": flags} in json.loads(stamp.read_bytes())["local"], "Luau flags")
    with tempfile.TemporaryDirectory() as work:
        binary = Path(work) / "probe"
        subprocess.run(["rustup", "run", "1.99.0", "rustc", "--edition=2024",
                        "-L", f"dependency={libs / 'deps'}", *dependencies(libs, True),
                        HERE / "probe.rs", "-o", binary], cwd=work, check=True,
                       env=dict(os.environ, MACOSX_DEPLOYMENT_TARGET="14.0"))
        observed = subprocess.check_output([binary], cwd=work, timeout=30)
        require(observed == expected, f"changed VM output {observed!r}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--engine", type=Path)
    parser.add_argument("--target-dir", type=Path)
    args = parser.parse_args()
    if bool(args.engine) != bool(args.target_dir):
        parser.error("pass --engine and --target-dir together")
    expected = retained()
    if args.engine:
        replay(args.engine.resolve(), args.target_dir.resolve(), expected)
    print("M6 numbers", "replayed" if args.engine else "retained",
          "atan2 board 1 vs 2, modulo VM and unchecked fold match split")
