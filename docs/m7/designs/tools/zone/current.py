#!/usr/bin/env python3
"""Check S28's retained evidence, or rebuild it from trusted local M6 Git objects."""
import argparse
from hashlib import sha256
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile
from typing import NamedTuple

HERE = Path(__file__).resolve().parent
if __package__ and "." in __package__:
    from ..m7_check import LINE78, PINS
else:
    if not __package__:
        sys.path.insert(0, str(HERE.parent))
    from m7_check import LINE78, PINS

LEDGER = "b6f58be2251cc4039d5887b5c50a25ad7e3e87a18dccbb41fb6f734cd07e9807"
V32 = "8a708a35b7a7baa4606d7fb02ab4b29edca911b1"
STEMS = ("proving_ground", "proving_hub")
BAKED = "crates/sapphire_gameplay/baked/zones"
CART = "content/zones/proving_ground/cart_yard.encounter.ron"
PATHS = [f"{BAKED}/{stem}.{ext}" for stem in STEMS for ext in ("szone", "scol", "snav")]
PATHS += [CART, CART + ".meta", "content/zones/proving_hub/proving_hub_day.ron"]
ZONE_SOURCES = ["Cargo.lock", "*.toml", "*.rs", "crates/sapphire_zone/testdata",
                "content/zones/*/*.zone.ron"]
PIPELINE = (
    "bench::nature::tests::mobile_low_leaves_out_the_far_rocks",
    "cook::zone_tests::a_zone_without_impostor_kinds_cooks_no_far_trees",
    "cook::zone_tests::a_zones_far_trees_are_its_cells_impostor_trees_in_their_order",
)
UPSTREAM_NAMES = "c5e13c6f156553f50135754a6706a2251c861e361d277930c275bbcb2be9c3d9"
V1_NAV = ("34602b016e602c03", "adcd56133553f37f")
V2_NAV = ("a718805421f1f279", "f86cfde088b0ae1b")


class Pin(NamedTuple):
    version: int
    revision: str
    sizes: tuple
    fingerprint: str


def history():
    data = (HERE / "history.txt").read_bytes()
    if sha256(data).hexdigest() != LEDGER:
        raise ValueError("the 26 reviewed sets of S28 inputs changed")
    pins = []
    for line in data.decode("ascii").splitlines()[1:]:
        version, revision, ground, hub, digest = line.split()
        pins.append(Pin(int(version), revision, (int(ground), int(hub)), digest))
    if ([p.version for p in pins] != list(range(8, 34))
            or tuple(p.revision for p in pins[-5:]) != (*PINS, V32, LINE78)):
        raise ValueError("zone revisions disagree with the M7 audit")
    return pins


def fingerprint(files):
    digest = sha256()
    for name, data in sorted(files.items()):
        digest.update(name.encode("ascii") + b"\0" + struct.pack("<Q", len(data)) + data)
    return digest.hexdigest()


def verify_inputs(pin, files):
    if set(files) != {Path(path).name for path in PATHS}:
        raise ValueError(f"incomplete or unexpected v{pin.version} inputs")
    for stem, size in zip(STEMS, pin.sizes):
        data = files[stem + ".szone"]
        header = struct.pack("<4sIQIIQ", b"SPCK", 1, 0x8eb76912d5a66c2b, pin.version, 0, size - 32)
        if len(data) != size or data[:32] != header:
            raise ValueError(f"wrong v{pin.version} {stem} archive envelope")
    if fingerprint(files) != pin.fingerprint:
        raise ValueError(f"v{pin.version} zone or dependency differs from the pinned bytes")


def fixtures(git, env, root, pins):
    fixed = {}
    for pin in pins:
        files = {}
        for path in PATHS:
            cmd = [*git, "cat-file", "blob", f"{pin.revision}:{path}"]
            files[Path(path).name] = subprocess.check_output(cmd, env=env)
        verify_inputs(pin, files)
        # Isolate the navmesh change from changes to simulation inputs.
        for name, data in files.items():
            if name.endswith((".szone", "_day.ron")):
                continue
            schema = 0
            if name.endswith(".snav"):
                schema = 1 if pin.version < 18 else 2
                if data[16:20] != struct.pack("<I", schema):
                    raise ValueError(f"unexpected navmesh schema at v{pin.version}")
            if fixed.setdefault((name, schema), data) != data:
                raise ValueError(f"unexpected change to {name} at v{pin.version}")
        directory = root / str(pin.version)
        directory.mkdir()
        for name, data in files.items():
            (directory / name).write_bytes(data)


