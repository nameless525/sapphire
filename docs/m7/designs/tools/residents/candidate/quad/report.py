"""Check and report the two six-way D24 captures. New runs may use uncompressed CSV."""
import argparse
import gzip
from hashlib import sha256
from pathlib import Path
from statistics import median
import sys
import zlib

HERE = Path(__file__).resolve().parent
if __package__:
    from ... import summarize as base
else:
    sys.path.append(str(HERE.parents[1]))
    import summarize as base


ARMS = ("split", "quad", "words", "parity", "radix", "compact")
HEADER = ("m", "case", "pair", "seed", "n", "route", "probes", "wrap", "moves", "prefix") + tuple(
    name + "_ns" for name in ARMS)
SEEDS = (0x5bea2107, 0xbc34e6d9)
ORDERS = 720
LIMIT = 4 * 1024 * 1024  # Compressed and expanded. The retained captures expand to about 1.1 MB.
# Frozen fixture columns and work counters, excluding machine-dependent timing. These belong to
# the selector of 12 December. A capture of the present tree needs new values.
WORK = {
    SEEDS[0]: "c8fe075a336d9634002c2efda5c065b9239ad4110db6645363d46c8b1a5304f4",
    SEEDS[1]: "d7a5d33e5f46a91da1be4d7b85154f6f3d9be34b5c5ce8204e14e03ba2914903",
}


def parse(data, seed):
    """Require a full permutation cycle for each case in fixed fixture order."""
    lines = data.split("\n")
    if (lines[0] != ",".join(HEADER) or lines[-1] or
            len(lines) != 2 + ORDERS * len(base.PROFILES) * len(base.CASES)):
        raise ValueError("unexpected CSV header, extent or missing final newline")
    groups = {}
    digest = sha256()
    index = 0
    for m, cap, _ in base.PROFILES:
        for case in base.CASES:
            rows = groups[cap, case] = []
            live = {"dense": 19*cap//20, "half": cap//2, "sparse": cap//16}.get(case, cap)
            fewest, limit = base.prefix_bounds(live, cap)
            for pair in range(ORDERS):
                index += 1
                row = base.decode(lines[index], HEADER)
                target = seed ^ (((pair+ORDERS)*0x7f4a7c15) & 0xffffffff)
                route = row["route"]
                if (tuple(row[k] for k in HEADER[:5]) != (m, case, pair, target, live)
                        or route not in ("direct", "cursor")):
                    raise ValueError(f"fixture or round mismatch at line {index+1}")
                probes, wrap, moves, prefix = (row[k] for k in HEADER[6:10])
                if (not live <= probes <= 16*live or wrap*(wrap+1)//2 > probes-live
                        or moves > probes-live or any(not row[k] for k in HEADER[10:])):
                    raise ValueError(f"invalid work or zero time at line {index+1}")
                if route == "cursor":
                    if not fewest <= prefix <= limit or wrap > 4095 or probes == live or moves > 15*live//2:
                        raise ValueError(f"invalid cursor at line {index+1}")
                elif prefix not in (0, limit):
                    raise ValueError(f"unexpected direct prefix at line {index+1}")
                if case == "ascending":
                    original = groups[cap, "random"][pair]
                    if moves or (probes, wrap) != (original["probes"], original["wrap"]):
                        raise ValueError("ascending order must preserve random homes without inversions")
                if case == "wrapped" and (probes != 11*live or wrap != 20 or moves > live//2):
                    raise ValueError("invalid wrapped pairs")
                if case == "injective" and probes != live:
                    raise ValueError("injective fixture collided")
                if case == "sequential" and pair and any(row[k] != rows[0][k] for k in HEADER[6:10]):
                    raise ValueError("sequential IDs depend on seed")
                digest.update((lines[index].rsplit(",", len(ARMS))[0] + "\n").encode("ascii"))
                rows.append(row)
    if digest.hexdigest() != WORK.get(seed):
        raise ValueError("fixture or deterministic work changed")
    return groups


def times(rows, arm):
    samples = sorted(r[arm + "_ns"] for r in rows)
    return median(samples), samples[(95*len(samples)-1)//100]


def gains(rows, candidate, control):
    return tuple(100*(1-a/b) for a, b in zip(times(rows, candidate), times(rows, control)))


def hits(rows, control):
    return sum(10*r["parity_ns"] <= 3*r[control + "_ns"] for r in rows)


def read(path):
    if not path.is_file() or path.stat().st_size > LIMIT:
        raise ValueError(f"expected a regular file of at most {LIMIT} bytes at {path}")
    try:
        with (gzip.open(path, "rb") if path.suffix == ".gz" else path.open("rb")) as stream:
            data = stream.read(LIMIT + 1)
    except (EOFError, gzip.BadGzipFile, zlib.error) as exc:
        raise ValueError(f"invalid gzip data at {path}") from exc
    if len(data) > LIMIT:
        raise ValueError(f"expanded capture exceeds {LIMIT} bytes at {path}")
    return data.decode("ascii")


def report(groups):
    print("cap case (median/p95 us)", *ARMS, "| parity savings vs split / words / compact (%) | >=70% vs compact")
    for (cap, case), rows in groups.items():
        def timing(arm):
            return "/".join(f"{t/1000:.2f}" for t in times(rows, arm))

        def gain(arm):
            return "/".join(f"{g:+.2f}" for g in gains(rows, "parity", arm))

        print(cap, case, *map(timing, ARMS), "|", gain("split"), gain("words"), gain("compact"),
              "|", hits(rows, "compact"), "/", len(rows))
        if case == "random":
            for wrapped in (False, True):
                part = [r for r in rows if bool(r["wrap"]) == wrapped]
                print("   spill" if wrapped else "   no spill", hits(part, "compact"), "/", len(part),
                      "vs compact", *("%.2f%%" % g for g in gains(part, "parity", "compact")))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("paths", type=Path, nargs="*", help="first and second CSV or CSV.gz")
    paths = parser.parse_args().paths or [HERE / "first.csv.gz", HERE / "second.csv.gz"]
    if len(paths) != 2:
        parser.error("supply both captures in seed order")
    for path, seed in zip(paths, SEEDS):
        print(path.name)
        report(parse(read(path), seed))
