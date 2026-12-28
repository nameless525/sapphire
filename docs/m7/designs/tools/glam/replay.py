"""Reproduce the ARM64 collision witness from a pinned M6 Git archive."""
import argparse
from collections import Counter
from fractions import Fraction
from hashlib import sha256
import json
import os
from pathlib import Path
import platform
import re
import shutil
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
if __package__:
    from . import verify as probe
else:
    sys.path.append(str(HERE.parent))
    from glam import verify as probe
if __package__ and "." in __package__:
    from .. import m7_replays
else:
    import m7_replays

require = probe.require
REPLAYS = "3caa146eab241dd7803c0db2e8118f803f184f004defc928b80a88552e98b1c6"
HOOK_LOCK = "adc8b68c1ac1e0efbf7eff030f39951c5ef556961ac831c4d9418c8ccf29d964"
ARMS = ("passthrough", "inverse", "forward", "y", "xz", "observe")
BASE = {"stock", "other", "passthrough", "forward", "xz", "observe"}


def insert(path, old, new, count=1):
    data = path.read_text()
    require(data.count(old) == count, f"instrumentation drift in {path.name}")
    path.write_text(data.replace(old, new))


def record_trails(source):
    target = source / "tools/sapphire_replay/src/lib.rs"
    before = "        let verdict = compare(suite, name, current.get(name), &played);"
    insert(target, before, """        fs::create_dir_all(suite.out)?;
        let samples: Vec<u8> = (0..=played.trail.ticks())
            .flat_map(|i| played.trail.at(i).unwrap().to_le_bytes())
            .collect();
        fs::write(suite.out.join(format!("{name}.bin")), samples)?;
""" + before)


def instrument(source):
    runner = source / "tools/sapphire_replay"
    physics = source / "crates/sapphire_physics/src"
    gameplay = source / "crates/sapphire_gameplay/src"
    # A tool-only dependency in the scratch archive gives the driver a selector.
    insert(runner / "Cargo.toml", "sapphire_core.workspace = true",
           "sapphire_core.workspace = true\nsapphire_physics.workspace = true")
    insert(runner / "src/lib.rs", "    for name in selected {\n        let played", """
    sapphire_physics::ARM.store(std::env::var("ARM")?.parse()?,std::sync::atomic::Ordering::Relaxed);
    for name in selected {
        eprintln!("RUN {name}");
        let played""")
    insert(physics / "lib.rs", "mod narrow;", "mod narrow;\npub use narrow::{ARM, CLOSE};")
    insert(physics / "narrow.rs", "fn measure(target: &Core,",
           (HERE / "support.rs").read_text() + "\nfn measure(target: &Core,")
    insert(physics / "narrow.rs", "    let mut simplex = VoronoiSimplex::new();", """
    let probe = Probe {
        inner: mover.support(),
        pair: matches!(mover, Core::Segment{..}) && matches!(target, Core::Segment{..})
    };
    let mut simplex = VoronoiSimplex::new();""")
    insert(physics / "narrow.rs", "relative, target.support(), mover.support(),",
           "relative, target.support(), &probe,", count=2)
    before = '        profiling::scope!("Simulation::step");'
    insert(gameplay / "simulation.rs", before,
           '        sapphire_physics::CLOSE.store(self.tick()+1, std::sync::atomic::Ordering::Relaxed);\n' + before)
    # State serialization happens after the step. Tag with actual world-clock tick.
    before = "    world.resource::<HitQuery>().write_canonical(&mut hasher);"
    insert(gameplay / "checksum.rs", before,
           '    sapphire_physics::CLOSE.store(world.resource::<WorldClock>().0.ticks(), '
           'std::sync::atomic::Ordering::Relaxed);\n' + before)
    for obj, args in [
        ("event", "event.attacker.raw(), event.target.raw(), event.hurtbox, event.volume, "
                  "event.at.as_subticks(), event.travel.to_bits(), "
                  "event.point.to_array().map(f32::to_bits), event.normal.to_array().map(f32::to_bits)"),
        ("swing", "swing.attacker.raw(), swing.dodger.raw(), swing.volume, "
                  "swing.at.as_subticks(), swing.travel.to_bits()"),
    ]:
        kind, template = ("H", "{} {} {} {} {} {} {:?} {:?}") if obj == "event" else ("S", "{} {} {} {} {}")
        before = f"    hasher.u32({obj}." + ("attacker" if obj == "event" else "dodger") + ".raw());"
        insert(gameplay / "hits/mod.rs", before,
               f'    eprintln!("{kind} {{}} {template}", '
               f'sapphire_physics::CLOSE.load(std::sync::atomic::Ordering::Relaxed), {args});\n' + before)



