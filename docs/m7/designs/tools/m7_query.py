"""Check the M6 physics_bench capture and report whole-step timings in ns.

With a CSV path, check only the default run's shape, order and durations.
Neither mode evaluates qualification or estimates individual query costs.
"""
import argparse
import gzip
from hashlib import sha256
from io import BytesIO
from pathlib import Path
import zlib


HERE = Path(__file__).resolve().parent / "physics"
RAW = "fcbe93e480d80180c9d12cb9f45670ab821dac5ae01b7a9c81d7e5b65a0c8839"
CONSOLE = "79ae7de6d0b6aff7c9473f4d8e3c95027333c0a032215b0d9b78de08673ee3c6"
PATCH = "cfa9cf6ad25097f828c543379c034e83b1f9e6cf0ce6990f8988017c4e90a205"
CROWDS = (0, 28, 124)
CYCLES = range(1, 8)
LIMIT = 2 * 1024 * 1024  # Enough for 42,000 rows even at Duration::MAX.


def _read(path):
    if not path.is_file() or path.stat().st_size > LIMIT:
        raise ValueError(f"expected a regular file of at most {LIMIT} bytes at {path}")
    with path.open("rb") as stream:
        return stream.read(LIMIT + 1)


def _pinned(data, digest, name):
    if sha256(data).hexdigest() != digest:
        raise ValueError(f"{name} SHA-256 mismatch")


def _reference():
    compressed = _read(HERE / "raw.csv.gz")
    try:
        with gzip.GzipFile(fileobj=BytesIO(compressed)) as archive:
            raw = archive.read(LIMIT + 1)
    except (EOFError, gzip.BadGzipFile, zlib.error) as exc:
        raise ValueError("invalid raw.csv.gz") from exc
    _pinned(raw, RAW, "raw.csv")
    return raw


def _rounds(raw):
    """Require the exact ASCII records written by capture.patch before sorting."""
    lines = BytesIO(raw)
    if lines.readline() != b"cycle,extra_hurtboxes,tick,elapsed_ns\n":
        raise ValueError("invalid physics_bench CSV header")
    rounds = {}
    for cycle in CYCLES:
        for crowd in CROWDS:
            samples = []
            for tick in range(200, 2200):
                prefix = f"{cycle},{crowd},{tick},".encode("ascii")
                record = lines.readline()
                ns = record[len(prefix):-1]
                if (not record.startswith(prefix) or not record.endswith(b"\n")
                        or not 1 <= len(ns) <= 29 or not ns.isdigit() or ns.startswith(b"0")
                        or int(ns) >= (1 << 64) * 10**9):
                    raise ValueError(f"expected {prefix.decode()} followed by a positive duration in ns")
                samples.append(int(ns))
            rounds[cycle, crowd] = sorted(samples)
    if lines.read(1):
        raise ValueError("extra data after 42000 steps")
    return rounds


def _native_summary(rounds, crowd):
    """Mirror M6 support/rounds.rs, including zero-based p99 offset 1980."""
    def us(ns):
        return f"{ns / 1e9 * 1e6:.2f}"

    groups = [rounds[cycle, crowd] for cycle in CYCLES]
    pooled = sorted(ns for group in groups for ns in group)
    medians = [group[1000] for group in groups]
    index = medians.index(min(medians))
    quiet = groups[index]
    return (f"{crowd + 6:4d} bodies: all 14000 steps: median {us(pooled[7000])} "
            f"({us(min(medians))} to {us(max(medians))} by round), "
            f"p99 {us(pooled[13860])}, worst {us(pooled[-1])}; quietest round, {index + 1}: "
            f"median {us(quiet[1000])}, p99 {us(quiet[1980])}, worst {us(quiet[-1])}")


def check(path=None):
    """Return one-based nearest ranks 1900, 1980 and 2000 for each round."""
    rounds = _rounds(_reference() if path is None else _read(Path(path)))
    if path is None:
        _pinned(_read(HERE / "capture.patch"), PATCH, "capture.patch")
        console = _read(HERE / "capture.txt")
        _pinned(console, CONSOLE, "capture.txt")
        expected = [_native_summary(rounds, crowd) for crowd in CROWDS]
        if console.decode("utf-8").splitlines()[2:5] != expected:
            raise ValueError("M6 console summary differs from captured steps")
    return {key: (ns[1899], ns[1979], ns[1999]) for key, ns in rounds.items()}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv", type=Path, nargs="?", help="uncompressed CSV from a new run")
    args = parser.parse_args(argv)
    try:
        rows = check(args.csv)
    except (OSError, ValueError) as exc:
        parser.error(str(exc))
    print("Reference SHA-256 and M6 console verified." if args.csv is None
          else "New CSV checked for shape, chronology and durations only.")
    print("42000 whole steps. One-based nearest ranks 1900, 1980, 2000 per round.")
    print("cycle,extra_hurtboxes,p95_ns,p99_ns,max_ns")
    for (cycle, crowd), values in rows.items():
        print(cycle, crowd, *values, sep=",")
    print("Ranges across seven rounds (ns)")
    for crowd in CROWDS:
        columns = zip(*(rows[cycle, crowd] for cycle in CYCLES))
        ranges = [f"{min(col)}..{max(col)}" for col in columns]
        print(f"{crowd + 6:3d} bodies ({crowd} extra)  p95 {ranges[0]}  p99 {ranges[1]}  max {ranges[2]}")


if __name__ == "__main__":
    main()
