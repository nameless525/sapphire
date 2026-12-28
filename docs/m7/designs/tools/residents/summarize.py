"""Validate and summarize a resident restore capture directory offline."""
import argparse
from pathlib import Path
import re
from statistics import median

ROOT = Path(__file__).resolve().parent
PROFILES = ((30208, 25000, 312512500), (120832, 100000, 4999816593))
CASES = ("random", "ascending", "dense", "wrapped", "sequential", "injective", "half", "sparse")
METHODS = ("direct", "adaptive", "by_id", "radix", "heap")
SOA = ("soa",)
PHASES = ("select", "count", "sweep", "place")
STRESS = ("adaptive_accept", "adaptive_deny", "heap", "direct_stop")
FIELDS = ("m", "case", "pair", "seed", "n", "route", "probes", "wrap",
          "direct_moves", "adaptive_moves", "prefix_probes")
PAIRS = 32


def prefix_bounds(n, cap):
    """Selector probes of a cursor row, fewest and most. Below 30% load 64 repeats are allowed."""
    return (66, 256) if 10*n < 3*cap else (2, cap//32)


def check_sample(row, case, cap, pair, groups):
    n = {"dense": 19*cap//20, "half": cap//2, "sparse": cap//16}.get(case, cap)
    seed = 0x12345678 ^ (((pair+2)*0x7f4a7c15) & 0xffffffff)
    if (row["n"], row["seed"]) != (n, seed):
        raise ValueError(f"expected n={n}, seed={seed}")
    # The selector chooses by population, so one case can hold both routes.
    route = row["route"]
    if route not in ("direct", "cursor"):
        raise ValueError("invalid route")
    probes, wrap = row["probes"], row["wrap"]
    direct, adaptive, prefix = row["direct_moves"], row["adaptive_moves"], row["prefix_probes"]
    # Crossing entries land at distinct indices >= 0, each at least one step past its home.
    if not n <= probes <= 16*n or wrap*(wrap+1)//2 > probes-n or direct > probes-n:
        raise ValueError("inconsistent probes, crossings or direct moves")
    fewest, limit = prefix_bounds(n, cap)
    if route == "cursor":
        # Each repeated home needs an earlier probe. Each tie of k <= 16 has <= k(k-1)/2 inversions.
        if not fewest <= prefix <= limit or wrap > 4095 or probes == n:
            raise ValueError("invalid cursor prefix or displacement")
        if adaptive > min(probes-n, 15*n//2):
            raise ValueError("impossible tie inversion count")
    elif prefix not in (0, limit) or adaptive != direct:
        # Zero means consecutive IDs, or a capture made before direct rows reported the probe.
        raise ValueError("unexpected direct prefix or move count")

    if case == "ascending":
        random = groups[cap, "random"][pair]
        if adaptive or (probes, wrap) != (random["probes"], random["wrap"]):
            raise ValueError("ascending must preserve random homes and have no inversions")
    if case == "wrapped" and (probes != 11*n or wrap != 20 or adaptive > n//2):
        raise ValueError("invalid wrapped pairs")
    if case == "injective" and probes != n:
        raise ValueError("collision in injective fixture")
    if case == "sequential" and pair:
        first = groups[cap, case][0]
        if any(row[k] != first[k] for k in ("probes", "wrap", "direct_moves")):
            raise ValueError("sequential IDs are independent of seed")


def decode(line, header):
    cells = line.split(",")
    if len(cells) != len(header):
        raise ValueError("missing row or incorrect field count")
    row = dict(zip(header, cells))
    for key, value in row.items():
        if key in ("case", "route"):
            continue
        if not re.fullmatch(r"0|[1-9][0-9]{0,19}", value) or int(value) >= 2**64:
            raise ValueError(f"invalid unsigned integer for {key}")
        row[key] = int(value)
    return row


def parse(text, stress=False):
    """Read the exact unquoted decimal rows emitted by resident.rs in round order."""
    fields = ("m", "pair", "n", "probes") if stress else FIELDS
    lines = text.split("\n")
    # Captures made before the columnar arm have no soa_ns column.
    soa = SOA if "soa_ns" in lines[0].split(",") else ()
    metrics = STRESS if stress else METHODS + soa + PHASES
    header = fields + tuple(k + "_ns" for k in metrics)
    if lines[0] != ",".join(header):
        raise ValueError("unexpected CSV header")
    cases = (None,) if stress else CASES
    if len(lines) != len(PROFILES)*len(cases)*PAIRS + 2 or lines[-1]:
        raise ValueError("missing or extra rows, or missing final newline")
    groups = {}
    index = 0
    for m, cap, cost in PROFILES:
        for case in cases:
            rows = groups[cap, case] = []
            for pair in range(PAIRS):
                index += 1
                try:
                    row = decode(lines[index], header)
                    if (row["m"], row.get("case"), row["pair"]) != (m, case, pair):
                        raise ValueError(f"expected m={m}, case={case}, pair={pair}")
                    if stress:
                        if (row["n"], row["probes"]) != (cap, cost):
                            raise ValueError("unexpected stress count or probes")
                    else:
                        check_sample(row, case, cap, pair, groups)
                    for key in metrics:
                        unused = key in PHASES and row["route"] != "cursor"
                        if (row[key + "_ns"] == 0) != unused:
                            raise ValueError(f"invalid {key}_ns for this route")
                    rows.append(row)
                except ValueError as exc:
                    raise ValueError(f"line {index+1}: {exc}") from exc
    return groups


def load(path, stress=False):
    try:
        return parse(path.read_text(encoding="ascii"), stress)
    except ValueError as exc:
        raise ValueError(f"{path}: {exc}") from exc


def times(rows, key):
    values = sorted(r[key + "_ns"] for r in rows)
    return median(values) / 1000, values[(19*len(values) + 19)//20 - 1] / 1000  # nearest rank p95


def gains(rows):
    baseline = map(min, times(rows, "direct"), times(rows, "by_id"))
    return tuple(100*(1-a/b) for a, b in zip(times(rows, "adaptive"), baseline))


def hits(rows):
    return sum(10*r["adaptive_ns"] <= 3*min(r["direct_ns"], r["by_id_ns"]) for r in rows)


def format_times(rows, keys):
    return " ".join("%9.1f/%-9.1f" % times(rows, k) for k in keys)


def report(root):
    samples = load(root / "samples.csv")
    stress = load(root / "stress.csv", stress=True)
    print("median/p95 microseconds")
    print("cap case          direct              adaptive             by_id              radix              heap          gain% med/p95")
    for (cap, case), rows in samples.items():
        gain = " / ".join(f"{g:+.1f}" for g in gains(rows))
        print(f"{cap:6} {case:<10}", format_times(rows, METHODS), gain)

    print("cap case        paired >=70%    median P, prefix probes, direct moves, adaptive moves")
    for (cap, case), rows in samples.items():
        counts = [median(r[k] for r in rows)
                  for k in ("probes", "prefix_probes", "direct_moves", "adaptive_moves")]
        print(f"{cap:6} {case:<10} {hits(rows):2}/32", *counts)

    print("cap case          select             count               sweep               place             cursor runs")
    for (cap, case), rows in samples.items():
        rows = [r for r in rows if r["route"] == "cursor"]
        if rows:
            print(f"{cap:6} {case:<10}", format_times(rows, PHASES), len(rows))

    if all("soa_ns" in rows[0] for rows in samples.values()):
        print("cap case        columnar cursor, 4 B input rows and a reserved 16C staging buffer")
        for (cap, case), rows in samples.items():
            print(f"{cap:6} {case:<10}", format_times(rows, SOA))

    print("cap             adaptive accept     adaptive deny      heap            scalar stop")
    for (cap, _), rows in stress.items():
        print(f"{cap:6}", format_times(rows, STRESS))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", nargs="?", type=Path, default=ROOT)
    try:
        report(parser.parse_args().directory)
    except (OSError, ValueError) as exc:
        parser.error(str(exc))
