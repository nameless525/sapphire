"""Check retained GJK evidence, or rebuild the native offline probe."""
import argparse
import os
from pathlib import Path
import re
import runpy
from statistics import median
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.append(str(HERE.parents[2]))
from glam.verify import FLAGS, TARGET, check, require, stage_cache

SUMMARY = ("rows=56169 inside=9 far=21941 proximity=0 closest=34219 mover_supports=165471 "
           "ties=46147 lengths={2: 6693, 3: 45835, 4: 3635, 5: 4, 10: 2} "
           "native_diffs=9 closest_diffs=[7, 8, 9, 3]")


def retained_cold():
    for name, digest in [
        ("cold.txt", "b64e20fab55ed854360099130538370e0a386c1c904c9c000a49741f168c94ca"),
        ("cold.rs", "b0bd7995a7047fbde70db33851e420832e0fd624f620aafa622e2f42202eb7b5"),
        ("main.rs", "ad2f83594a6ca4a45e3288dd815b7b4e4cdc3f3c6a20be56b3c6517606266e13"),
        ("timing.rs", "740a713e9fc2751dfce50cd952351604d1b1a065044725e21557d9ef8d9e3025"),
        ("Cargo.toml", "a899e75c2e1e38499ec394564f7dfa4437f35b3943e04aa8598c9e9c63954604"),
        ("Cargo.lock", "d7eb729cc9058e1dce8003cb08d9d19c02405112ecb1ace28048f0de98b24e68"),
    ]:
        check(HERE / name, digest)
    return (HERE / "cold.txt").read_bytes()


def retained_timings():
    for name, digest in [
        ("cold-first.txt", "ab67a2e8d8268df85915fd393ab7879dc7d22cb6d5409ff2e6a3d149ec3184e2"),
        ("cold-second.txt", "4397d638b3d722f9d6232377bf9f441dffa7e8c4b3aaa4838c1dfe0b93f7a24b"),
    ]:
        check(HERE / name, digest)
        yield (HERE / name).read_text()


