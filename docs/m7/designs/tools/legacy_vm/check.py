#!/usr/bin/env python3
"""Check the retained ED12 fixture, or repeat the two-process proof offline on arm64 macOS."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from luau_check import SOURCE_HASH, luau_source

RUST = ("cook.rs", "reader.rs", "trace.rs")
HARNESS = (*RUST, "native.cpp", "index.txt", "trace.txt", "check.py", "../luau_check.py")
KNELL = "content/combat/knell_colossus/knell_colossus.luau"
ENGINE = (
    "Cargo.lock", "Cargo.toml", ".cargo/config.toml", "rust-toolchain.toml",
    "content/flags.ron", "content/dialogue/ward_guide.dialogue.ron",
    "content/scenarios/arena-skirmish.scenario.ron", KNELL, KNELL + ".meta",
    "content/arena/square.colliders.ron", "content/combat/enemy/warrior.enemy.ron",
    "content/combat/enemy/warrior.moves.ron", "content/combat/player/player.moves.ron",
    "crates/sapphire_gameplay/baked/player.smoves", "crates/sapphire_gameplay/baked/arena.snav",
    "crates/sapphire_gameplay/build.rs", "crates/sapphire_gameplay/src/replay/document.rs",
    "crates/sapphire_gameplay/src/script.rs", "crates/sapphire_gameplay/src/checksum.rs",
    "crates/sapphire_gameplay/src/simulation.rs", "crates/sapphire_dialogue/src/document.rs",
    "crates/sapphire_dialogue/src/cooked.rs", "crates/sapphire_dialogue/src/walk.rs",
    "crates/sapphire_bytecode/src/compile.rs", "crates/sapphire_bytecode/src/scan.rs",
    "crates/sapphire_script/src/prelude.luau", "crates/sapphire_script/src/api.rs",
    "crates/sapphire_script/src/vm.rs", "crates/sapphire_script/src/host.rs",
    "crates/sapphire_script/src/scenarios.rs", "crates/sapphire_script/test_content/dialogue-flag.luau",
)


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(root, files):
    h = hashlib.sha256()
    for name in sorted(files):
        h.update(name.encode() + b"\0")
        h.update(hashlib.sha256((root / name).read_bytes()).digest())
    return h.hexdigest()


def select(libs, name, parent=None):
    """Match dependencies by Cargo 1.99 fingerprint, never by file age."""
    entries = list((libs / ".fingerprint").glob(f"{name}-*/lib-{name}"))
    if parent:
        deps = json.loads(parent.with_suffix(".json").read_bytes())["deps"]
        key, = [key for _, dep, _, key in deps if dep == name]
        entries = [p for p in entries if int.from_bytes(bytes.fromhex(p.read_text()), "little") == key]
    require(len(entries) == 1, f"need one matching {name} in {libs}, omit --target-dir for a clean build")
    return entries[0]


def dependencies(libs, cooker):
    def dep(entry, name):
        return select(libs, name, entry)

    script = select(libs, "sapphire_script")
    legacy = dep(script, "sapphire_gameplay")
    game = legacy
    if not cooker:
        game, = [p for p in (libs / ".fingerprint").glob("sapphire_gameplay-*/lib-sapphire_gameplay")
                 if p != legacy]
    bytecode = dep(dep(game, "sapphire_assets"), "sapphire_bytecode")
    features = json.loads(json.loads(bytecode.with_suffix(".json").read_bytes())["features"])
    require(features == (["compile"] if cooker else []), "wrong sapphire_bytecode features")
    common = [game, dep(game, "sapphire_core"), dep(game, "sapphire_dialogue"), select(libs, "sha2")]
    extra = [script] if cooker else [bytecode, dep(game, "sapphire_serialize"), dep(game, "bevy_ecs")]
    for entry in common + extra:
        stem = entry.parent.name
        archive = libs / "deps" / f"lib{stem}.rlib"
        yield f"--extern={stem.split('-')[0]}={archive}"


def native(temp):
    source = luau_source()
    cxx = os.environ.get("CXX", "c++")
    flags = [cxx, "-std=c++17", "-O2", "-DNDEBUG", "-ffp-contract=off", '-DLUA_API=extern "C"',
             "-DLUAI_MAXCSTACK=1000000", "-DLUA_USE_LONGJMP=1", "-DLUA_UTAG_LIMIT=16",
             "-DLUA_LUTAG_LIMIT=16", "-DLUA_MEMORY_CATEGORIES=16", "-DLUA_EXECUTION_CALLBACK_STORAGE=64",
             f"-I{source}/VM/include", f"-I{source}/Common/include"]

    def compile_one(path):
        obj = temp / (path.stem + ".o")
        subprocess.run([*flags, "-c", path, "-o", obj], check=True, cwd=temp)
        return obj

    units = [p for part in ("Common", "VM") for p in sorted((source / part / "src").glob("*.cpp"))]
    with ThreadPoolExecutor(4) as pool:
        objects = list(pool.map(compile_one, [HERE / "native.cpp", *units]))
    subprocess.run(["ar", "rcs", temp / "liblegacy.a", *objects], check=True, cwd=temp)


def build(engine, target, temp):
    env = dict(os.environ, ENGINE=str(engine), MACOSX_DEPLOYMENT_TARGET="14.0",
               CARGO_PROFILE_DEV_DEBUG="0", CARGO_INCREMENTAL="0", CARGO_NET_OFFLINE="true")
    tool = ["rustup", "run", "1.99.0"]
    require(subprocess.check_output([*tool, "rustc", "--version"], cwd=engine).startswith(b"rustc 1.99.0 "),
            "need the locally installed M6 Rust toolchain")
    if not target:
        target = temp / "cargo"
        for package in ("sapphire_script", "sapphire_gameplay"):
            subprocess.run([*tool, "cargo", "build", "--locked", "--offline", "--target-dir", target,
                            "-j", "3", "-p", package], cwd=engine, env=env, check=True)
    libs = target / "debug"
    native(temp)
    for path in (*RUST, "index.txt"):
        shutil.copyfile(HERE / path, temp / path)
    shutil.copyfile(engine / "crates/sapphire_script/src/api.rs", temp / "api.rs")
    for name, flags in [("cooker", ["--cfg", "cooker"]),
                        ("vm", ["-L", f"native={temp}", "-l", "static=legacy", "-l", "c++"])]:
        subprocess.run([*tool, "rustc", "--edition=2024", "-L", f"dependency={libs / 'deps'}",
                        *dependencies(libs, name == "cooker"), *flags, temp / "trace.rs", "-o", temp / name],
                       check=True, cwd=engine, env=env)


def audit(engine, temp, generated):
    oracle = subprocess.check_output(["nm", temp / "cooker"])
    symbols = subprocess.check_output(["nm", temp / "vm"])
    require(b" T _luau_compile\n" in oracle and b" T _luau_load\n" in symbols, "missing controls")
    for forbidden in (b"luau_compile", b"mlua", b"sapphire_script", b"Luau8Compiler", b"Luau6Parser"):
        require(forbidden not in symbols, f"unexpected symbol {forbidden}")
    links = subprocess.check_output(["otool", "-L", temp / "vm"]).decode().splitlines()[1:]
    require({row.split()[0] for row in links} == {"/usr/lib/libSystem.B.dylib", "/usr/lib/libc++.1.dylib",
                                                 "/usr/lib/libiconv.2.dylib"}, "changed dynamic dependencies")
    exe = (temp / "vm").read_bytes()
    paths = [engine / p for p in ENGINE if p.endswith(".luau")]
    require(generated not in exe, "generated source embedded")
    hits = [str(p.relative_to(engine)) for p in paths if p.read_bytes() in exe]
    require(hits == [KNELL], "baseline embedding changed, review gameplay/build.rs")
    require(b'a1ff800a-047f-4375-ac6c-aec395df870d' in (engine / (KNELL + ".meta")).read_bytes(),
            "unexpected embedded script identity")
    source = (engine / KNELL).read_bytes()
    return {KNELL: [len(source), hashlib.sha256(source).hexdigest()]}


def cases(index):
    for old, new in [(b"EnginePreludeOnce", b"LegacyM6V1"), (b"LegacyM6V1", b"EnginePreludeOnce"),
                     (b"aarch64-apple-darwin", b"x86_64-pc-windows-msvc"), (b"opt=1", b"opt=2"),
                     (b"0,1 ward_lit,met_guide", b"1,0 ward_lit,met_guide"),
                     (b"ward_lit,met_guide", b"met_guide,ward_lit"), (b"count=2", b"count=1")]:
        require(old in index, "stale metadata control")
        yield "index.txt", index.replace(old, new, 1), "index"
    yield "index.txt", index.replace(b"EnginePreludeOnce", b"DevOverride"), "index"
    yield "index.txt", index.replace(b"source-generated 218", b"source-generated 219"), "index"
    yield "conditions", None, "conditions"
    yield "fight", None, "fight"
    yield "boot", None, "boot"


def replay(temp, engine, target):
    build(engine, target, temp)
    pack = temp / "pack"
    pack.mkdir()
    trace = (HERE / "trace.txt").read_bytes()
    index = (HERE / "index.txt").read_bytes()
    result = subprocess.run([temp / "cooker"], check=True, cwd=pack, capture_output=True, timeout=30)
    require(result.stdout == trace and (pack / "index.txt").read_bytes() == index, "M6 oracle changed")
    generated = (pack / "generated.luau").read_bytes()
    (pack / "generated.luau").unlink()
    require(generated in (pack / "guide.sdialogue").read_bytes(), "frozen graph missing source")
    hits = audit(engine, temp, generated)
    (pack / "reentry").mkdir()
    shutil.copyfile(pack / "conditions", pack / "reentry/conditions")

    def execute():
        return subprocess.run([temp / "vm"], cwd=pack, capture_output=True, timeout=30)

    ok = execute()
    require(ok.returncode == 0 and ok.stdout == trace, "VM trace differs")
    log = ok.stderr.decode().splitlines()
    require(log[:3] == ["VM start", "VM bind", "VM bind"], "unexpected VM entries")
    controls = list(cases(index))
    for dest, other in (("boot", "fight"), ("fight", "boot"), ("conditions", "fight"),
                        ("reentry/conditions", "fight")):
        controls.append((dest, (pack / other).read_bytes(), "asset-" + Path(dest).name))
    controls.append(("guide.sdialogue", (pack / "guide.sdialogue").read_bytes()[:-1], "asset-guide.sdialogue"))
    for dest, replacement, reason in controls:
        path = pack / dest
        original = path.read_bytes()
        if replacement is None:
            path.unlink()
        else:
            path.write_bytes(replacement)
        test = execute()
        path.write_bytes(original)
        prior = ["VM start", "VM bind"] if dest.startswith("reentry/") else []
        require(test.returncode == 2 and test.stderr.decode().splitlines() == [*prior, "reject " + reason],
                f"expected early rejection of {dest} ({reason})")
    return {"vm_stderr": log, "source_hits": hits, "refusals": len(controls)}


RETAINED_RECEIPT_HARNESS = "1a424bbe9ca5e5a05766891704605df2d23cac9a982bfe7d6d4b8178d858bd7e"
RETAINED_FIXTURE_FILES = {
    "cook.rs": "09d9b9d8780fb17e132e3d101d41bb60215e7e55631aeee06e5e745ec3cab603",
    "reader.rs": "dca1dc6e4d46e187828caa794b019e93f16810f162587e38105da10e5b8d13df",
    "trace.rs": "e240fb2703542b3999ba68e59ce352a810b2f2d10c9537d9779efec7628a5a25",
    "native.cpp": "10e5666e3a865c25f6a6358c6146a89a314ab57b240e6a458d77083bea8fb5e1",
    "index.txt": "bb0ff8ab0b6b0f0d6454b5bc101d5a255f64a2fede02a52c7a97dfdcbc4dc393",
    "trace.txt": "2756571507a29c66e39e67e61dc0e9a46f521fc8780b18c41b49d39438a8fc65",
}


def retained():
    receipt = json.loads((HERE / "capture.json").read_bytes())
    require(receipt["harness"] == RETAINED_RECEIPT_HARNESS and receipt["luau"] == SOURCE_HASH, "fixture drift")
    # The digest covers this file too, so any edit here ends the claim that the driver is the captured one.
    if digest(HERE, HARNESS) != receipt["harness"]:
        print("historical receipt: driver changed since capture")
    for name, expected in RETAINED_FIXTURE_FILES.items():
        require(hashlib.sha256((HERE / name).read_bytes()).hexdigest() == expected, f"fixture drift: {name}")
    index = (HERE / "index.txt").read_text().splitlines()
    require(index[0].split()[1] == receipt["m6"], "M6 version")
    sizes = [int(row.split()[1]) for row in index if row.startswith("asset-")]
    require(sizes == [3251, 433, 345, 1200], "payload sizes")
    lines = [line.split() for line in (HERE / "trace.txt").read_text().splitlines()]
    steps = [row for row in lines if row[0] == "step"]
    asks = [tuple(map(int, row[1:])) for row in lines if row[0] == "ask"]
    require([int(row[1]) for row in steps] == list(range(1, 62)), "missing step")
    require([(int(r[1]), *map(int, r[4:])) for r in steps if r[-1] != "0"] ==
            [(30, 1, 30, 2, 7), (60, 1, 30, 2, 4)], "beat or command drift")
    require(asks == [(0, 0, 2), (1, 1, 2), (0, 0, 2), (1, 0, 2),
                     (0, 1, 2), (1, 0, 2), (0, 1, 2), (1, 0, 2)],
            "condition order, results or interrupts")
    require(receipt["observed"] == {
        "vm_stderr": ["VM start", "VM bind", "VM bind", "VM peak requested 562792 closed 0"],
        "source_hits": {KNELL: [825, "d9de04ed19b24ed251c0bc2b49eaac92a0153af4b6f74395ed1f3878e8d85b4e"]},
        "refusals": 17,
    }, "retained observations changed")
    return receipt


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--engine", type=Path, help="repeat on the pinned read-only checkout")
    parser.add_argument("--target-dir", type=Path, help="reuse a trusted Cargo target read-only")
    args = parser.parse_args()
    receipt = retained()
    if args.target_dir and not args.engine:
        parser.error("--target-dir requires --engine")
    if args.engine:
        engine = args.engine.resolve()
        require(receipt["engine"] == digest(engine, ENGINE), "pinned M6 inputs changed")
        require((sys.platform, platform.machine()) == ("darwin", "arm64"), "rebuild requires arm64 macOS")
        with tempfile.TemporaryDirectory() as work:
            observed = replay(Path(work), engine, args.target_dir and args.target_dir.resolve())
            require(observed == receipt["observed"], f"new run differs: {observed}")
    print("ED12", "replayed" if args.engine else "retained", "61 steps, two visits, 8 asks, 2 beats,",
          receipt["observed"]["refusals"], "refusals. Shipping blocker: embedded", KNELL)


if __name__ == "__main__":
    main()
