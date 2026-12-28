#!/usr/bin/env python3
"""Offline M6 incidence check. Requires a local engine Git repo at the pin, cached
Cargo dependencies, Rust 1.99.0 and macOS arm64. Run with the repo as sole argument.
The physics counters are inserted only in the temporary export.
"""
from pathlib import Path
import platform
import subprocess
import sys
import tempfile

PIN = "a73ae4fcc6ec799488fe037bdacd6dceb476742e"
HERE = Path(__file__).resolve().parent


def change(path, edits):
    text = path.read_text(encoding="utf-8")
    for old, new in edits:
        if text.count(old) != 1:
            raise ValueError(f"Expected one match in {path} for {old!r}")
        text = text.replace(old, new)
    path.write_text(text, encoding="utf-8")


def instrument(src):
    change(src / "lib.rs", [("mod query;", "mod query;\npub use query::take_probe;")])
    change(src / "query.rs", [
        ("use std::cell::Cell;", """use std::cell::Cell;
thread_local! { static PROBE: Cell<[u64; 7]> = const {Cell::new([0; 7])}; }
pub fn take_probe() -> [u64; 7] { PROBE.with(|v| v.take()) }
fn count(i: usize) {
    PROBE.with(|v| { let mut a = v.get(); a[i] += 1; v.set(a); });
}"""),
        ("let core = mover.core();\n        let area = mover.aabb(at);", """
        count(0);
        if matches!(selector, Selector::Mover { .. }) && matches!(mover, Convex::Capsule(_)) {
            count(1);
        }
        let core = mover.core();
        let area = mover.aabb(at);"""),
        ("consider(target, narrow::contact(&convex.core(), &entry.pose, &core, at, 0.0));", """
        let result = narrow::contact(&convex.core(), &entry.pose, &core, at, 0.0);
        if matches!((mover, convex), (Convex::Capsule(_), Convex::Box(_))) {
            count(2);
            let positive = result.is_some_and(|v| v.separation < 0.0);
            if positive { count(3); }
            if at.rotation == glam::Quat::IDENTITY && entry.pose.rotation == glam::Quat::IDENTITY {
                count(4);
                if positive { count(5); }
            }
        }
        consider(target, result);"""),
        ("StaticGeometry::Convex(target) => overlaps(&at, convex.shape(), &entry.pose, target.shape()),", """
        StaticGeometry::Convex(target) => {
            if matches!((&convex, target), (Convex::Capsule(_), Convex::Box(_))) { count(6); }
            overlaps(&at, convex.shape(), &entry.pose, target.shape())
        }""")
    ])


def run(repo, root):
    archive = root / "source.tar"
    subprocess.run(["git", "--no-replace-objects", "-C", repo, "archive", "--format=tar", "-o", archive,
                    PIN, "Cargo.toml", "Cargo.lock",
                    ".cargo", "crates", "apps", "game", "xtask", "tools", "content", "platform",
                    "tests/replays"], check=True)
    subprocess.run(["tar", "-xf", archive, "-C", root], check=True)
    subprocess.run([sys.executable, "-ISB", HERE.parent / "poses.py", "--inputs", root / "tests/replays"],
                   check=True, stdout=subprocess.DEVNULL)
    instrument(root / "crates/sapphire_physics/src")
    target = root / "target"
    libs = target / "debug"
    names = ("sapphire_replay", "sapphire_gameplay", "sapphire_core", "sapphire_physics")
    cargo = ["cargo", "+1.99.0", "build", "--frozen", "-j", "4", "--lib", "--target-dir", target]
    rustc = ["rustc", "+1.99.0", "--edition", "2024", "-L", f"dependency={libs / 'deps'}"]
    for name in names:
        cargo.extend(["-p", name])
        rustc.extend(["--extern", f"{name}={libs / ('lib' + name + '.rlib')}"])
    subprocess.run(cargo, cwd=root, check=True)
    subprocess.run([*rustc, HERE / "overlap_m6.rs", "-o", root / "check"], cwd=root, check=True)
    subprocess.run([root / "check"], cwd=root, check=True)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: python3 -ISB overlap_m6.py /path/to/engine")
    if sys.platform != "darwin" or platform.machine() != "arm64":
        raise SystemExit("Expected native macOS arm64 for this M6 reference.")
    with tempfile.TemporaryDirectory(prefix="overlap-m6-") as scratch:
        run(Path(sys.argv[1]).resolve(), Path(scratch).resolve())