def instrument_pairs(source):
    physics = source / "crates/sapphire_physics/src"
    insert(physics / "lib.rs", "narrow::{ARM, CLOSE}", "narrow::{ARM, CLOSE, PAIRS}")
    insert(physics / "narrow.rs", "fn measure(target: &Core,",
           (HERE / "pairs.rs").read_text() + "\nfn measure(target: &Core,")
    insert(physics / "narrow.rs", "    let probe = Probe {",
           "    record_pair(target, relative, mover, max_distance, start);\n    let probe = Probe {")
    insert(source / "tools/sapphire_replay/src/lib.rs", "    sapphire_physics::ARM.store(",
           """    if let Some(path) = std::env::var_os("M7_PAIRS") {
        let file = fs::File::create_new(path)?;
        sapphire_physics::PAIRS.set(file).unwrap();
    }
    sapphire_physics::ARM.store(""")

def prepare(repo, root):
    source = root / "source"
    source.mkdir()
    subprocess.run(["git", "--no-replace-objects", "-C", repo, "archive", "--format=tar",
                    "-o", root / "m6.tar", probe.PIN], env=dict(os.environ, GIT_NO_LAZY_FETCH="1"), check=True)
    subprocess.run(["tar", "-xf", root / "m6.tar", "-C", source], check=True)
    lock = source / "Cargo.lock"
    probe.check(lock, probe.LOCK)
    probe.check(HERE / "unfused.patch", probe.PATCH)
    inputs = source / "tests/replays"
    files = {p.name: p.read_bytes() for p in inputs.iterdir() if p.is_file()}
    require(m7_replays.validate(files, REPLAYS) == 90558, "replay archive")
    registry = root / "cargo/registry"
    probe.stage_cache(registry, lock)
    cargo = Path(subprocess.check_output(
        ["rustup", "which", "--toolchain", "1.99.0", "cargo"], cwd=root, text=True,
        env=dict(os.environ, RUSTUP_AUTO_INSTALL="0")).strip())
    env = dict(PATH="/usr/bin:/bin", HOME=str(root), TMPDIR=str(root), CARGO_HOME=str(root / "cargo"),
               DYLD_FALLBACK_LIBRARY_PATH=str(cargo.parent.parent / "lib"),
               RUSTC=str(cargo.with_name("rustc")), CARGO_NET_OFFLINE="true", CARGO_INCREMENTAL="0")
    version = subprocess.check_output([env["RUSTC"], "-vV"], env=env).decode()
    require(version.startswith("rustc 1.99.0 (b940084d7 2026-09-28)\n")
            and f"host: {probe.TARGET}\n" in version, "wrong compiler or host")

    def run(*cmd, **kw):
        return subprocess.run(cmd, cwd=source, env=env, check=True, **kw)

    tree = [cargo, "tree", "--quiet", "-p", "sapphire_replay"]
    run(*tree, "--frozen", stdout=subprocess.DEVNULL)
    original = registry / "src" / probe.INDEX / probe.GLAM
    vendor = root / probe.GLAM
    shutil.copytree(original, vendor)
    with (source / "Cargo.toml").open("a") as out:
        out.write(f'\n[patch.crates-io]\nglam = {{ path = "../{probe.GLAM}" }}\n')
    run(*tree, "--offline", stdout=subprocess.DEVNULL)
    probe.check(lock, probe.SPLIT_LOCK)
    record_trails(source)
    return source, cargo, env, original, vendor