def verify_report(version, output):
    if type(version) is not int or version not in (32, 33):
        raise ValueError("unregistered M6 reader")
    expected = ["v32 staged=50 populated=1 invalid=9"]
    if version == 33:
        expected = []
        pins = history()
        for index, stem in enumerate(STEMS):
            for pin in pins:
                nav = V1_NAV if pin.version < 18 else V2_NAV
                same = pin.version >= (28 if index == 0 else 33)
                expected.append(f"v{pin.version} {stem} bytes={pin.sizes[index]} digest={nav[index]} "
                                f"fixed={V2_NAV[index]} exact={str(same).lower()}")
        expected.extend(["v33 populated=1 invalid=18 invalid_documents=2",
                         "v33 cells=2 trees=4 orphan_rejected=true missing_id_rejected=true"])
    if output != "\n".join(expected) + "\n":
        raise ValueError(f"incomplete or changed v{version} observations")


def verify_gameplay(version, output):
    if type(version) is not int or version not in (32, 33) or output != "".join(
            f"{version} {stem} {digest}\n" for stem, digest in zip(STEMS, V2_NAV)):
        raise ValueError(f"unverified embedded gameplay inputs at v{version}")


def verify_navigation(output):
    if output != "".join(f"{stem} stale_nav=10 own_nav=16 fixed={digest}\n"
                         for stem, digest in zip(STEMS, V2_NAV)):
        raise ValueError("unexpected line-78 navigation results")


def verify_rebake(output):
    # zone_baked writes these directly to stdout in the middle of its test line.
    row = re.compile(r"ZONE-DIGEST (\w+) (\w+) 0x([0-9a-f]{16})\n")
    rows = row.findall(output)
    rest = row.sub("", output)
    name = "the_simulations_copies_of_the_zones_are_what_their_documents_cook_to"
    if (len({host for host, _, _ in rows}) != 1
            or sorted((stem, digest) for _, stem, digest in rows) != list(zip(STEMS, V2_NAV))
            or not re.fullmatch(rf"\s*running 1 test\ntest {name} \.\.\. ok\n\s*"
                                r"test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; "
                                r"0 filtered out; finished in [0-9]+(?:\.[0-9]+)?s\s*", rest)):
        raise ValueError("incomplete line-78 collider and navmesh rebake")


def verify_tests(output, *, pipeline=False):
    names, counts, remaining = [], [], None
    for line in output.splitlines():
        if not line:
            continue
        start = re.fullmatch(r"running ([1-9][0-9]*) tests?", line)
        case = re.fullmatch(r"test (.+) \.\.\. ok", line)
        result = re.fullmatch(
            r"test result: ok\. ([1-9][0-9]*) passed; 0 failed; 0 ignored; 0 measured; "
            r"([0-9]+) filtered out; finished in [0-9]+(?:\.[0-9]+)?s", line)
        if start and remaining is None:
            remaining = int(start[1])
            counts.append(remaining)
        elif case and remaining:
            names.append(case[1])
            remaining -= 1
        elif (result and remaining == 0 and int(result[1]) == counts[-1]
              and (pipeline or result[2] == "0")):
            remaining = None
        else:
            raise ValueError(f"unexpected native test status {line!r}")
    names.sort()
    if (remaining is not None or (pipeline and (counts != [3] or names != sorted(PIPELINE)))
            or (not pipeline and (sorted(counts) != [1, 2, 245]
                                  or sha256("\n".join(names).encode()).hexdigest() != UPSTREAM_NAMES))):
        raise ValueError("missing or changed upstream tests")


