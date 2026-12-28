#!/usr/bin/env python3
"""Verify ARM64 hook allocation captures or replay all three isolated builds offline."""
import argparse
from hashlib import sha256
import os
from pathlib import Path
import platform
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
if __package__ and "." in __package__:
    from .. import m7_replays
    from ..m7_check import REPLAYS, WRITER
    from . import controls
else:
    if not __package__:
        sys.path.insert(0, str(HERE.parent))
    import m7_replays
    from m7_check import REPLAYS, WRITER
    from vm_alloc import controls

CAPTURES = {"baseline": "hook_counts.txt", "warm": "warm.txt", "borrowed": "borrowed.txt"}
BORROW = "b0c68b27f4709659d58d2e2edfcc037f65c93a2bc53ce44bfaf11e488ed36520"
VM = "fa76fcb5fda58baae1dfabd17177a7bfe888a3183387bfe2856104465051df86"
LOCAL_LOCK = "a42687ba545b0c94abc23516a90be3dbc28c895e30deec6f4ee9878242fbb790"
OBSERVER = "3f064018a99fc3ba689f37a42072ccf2a448ac4a7447cc4fb413bad596c3e428"
TRAIL = "f3d2e9b5e1ab51f3405bdd16623bc778149760220614c45cc828cb7db15c9f35"
POSITIVE = "39204b655ec146850adfbc05280e0e18cf7d648c49cdc8ed31bd8f3fb9174d31"
MATRIX = "7a992d07cfffd0497cf8bcc3a5c693f8306dc3a917328127d6f8256a137e6216"
WARM = "c2c853d6a10083b71a3bc55e55e7b545b76f443d3757a284724b248e40c56c05"
HOST = "c62ba086f6819de9d2dd64b926e4350bf70611988a114040310a712851aa0fd3"
LOCK = "31c6ddda491e385ac28884a7d4953843eff45bf4114fdb9899524ba9c4e2f7f6"
SLOT = b"            *slot = table.hook(hook)?;\n"
ARENA = "crates/sapphire_script/test_content/arena-scripted.luau"
DIALOGUE = "crates/sapphire_script/test_content/dialogue-flag.luau"
KNELL = "content/combat/knell_colossus/knell_colossus.luau"
HANDLERS = {
    ARENA: ("on_phase", "on_move", "on_hit", "on_defeat", "on_beat"),
    DIALOGUE: ("on_beat",),
    KNELL: ("on_phase",),
}
# Recording, scenario, chunk, hooks, collection steps, (allocating tick, hooks on that tick).
RUNS = (
    ("arena-scripted", "arena-scripted", ARENA, 216, 1700, ((1, 1), (26, 1), (60, 1), (92, 2), (472, 3))),
    ("dialogue-flag", "dialogue-flag", DIALOGUE, 20, 600, ((30, 1),)),
    ("walk-the-ward", "lantern-walk", KNELL, 0, 4298, ()),
    ("ward-court", "ward-court", KNELL, 0, 1200, ()),
    ("ward-court-skipped", "ward-court", KNELL, 0, 1200, ()),
    ("ward-court-watched", "ward-court", KNELL, 0, 1200, ()),
    ("ward-market", "ward-market", KNELL, 0, 2400, ()),
    ("ward-terrace", "ward-terrace", KNELL, 1, 3000, ((1675, 1),)),
    ("ward-whole-walk", "ward-run", KNELL, 2, 14320, ((13227, 1),)),
)


def pinned(path, digest):
    data = path.read_bytes()
    if sha256(data).hexdigest() != digest:
        raise ValueError(f"{path.name} SHA-256 mismatch")
    return data


def verify(mode, report):
    """Require every owner and every event in order, even when sums match."""
    if mode not in CAPTURES:
        raise ValueError("unknown allocation experiment")
    rows = [f"pin={WRITER} arch=aarch64 mode={mode}"]
    vm = binds = calls = steps = 0
    for name, scenario, path, hooks, gc, events in RUNS:
        if mode != "baseline":
            events = ()
        if mode == "warm":
            for hook in HANDLERS[path]:
                rows.append(f"bind ={Path(path).name} hook={hook} allocations=1 bytes=16")
                binds += 1
        for tick, n in events:
            rows.append(f"allocation {name} tick={tick} hooks={n} vm=1 bytes=16")
        n = len(events)
        rows.append(f"{name} hooks={hooks} vm={n} bytes={16*n} collections={gc} "
                    f"worst={int(n > 0)} scenario={scenario} script={path}")
        vm += n
        calls += hooks
        steps += gc
    rows.append(f"replays=52 ticks=90558 scenarios=32 script_hosts={len(RUNS)} host_allocs=0 "
                f"hooks={calls} vm_allocs={vm} bytes={16*vm} collections={steps}")
    expected = ("\n".join(rows) + "\n").encode("ascii")
    if report != expected:
        line = next((i for i, pair in enumerate(zip(expected.splitlines(True),
                                                    report.splitlines(True)), 1)
                     if pair[0] != pair[1]), min(len(rows), len(report.splitlines())) + 1)
        raise ValueError(f"{mode} observer mismatch at line {line}. "
                         "Check the build pin, architecture, mode and script counters.")
    return vm, binds