def compile_arm(root, source, cargo, env, name):
    with (root / "compilation.log").open("wb") as log:
        job = subprocess.run([cargo, "build", "--frozen", "-j4", "-p", "sapphire_replay",
                              "--bin", "sapphire_replay"], cwd=source, env=env,
                             stdout=log, stderr=subprocess.STDOUT)
    if job.returncode:
        raise ValueError((root / "compilation.log").read_text()[-3000:])
    print(f"Built {name}", flush=True)
    return source / "target/debug/sapphire_replay"


def split_patch(text):
    """Separate the ASIMD Vec3A cross hunk. Return the patched files, that hunk and all the others."""
    files, cross, other = [], [], []
    for section in re.split(r"(?m)^(?=--- a/)", text):
        if not section:
            continue
        head, *hunks = re.split(r"(?m)^(?=@@ )", section)
        name = re.match(r"--- a/(\S+)\n\+\+\+ b/\1\n$", head)[1]
        files.append(name)
        only = [h for h in hunks if name == "src/f32/neon/vec3a.rs" and h.startswith("@@ -290,")]
        rest = [h for h in hunks if h not in only]
        cross += [head, *only] if only else []
        other += [head, *rest] if rest else []
    require("".join(cross).count("@@ -") == 1 and "vsubq_f32(part_a," in "".join(cross),
            "the cross hunk moved")
    return tuple(files), "".join(cross), "".join(other)


def builds(root, repo):
    source, cargo, env, original, vendor = prepare(repo, root)
    whole = (HERE / "unfused.patch").read_text()
    parts, cross, other = split_patch(whole)
    # Use a single dependency path. Control which of the audited hunks is active.
    for name, patch in (("full", whole), ("cross", cross), ("other", other), ("stock", "")):
        edited = root / f"glam-{name}"
        shutil.copytree(original, edited)
        if patch:
            subprocess.run(["patch", "-s", "-F", "0", "-p1", "-d", edited], input=patch.encode(),
                           cwd=root, env=env, check=True)
        for part in parts:
            data = (edited / part).read_bytes()
            if (vendor / part).read_bytes() != data:
                (vendor / part).write_bytes(data)
        binary = compile_arm(root, source, cargo, env, name)
        yield name, binary, env
    require(all((vendor / part).read_bytes() == (original / part).read_bytes() for part in parts),
            "did not restore stock crate")
    instrument(source)
    instrument_pairs(source)
    subprocess.run([cargo, "tree", "--offline", "--quiet", "-p", "sapphire_replay"],
                   cwd=source, env=env, stdout=subprocess.DEVNULL, check=True)
    probe.check(source / "Cargo.lock", HOOK_LOCK)
    binary = compile_arm(root, source, cargo, env, "support probe")
    for i, arm in enumerate(ARMS):
        yield arm, binary, dict(env, ARM=str(i))


def numeric_witnesses():
    """Independent integer-ratio model for each captured endpoint flip."""
    def exact(bits):
        return Fraction(struct.unpack("<f", struct.pack("<I", bits))[0])

    def r(x):
        if not x:
            return Fraction()
        magnitude = abs(x)
        exponent = magnitude.numerator.bit_length() - magnitude.denominator.bit_length()
        if magnitude < Fraction(2) ** exponent:
            exponent -= 1
        quantum = Fraction(2) ** max(-149, exponent - 23)
        return round(x / quantum) * quantum

    def dot(a, b):
        p, q, t = (r(u * v) for u, v in zip(a, b))
        return r(r(p + q) + t)

    out = []
    for row in (HERE.parent / "jolt/support_y/flips.csv").read_text().splitlines()[1:]:
        name, *raw = row.split(",")
        values = list(map(int, raw))
        x, y, z, w, dx, dy, dz, fused, split, old, new = map(exact, values)
        b, d = (x, y, z), (dx, dy, dz)
        common = r(r(dy * r(r(w*w) - dot(b, b))) + r(y * r(dot(b, d) * 2)))
        for second, expected in [(x * dz, fused), (r(x * dz), split)]:
            cross = r(r(z * dx) - second)
            require(r(common + r(cross * r(w * 2))) == expected, "rotation mismatch")
        h = abs(old)
        require(h > 0 and old == -new, "invalid endpoint pair")
        for local, point in [(fused, old), (split, new)]:
            require((-h if r(-h*local) > r(h*local) else h) == point, "wrong endpoint")
        out.append((name, values))
    require(len(out) == 61 and len({key for key, _ in out}) == 13, "wrong flip coverage")
    require(sum(row[8] == 0 for _, row in out) == 29, "tie coverage")
    return out


