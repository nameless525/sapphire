#!/usr/bin/env python3
"""Reconstruct M6 boundary pose incidence offline from ordered ARM64 masks.

Read-only. See poses.rs for pinned native reproduction. Only that replay can
check actor identities, physics state, commands, gate reasons and pose equality.
"""
import argparse
from collections import Counter
import gzip
from hashlib import sha256
from io import BytesIO
from itertools import groupby
from pathlib import Path
import re
import zlib

HERE = Path(__file__).resolve().parent
SOURCE = "22493a3dd0d854337d5f974fc9bce1172a3782133d14c8fed6d0311716b6444b"
INPUTS = "3caa146eab241dd7803c0db2e8118f803f184f004defc928b80a88552e98b1c6"
RAW = "795b9c4c98c9676e48eef53a35516ff1f920d6175bc7b5756a230db95bf0a76e"
SUMMARY = "8db74f28d31947700a8a9aff75fea70e0b7d5cef7cfebc235f8b237c553795d7"
LIMIT = 4 * 1024 * 1024
HEADER = ("name,ticks,max_actors,rows,unchanged,guarded_skips,stable_roster_ticks,all_equal_ticks,"
          "live,off_field,no_controller,nonlive_checks,comparable,defeated,defeated_skips,"
          "nondefeated_reselected,zero_delta,nondefeated_zero,nondefeated_zero_reselected,"
          "cold_rows,command_rows,changed_roster_rows\n")
TICKS = (b"name,tick,rows,live,off_field,no_controller,nonlive_checks,gate,equal_bits,"
         b"defeated_bits,zero_delta_bits\n")
ROW = re.compile(rb"[a-z0-9_-]{1,64}" + rb",(0|[1-9][0-9]{0,5})" * 6
                 + rb",(cold|command|roster|compare)" + rb",(0|[1-9a-f][0-9a-f]{0,31})" * 3 + rb"\n")


def read(path, limit, packed=False):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > limit:
        raise ValueError(f"expected a regular file of at most {limit} bytes at {path}")
    try:
        with (gzip.open(path, "rb") if packed else path.open("rb")) as stream:
            data = stream.read(limit + 1)
    except (EOFError, gzip.BadGzipFile, zlib.error) as exc:
        raise ValueError(f"invalid gzip data at {path}") from exc
    if len(data) > limit:
        raise ValueError(f"expanded data exceeds {limit} bytes at {path}")
    return data


def check_inputs(root):
    # Same name-NUL-SHA256 framing as m7_replays.validate, including both trails.
    digest = sha256()
    for path in sorted(root.iterdir()):
        digest.update(path.name.encode("ascii") + b"\0" + sha256(read(path, 400_000)).digest())
    if digest.hexdigest() != INPUTS:
        raise ValueError("tests/replays SHA-256 mismatch")


def selector(rows):
    """Four probes in roster order, expressed as bits of the original roster."""
    n = len(rows)
    if not n:
        return 0
    return (1 << rows[0] | 1 << rows[n // 3] | 1 << rows[2 * n // 3] | 1 << rows[-1])


popcount = getattr(int, "bit_count", lambda bits: bin(bits).count("1"))  # Python 3.9


def reconstruct(data):
    stream = BytesIO(data)
    if stream.readline() != TICKS:
        raise ValueError("invalid pose tick header")
    last = b""
    for name, group in groupby(stream, key=lambda row: row.partition(b",")[0]):
        if name <= last:
            raise ValueError("replays must be unique and sorted")
        last = name
        peak = rows = same = skips = stable = all_equal = comparable = 0
        live = off = missing = absent = known = retired = 0
        defeated = fallen_skips = reselected = zero = active_zero = selected_zero = 0
        excluded = Counter()
        previous = sampled = None
        for tick, row in enumerate(group, 1):
            match = ROW.fullmatch(row)
            if not match:
                raise ValueError(f"noncanonical pose record at tick {tick}")
            number, n, actors, bench, unbound, gone = map(int, match.groups()[:6])
            gate = match[7]
            eq, dead, frozen = (int(v, 16) for v in match.groups()[7:])
            compare = gate == b"compare"
            if (number != tick or not 1 <= n <= 128 or actors != n + bench + unbound
                    or actors + gone < known or gone < retired or max(eq, dead, frozen) >= 1 << n
                    or (gate == b"cold") != (tick == 1) or (not compare and eq)
                    or (compare and previous != (n, dead))):
                raise ValueError(f"inconsistent pose record {name!r} tick {tick}")
            known, retired, previous = actors + gone, gone, (n, dead)
            peak = max(n, peak)
            rows += n
            live += actors
            off += bench
            missing += unbound
            absent += gone
            defeated += popcount(dead)
            zero += popcount(frozen)
            active_zero += popcount(frozen & ~dead)
            if not compare:
                excluded[gate] += n
                continue
            stable += 1
            comparable += n
            matches = popcount(eq)
            same += matches
            all_equal += matches == n
            if not matches:
                continue
            # Cache only the ordinals, never the eligibility or vote.
            if sampled != previous:
                sampled = previous
                sample = selector(range(n))
                active_sample = sample if not dead else selector(
                    [i for i in range(n) if not dead & (1 << i)])
            if eq & sample:
                skips += matches
                fallen_skips += popcount(eq & dead)
            if eq & active_sample:
                reselected += popcount(eq & ~dead)
                selected_zero += popcount(eq & ~dead & frozen)
        yield (name.decode("ascii"), tick, peak, rows, same, skips, stable, all_equal, live, off,
               missing, absent, comparable, defeated, fallen_skips, reselected, zero, active_zero,
               selected_zero, excluded[b"cold"], excluded[b"command"], excluded[b"roster"])


def verify(compare=None):
    summary = read(HERE / "poses.csv", 8192)
    raw = read(HERE / "pose_ticks.csv.gz", LIMIT, packed=True)
    for name, data, expected in (("poses.rs", read(HERE / "poses.rs", 32768), SOURCE),
                                 ("pose_ticks.csv", raw, RAW), ("poses.csv", summary, SUMMARY)):
        if sha256(data).hexdigest() != expected:
            raise ValueError(f"{name} SHA-256 mismatch")
        if compare and name.endswith(".csv") and read(compare / name, LIMIT) != data:
            raise ValueError(f"fresh {name} differs from pinned capture")
    records = list(reconstruct(raw))
    text = HEADER + "".join(",".join(map(str, row)) + "\n" for row in records)
    if text.encode("ascii") != summary:
        raise ValueError("per-tick reconstruction differs from poses.csv")
    if len(records) != 52 or sum(row[1] for row in records) != 90558:
        raise ValueError("unexpected ARM64 coverage")
    fields = HEADER.strip().split(",")[1:]
    return {k: (max if k == "max_actors" else sum)(col)
            for k, col in zip(fields, list(zip(*records))[1:])}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--inputs", type=Path, help="also verify the pinned M6 tests/replays directory")
    parser.add_argument("--compare", type=Path, help="also compare both fresh uncompressed CSV files")
    args = parser.parse_args(argv)
    try:
        if args.inputs:
            check_inputs(args.inputs)
        print(verify(args.compare))
    except (ValueError, OSError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
