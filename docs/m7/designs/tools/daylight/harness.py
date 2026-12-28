"""Off-tree builds and strict timing records shared by the two D39 probes."""
import csv
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
BACKEND = HERE.parent / "metal" / "backend"


def timings(stream, header, cases, arms, warmup, measured=40):
    """Validate the complete forward/reverse rotation before pairing by round."""
    rows = csv.DictReader(stream)
    if rows.fieldnames != header:
        raise ValueError("unexpected daylight CSV header")
    results = {}
    for key, batch in cases:
        group = results[key] = {arm: [] for arm in arms}
        previous = {}
        for r in range(warmup + measured):
            order = range(len(arms))
            for slot, offset in enumerate(reversed(order) if r % 2 else order):
                arm = arms[(r // 2 + offset) % len(arms)]
                expected = [str(v).lower() for v in (*key, r, slot, arm, batch)]
                row = next(rows, None)
                if not row or None in row or [row[k] for k in header[:-4]] != expected:
                    raise ValueError(f"missing or mismatched batch {expected}")
                digest = row["digest"]
                if not digest or len(digest) != 16 or any(c not in "0123456789abcdef" for c in digest):
                    raise ValueError("invalid strip digest")
                if previous.get(arm) == digest:
                    raise ValueError("stale strip digest")
                previous[arm] = digest
                times = [row[k] for k in header[-4:-1]]
                if any(not t or not t.isdecimal() or not 0 < int(t) < 2**64 for t in times):
                    raise ValueError("invalid time")
                parts = [int(t) / (1000 * batch) for t in times]
                if r >= warmup:
                    group[arm].append((*parts, sum(parts)))
    if next(rows, None):
        raise ValueError("unexpected extra batches")
    return results


def prepare(root):
    """Keep the kit's locked crates and RenderCore's Rust edition."""
    src = root / "src"
    (src / "lighting").mkdir(parents=True)
    for file in ("Cargo.lock", "rust-toolchain.toml"):
        shutil.copyfile(BACKEND / file, root / file)
    manifest = (BACKEND / "Cargo.toml").read_text(encoding="utf-8")
    (root / "Cargo.toml").write_text(manifest.replace('edition = "2024"', 'edition = "2021"'), encoding="utf-8")
    for file in ("wgsl_rules.rs", "lighting/dfg.rs"):
        shutil.copyfile(HERE.parent / file, src / file)
    shutil.copyfile(HERE.parent / "render_core_v2.rs", src / "r8.rs")
    shutil.copyfile(HERE / "device.rs", src / "device.rs")
    return src


def build(root):
    subprocess.run(["cargo", "build", "--offline", "--locked", "--release", "--target-dir", "target"],
                   cwd=root, check=True)
    return root / "target" / "release" / "m7-metal-backend"