def check_trail(files, values, target):
    """Compare full 64-bit hashes at checkpoints and every archived low-16 sample."""
    ticks = {name: len(samples) - 1 for name, samples in values.items()}
    tables = m7_replays.trails(files[f"checksums.{target}.txt"], target, ticks)
    for name, rows in tables.items():
        start = 0
        for line in rows:
            tick, digest, *gap = line.split()
            end = int(tick)
            require(f"{values[name][end]:016x}" == digest, f"{name} at {tick}")
            low = "".join(f"{v & 65535:04x}" for v in values[name][start:end])
            require(low == "".join(gap), f"{name} before {tick}")
            start = end + 1


def read_run(folder, files, arm, log):
    host = "aarch64" if arm in BASE else "x86_64"
    expected = files[f"checksums.{host}.txt"].replace(b"architecture x86_64", b"architecture aarch64")
    require((folder / "checksums.aarch64.txt").read_bytes() == expected, f"checkpoints: {arm}")
    ticks = {f[:-8]: m7_replays.replay(data)[1] for f, data in files.items()
             if m7_replays.REPLAY.fullmatch(f)}
    require({p.name for p in folder.iterdir()} == {"checksums.aarch64.txt"} |
            {f"{key}.bin" for key in ticks}, f"bad output: {arm}")
    values = {}
    digest = sha256()
    for name, count in sorted(ticks.items()):
        data = (folder / (name + ".bin")).read_bytes()
        digest.update(name.encode("ascii") + b"\0" + sha256(data).digest())
        values[name] = struct.unpack(f"<{count + 1}Q", data)
    check_trail(files, values, host)
    events, changes, names = {}, [], []
    verdicts = []
    for line in log.splitlines():
        if line.startswith("RUN "):
            names.append(line[4:])
        elif line.startswith(("H ", "S ", "END ")):
            kind, tick, raw = line.split(" ", 2)
            numbers = [int(v) for v in re.findall(r"\d+", raw)]
            if kind == "END":
                require(len(numbers) == 11, "missing operand")
                changes.append((names[-1], int(tick), numbers))
            else:
                require(len(numbers) == (12 if kind == "H" else 5), "missing event field")
                events.setdefault((names[-1], int(tick)), []).append([kind, *numbers])
        elif line.startswith("ok "):
            require(", 0 allocations in the step," in line, "missing allocation gate")
            verdicts.append(line.split(":")[0][3:])
    if arm in ARMS:
        require(names == sorted(ticks), "wrong probe order")
    failed = re.findall(r"^FAILED ([-\w]+): diverged on aarch64:", log, re.M)
    wanted = [] if arm in BASE else sorted(m7_replays.DIFFERENCES)
    require(sorted(failed) == wanted and sorted(verdicts + failed) == sorted(ticks),
            f"unexpected replay outcomes: {arm}")
    return digest.hexdigest(), values, events, changes


def report(results):
    require(set(results) == {"full", "cross", "other", "stock", *ARMS}, "missing arm")
    stock, split = results["stock"][1], results["cross"][1]
    for key, (_, samples, events, _) in results.items():
        require(samples == (stock if key in BASE else split), f"full trace mismatch: {key}")
        if key in ARMS:
            expected = "passthrough" if key in BASE else "y"
            require(events == results[expected][2], f"event mismatch: {key}")

    changes = []
    before, after = results["passthrough"][2], results["y"][2]
    flips = results["y"][3]
    require([(key, nums) for key, _, nums in flips] == numeric_witnesses(), "changed witnesses")
    visited = Counter((key, tick) for key, tick, _ in flips)
    matched = Counter((key, tick) for key, tick, _ in results["observe"][3])
    require(len(visited) == 50 and matched == visited + Counter({("ward-whole-walk", 9637): 1}),
            "changed stock vs split support traversal")
    for name in sorted(stock):
        for tick, (old, new) in enumerate(zip(stock[name], split[name])):
            if old != new:
                key = name, tick
                require(before[key] != after[key] and any(e[:2] == key for e in flips), "unexplained tick")
                changes.append(dict(replay=name, tick=tick, stock=f"{old:016x}", split=f"{new:016x}",
                                    old=before[key], new=after[key]))
    require({(row["replay"], row["tick"]) for row in changes} ==
            {k for k in before.keys() | after.keys() if before.get(k) != after.get(k)},
            "missing event delta")
    return dict(revision=probe.PIN, ticks=sum(len(v) - 1 for v in stock.values()), replays=len(stock),
                hashes={k: v[0] for k, v in results.items()}, changes=changes,
                observer_calls=sum(matched.values()), closing_ticks=[tick for _, tick, _ in flips])