def build(git, env, root, pin, gameplay, pipeline):
    # A new target per revision also isolates generated assets and build scripts.
    with tempfile.TemporaryDirectory(prefix=f"v{pin.version}-", dir=root) as tmp:
        tree = Path(tmp)
        archive = tree / "source.tar"
        sources = [] if gameplay or pipeline else ZONE_SOURCES
        subprocess.run([*git, "archive", "-o", archive, pin.revision, *sources], env=env, check=True)
        subprocess.run(["tar", "-xf", archive], cwd=tree, env=env, check=True)
        archive.unlink()
        probe = tree / "crates/sapphire_zone/examples/m7_zone"
        probe.mkdir(parents=True)
        shutil.copyfile(HERE / "shared.rs", probe / "shared.rs")
        program = "stage32.rs" if pin.version == 32 else "current.rs"
        shutil.copyfile(HERE / program, probe / "main.rs")

        def cargo(command, package, *args):
            cmd = ["cargo", "+1.99.0", "--config", 'profile.dev.package."*".opt-level=0',
                   command, "--frozen", "-j", "2", "-p", package, *args]
            result = subprocess.run(cmd, cwd=tree, env=dict(env, CARGO_TARGET_DIR=str(tree / "target")),
                                    text=True, stdout=subprocess.PIPE)
            if result.returncode:
                print(result.stdout, file=sys.stderr)
                result.check_returncode()
            return result.stdout

        report = cargo("run", "sapphire_zone", "--example", "m7_zone", "--", root)
        verify_report(pin.version, report)
        if pin.version == 33:
            verify_tests(cargo("test", "sapphire_zone", "--tests", "--", "--test-threads=1"))
        if gameplay:
            version = str(pin.version)
            target = tree / "crates/sapphire_gameplay/src/bin/m7_zone_probe.rs"
            target.parent.mkdir(exist_ok=True)
            shutil.copyfile(HERE / "verify_gameplay.rs", target)
            shutil.copytree(root / version, tree / "cases" / version)
            game = cargo("run", "sapphire_gameplay", "--bin", "m7_zone_probe", "--", version)
            verify_gameplay(pin.version, game)
            if pin.version == 33:
                shutil.copyfile(HERE / "navigation.rs", target.with_name("m7_zone_nav.rs"))
                verify_navigation(cargo("run", "sapphire_gameplay", "--bin", "m7_zone_nav", "--", root))
        if pipeline:
            output = cargo("test", "sapphire_pipeline", "--lib", "--", "--exact", "--test-threads=1",
                           *PIPELINE)
            verify_tests(output, pipeline=True)
            verify_rebake(cargo("test", "sapphire_pipeline", "--test", "zone_baked", "--",
                                "--test-threads=1", "--nocapture"))
        return report


def run(engine, *, gameplay=False, pipeline=False):
    pins = history()
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.pop("SAPPHIRE_BAKE_ZONES", None)  # The upstream update mode skips the comparisons.
    env.update(CARGO_NET_OFFLINE="true", CARGO_INCREMENTAL="0", CARGO_PROFILE_TEST_DEBUG="0",
               CARGO_PROFILE_DEV_DEBUG="0", CARGO_PROFILE_DEV_OPT_LEVEL="0")
    git = ["git", "--no-replace-objects", "--no-lazy-fetch", "-C", engine.resolve(strict=True)]
    with tempfile.TemporaryDirectory(prefix="m7-zone-current-") as tmp:
        root = Path(tmp).resolve()
        fixtures(git, env, root, pins)
        stage = build(git, env, root, pins[-2], gameplay, False)
        current = build(git, env, root, pins[-1], gameplay, pipeline)
    return stage + current


def recorded():
    report = (HERE / "current_arm64.txt").read_text(encoding="ascii")
    stage, _, current = report.partition("\n")
    verify_report(32, stage + "\n")
    verify_report(33, current)
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=Path, help="trusted local Sapphire Git repository")
    parser.add_argument("--build-gameplay", action="store_true", help="also run both gameplay loaders")
    parser.add_argument("--pipeline", action="store_true", help="also run four line-78 pipeline tests")
    args = parser.parse_args()
    if not args.engine:
        if args.build_gameplay or args.pipeline:
            parser.error("native builds require --engine")
        recorded()
        print("Verified retained observations for 52 S28 inputs. No native builds run.")
    else:
        print(run(args.engine, gameplay=args.build_gameplay, pipeline=args.pipeline), end="")
        print("Passed 248 upstream tests and S28 direct and staged migration checks.")
        if args.build_gameplay:
            print("Verified both embedded gameplay loaders. Line 78 refused 20 pairs with stale navigation "
                  "and loaded all 52 zones with current navigation.")
        if args.pipeline:
            print("Passed four line-78 pipeline controls, including both collider and navigation rebakes.")