def retained():
    pinned(HERE / "hook_counts.rs", OBSERVER)
    pinned(HERE / "warm.inc.rs", WARM)
    pinned(HERE / "borrow.py", BORROW)
    pinned(HERE / "positive.rs", POSITIVE)
    pinned(HERE / "positive.txt", MATRIX)
    controls.expected()
    return {mode: verify(mode, (HERE / name).read_bytes()) for mode, name in CAPTURES.items()}


def environment():
    # Do not inherit Git overrides, compiler wrappers, token variables or old Cargo targets.
    env = {k: os.environ[k] for k in ("HOME", "PATH", "TMPDIR", "CARGO_HOME", "RUSTUP_HOME")
           if k in os.environ}
    return dict(env, CARGO_NET_OFFLINE="true", CARGO_INCREMENTAL="0", CARGO_PROFILE_DEV_DEBUG="0",
                M7_ENGINE_PIN=WRITER)


def run_export(tree, mode):
    if mode not in CAPTURES:
        raise ValueError("unknown allocation experiment")
    replay_dir = tree / "tests/replays"
    files = {p.name: p.read_bytes() for p in replay_dir.iterdir()}
    if m7_replays.validate(files, REPLAYS[WRITER], scenario_count=32) != 90558:
        raise ValueError("unexpected replay length")
    pinned(tree / "Cargo.lock", LOCK)
    host = tree / "crates/sapphire_script/src/host.rs"
    source = pinned(host, HOST)
    if mode == "warm":
        if source.count(SLOT) != 1:
            raise ValueError("expected one hook binding loop")
        host.write_bytes(source.replace(SLOT, SLOT + pinned(HERE / "warm.inc.rs", WARM)))
    elif mode == "borrowed":
        pinned(HERE / "borrow.py", BORROW)
        if __package__:
            from .borrow import prepare_borrowed
        else:
            from vm_alloc.borrow import prepare_borrowed
        pinned(tree / "crates/sapphire_script/src/vm.rs", VM)
        prepare_borrowed(tree)
        pinned(tree / "Cargo.lock", LOCAL_LOCK)
    probe = tree / "tools/sapphire_replay/src/bin/hook_counts.rs"
    probe.parent.mkdir(exist_ok=True)
    with probe.open("xb") as out:
        out.write(pinned(HERE / "hook_counts.rs", OBSERVER))
    if mode != "warm":
        with probe.with_name("positive.rs").open("xb") as out:
            out.write(pinned(HERE / "positive.rs", POSITIVE))
    target = tree / "target"
    target.mkdir()
    measure(tree, mode, target)


def measure(tree, mode, target):
    env = dict(environment(), M7_VARIANT=mode, CARGO_TARGET_DIR=str(target))
    extra = [] if mode == "warm" else ["--bin", "positive"]
    subprocess.run(["cargo", "+1.99.0", "build", "--frozen", "--quiet", "-j", "3", "-p",
                    "sapphire_replay", "--bin", "hook_counts", *extra], cwd=tree, env=env, check=True)
    for trial in range(2):
        trail = target / f"trail-{trial}.bin"
        result = subprocess.run([target / "debug/hook_counts"], cwd=tree,
                                env=dict(env, M7_TRAIL=str(trail)), capture_output=True)
        if result.returncode or result.stderr:
            raise ValueError(f"{mode} observer failed ({result.returncode}): "
                             f"{result.stderr.decode(errors='replace').strip()}")
        verify(mode, result.stdout)
        pinned(trail, TRAIL)
    if mode != "warm":
        rows = pinned(HERE / "positive.txt", MATRIX).splitlines(True)
        expected = b"".join(rows[:5] if mode == "baseline" else rows[5:])
        result = subprocess.run([target / "debug/positive"], cwd=tree, env=env,
                                capture_output=True, check=True)
        if result.stderr or result.stdout != expected:
            raise ValueError(f"{mode} allocation control mismatch")
        controls.run(tree, env)


def reproduce(engine):
    if sys.platform != "darwin" or platform.machine() != "arm64":
        raise ValueError("native comparison requires arm64 macOS")
    with TemporaryDirectory(prefix="m7-vm-alloc-") as tmp:
        snapshot = Path(tmp) / "engine.tar"
        subprocess.run(["git", "--no-replace-objects", "--no-lazy-fetch", "-C", engine,
                        "archive", "-o", snapshot, WRITER, "Cargo.toml", "Cargo.lock", ".cargo",
                        "apps", "crates", "game", "tools", "content", "xtask", "tests/replays"],
                       env=environment(), check=True)
        for mode in CAPTURES:
            with TemporaryDirectory(dir=tmp, prefix=mode) as folder:
                subprocess.run(["tar", "-xf", snapshot], cwd=folder, env=environment(), check=True)
                run_export(Path(folder), mode)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=Path, help="trusted local Sapphire Git repository")
    args = parser.parse_args()
    try:
        totals = retained()
        if args.engine is not None:
            reproduce(args.engine.resolve(strict=True))
        print("PASS", "retained + two native runs per mode" if args.engine else "retained captures only")
        for mode, (vm, binds) in totals.items():
            print(f"{mode}  hook VM {vm} ({16*vm} B)  added bind clones {binds} ({16*binds} B)")
        print("Borrowed reset has two original test failures. With reserved tables all 106 pass.")
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"FAIL {error}\n")