def run_native(root, repo):
    files = m7_replays.archive(repo, probe.PIN)
    require(m7_replays.validate(files, REPLAYS) == 90558, "wrong development pin")
    results = {}
    for name, runner, env in builds(root, repo):
        for n in (1, 2):
            output = root / f"{name}-{n}"
            pairs = root / f"{name}-{n}.pairs"
            context = dict(env, M7_PAIRS=str(pairs)) if name in ("passthrough", "inverse", "y") else env
            run = subprocess.run([runner, "check", "--dir", root / "source/tests/replays",
                                  "--out", output], env=context, cwd=root, capture_output=True)
            require(run.returncode == int(name not in BASE), f"unexpected return code: {name}")
            if "M7_PAIRS" in context:
                validate_pairs(pairs)
            sample = read_run(output, files, name, run.stderr.decode())
            require(sample == results.setdefault(name, sample), f"repeat mismatch: {name}")
    return report(results)


def validate_pairs(file):
    require(file.stat().st_size == 56169 * 52, "wrong number of segment pairs")
    probe.check(file, "8bc78e4a4f8439f782c321c591180c9577011f2056e58aa0cfa7688854a8f504")


def retained():
    file = HERE / "replay.json"
    probe.check(file, "bba57a3562f87a2ce89dd72b67db136c4372b006cffe8ce56eb600d832bc86cc")
    probe.check(HERE / "support.rs", "ce7af544a66f2a439ba9918e1fd0abdc3a8d8ce9dcb735e9a24f221f7779cbfb")
    probe.check(HERE / "pairs.rs", "b3446580855c89d3f88c84577c31dee44bf25c4260c5ea888cca94088f8ec226")
    probe.check(HERE.parent / "jolt/support_y/flips.csv",
                "560948713e28b2899d3c8d34e022ce464a251c67d997d40d1beff230d310fa61")
    data = json.loads(file.read_bytes())
    witnesses = numeric_witnesses()
    affected = {(name, tick) for (name, _), tick in zip(witnesses, data["closing_ticks"])}
    require(len(affected) == 50 and len(data["closing_ticks"]) == len(witnesses), "tick coverage")
    for row in data["changes"]:
        require((row["replay"], row["tick"]) in affected and row["old"] != row["new"] and
                row["stock"] != row["split"], "missing delta")
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=Path, help="rebuild from the trusted local Git object database")
    parser.add_argument("--pairs", type=Path, help="write validated GJK inputs to a new file after --engine")
    args = parser.parse_args()
    if args.pairs and (not args.engine or args.pairs.exists() or not args.pairs.parent.is_dir()):
        parser.error("--pairs requires --engine and a new file in an existing directory")
    expected = retained()
    print("Verified retained ARM64 data and 61 exact-rational rotation witnesses.")
    if args.engine:
        if sys.platform != "darwin" or platform.machine() != "arm64":
            parser.error("live replay requires macOS on ARM64")
        with TemporaryDirectory(prefix="m7-replay-math-") as tmp:
            root = Path(tmp).resolve()
            actual = run_native(root, args.engine.resolve())
            require(actual == expected, "unexpected live result")
            if args.pairs:
                with args.pairs.open("xb") as out:
                    out.write((root / "passthrough-1.pairs").read_bytes())
                validate_pairs(args.pairs)
        print("Matched both runs of all 10 arms, 52 replays and 90,558 steps per arm per run.")
    print("Six changed ticks across four replays. G1 host files remain frozen.")


if __name__ == "__main__":
    main()