def summarize_cold(log):
    first, header, *rows = log.splitlines()
    require(first == SUMMARY and header == "group,pair,rows,reps,axis_ns,cold_ns",
            "wrong cold timing capture")
    sizes = {"all": 56169, "same": 7365, "mixed2": 2818, "mixed3": 42345, "mixed4plus": 3641}
    require(len(rows) == len(sizes) * 16, "incomplete cold timings")
    for group, size in sizes.items():
        times = []
        for i in range(16):
            name, *fields = rows.pop(0).split(",")
            pair, n, reps, y, w = map(int, fields)
            require(name == group and pair == i and n == size and min(y, w) > 0
                    and reps == (56169 * 8 + n - 1) // n, "bad cold pair")
            times.append((y / (n * reps), w / (n * reps), 100 * (1 - w / y)))
        axis, cold, savings = zip(*times)
        print(f"{group} ns/measure Y {median(axis):.3f} -> W {median(cold):.3f}  "
              f"paired savings {median(savings):.2f}% [{min(savings):.2f}%, {max(savings):.2f}%]  "
              f"wins {sum(s > 0 for s in savings)}/{len(times)}")


def summarize(log):
    first, header, *rows = log.splitlines()
    require(first == SUMMARY and header == "pair,measures,full_ns,axis_ns", "wrong capture or header")
    require(len(rows) == 16, "incomplete timings")
    times = []
    for i, row in enumerate(rows):
        index, count, full, axis = map(int, row.split(","))
        require(index == i and count == 56169 * 8 and min(full, axis) > 0, "bad pair")
        times.append((full / count, axis / count, 100 * (1 - axis / full)))
    full, axis, savings = zip(*times)
    print(f"ns/measure {median(full):.3f} -> {median(axis):.3f}  "
          f"paired savings {median(savings):.2f}% [{min(savings):.2f}%, {max(savings):.2f}%]  "
          f"wins {sum(s > 0 for s in savings)}/{len(times)}")


TABLE = runpy.run_path(str(HERE.parents[2] / "fp_gate/fused.py"))
FUSED_ARM64, FMA_THUNK_ARM64 = TABLE["ARM64"], TABLE["LIBM"]
# The binary keeps stock glam bodies on purpose as the full-support arm. They must stay fused.
STOCK = re.compile(r"7SegmentNt.*13support_point|20support_point_toward")


def inspect(binary):
    asm = subprocess.check_output(["otool", "-tvV", binary], text=True)
    bodies = re.split(r"(?m)^(__R\w+|_[\w.$]+):\n", asm)

    # Audit every symbol except the stock support bodies, not just the named ones.
    total_syms = stock_fused = 0
    for sym, body in zip(bodies[1::2], bodies[2::2]):
        total_syms += 1
        for line in body.splitlines():
            parts = line.split()
            if len(parts) < 2:
                continue
            op = parts[1].split(".")[0]
            if STOCK.search(sym):
                stock_fused += bool(FUSED_ARM64.match(op))
                continue
            require(not FUSED_ARM64.match(op) and not FMA_THUNK_ARM64.search(line),
                    f"fused operation or libm FMA thunk in {sym}: {line.strip()}")
    require(total_syms > 0, "empty disassembly")
    require(stock_fused > 0, "the stock support control lost its fused operations")

    def instructions(pattern):
        body, = [s for n, s in zip(bodies[1::2], bodies[2::2]) if re.search(pattern, n)]
        ops = [line.split()[1].split(".")[0] for line in body.splitlines() if len(line.split()) >= 2]
        require(ops and not any(FUSED_ARM64.match(op) for op in ops),
                f"missing body or fused operation in {pattern}")
        return ops

    require("blr" in instructions("7measure$") and "blr" in instructions("14closest_points"),
            "indirect dispatch lost")
    for arm in (0, 1):
        instructions(f"4scanKb{arm}_")
        ops = instructions(f"5MoverKb{arm}_.*13support_point")
        require(ops[-1] == "ret" and ops.count("fcmp") == 1, "missing endpoint selection")
        if arm:
            require(ops[ops.index("fcmp") - 1] == "fmul", "missing rounded endpoint product")
        print(f"axis={arm} mover support instructions={len(ops)}")
    instructions("9memo_scan$")
    for observer in ("u", "R.*5Trace"):
        ops = instructions(f"4Memo{observer}E.*13support_point")
        require(ops.count("fcmp") == 1 and ops[ops.index("fcmp") - 1] == "fmul"
                and "tbz" in ops, "missing rounded product or cold cache branch")


def run(pairs, root, bench, bench_cold=False):
    cold = retained_cold()
    stage_cache(root / "cargo/registry", HERE / "Cargo.lock")
    env = dict(os.environ, CARGO_HOME=str(root / "cargo"), CARGO_TARGET_DIR=str(root / "target"),
               CARGO_NET_OFFLINE="true", RUSTUP_AUTO_INSTALL="0", MACOSX_DEPLOYMENT_TARGET="14.0",
               RUSTFLAGS=FLAGS)
    version = subprocess.check_output(["rustc", "+1.99.0", "-vV"], env=env, text=True)
    require(f"host: {TARGET}" in version, "expected native ARM64 macOS")
    subprocess.run(["cargo", "+1.99.0", "build", "--release", "--frozen", "-j3"],
                   cwd=HERE, env=env, check=True)
    binary = root / "target/release/gjk-support-y"
    inspect(binary)
    require(subprocess.check_output([binary, pairs], text=True).strip() == SUMMARY, "probe drift")
    print(SUMMARY)
    for _ in range(2):
        require(subprocess.check_output([binary, pairs, "--cold"]) == cold, "cold cache drift")
    print(cold.decode().splitlines()[-1])
    if bench_cold:
        for _ in range(2):
            log = subprocess.check_output([binary, pairs, "--bench-cold"], text=True)
            print(log, end="")
            summarize_cold(log)
    if bench:
        for _ in range(2):
            log = subprocess.check_output([binary, pairs, "--bench"], text=True)
            print(log, end="")
            summarize(log)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", type=Path)
    parser.add_argument("--bench", action="store_true")
    parser.add_argument("--bench-cold", action="store_true", help="time strict Y-only versus W")
    args = parser.parse_args()
    if args.pairs:
        with tempfile.TemporaryDirectory() as tmp:
            run(args.pairs, Path(tmp), args.bench, args.bench_cold)
    elif args.bench or args.bench_cold:
        parser.error("timings need --pairs")
    else:
        print(retained_cold().decode().splitlines()[-1])
        for log in retained_timings():
            summarize_cold(log)
        for name, digest in [
            ("first.txt", "695b94d9f6770de6a2d518c47e0fc2b8553bd4eb8b94b2e5b2116184de36eec0"),
            ("second.txt", "5233f6e98b9c2bd0c40b1979011926f4cf4cb96df322f6d468ad15c22b27d115"),
        ]:
            check(HERE / name, digest)
            summarize((HERE / name).read_text())
