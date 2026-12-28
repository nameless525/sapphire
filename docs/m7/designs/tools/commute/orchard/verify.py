"""Recompute every emitted crossing with the D44 Python sweep and the W15 reader."""
from argparse import ArgumentParser
from io import BytesIO
from pathlib import Path
from struct import Struct, pack
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import test_m7_orchard_native as d44

WIRE = Struct("<44s4IQQHIB")
EPOCH = 49708 * 86400
N = 28 * 864


def compare(native, mode, readback):
    eco, q = d44.eco, d44.Q
    raw = d44.run(native, mode)
    if len(raw) != N * WIRE.size:
        raise ValueError(f"{mode} stream size {len(raw)}")
    habitat = eco.Habitat(128, ((0, 0, 6 * q, 0), (0, 0, 3 * q, 0), eco.EMPTY, eco.EMPTY),
                          realm=1, due=EPOCH + 100)
    roster = d44.Case((d44.Event(habitat),))
    for n, fields in enumerate(WIRE.iter_unpack(raw), 1):
        order = ((1, 0, eco.FA, 3 * q),) if n == 1 else ()
        veto = (1,) if order and mode == "protect" else ()
        at = habitat.due
        habitat, effects, crates = eco.sweep(habitat, habitat.season % 2 == 0, order, invalid=veto)
        amount = effects[0][1] if effects else 0
        if fields[5:] != (at, habitat.due, habitat.season, amount, crates):
            raise ValueError(f"{mode} clock or effect at {n}")
        # Supply actual bytes from C++, independently reconstructed roster and wheel.
        row = d44.POINT.pack(*fields[1:5], fields[0])
        wheel = eco.seasonal_prefix(roster.keys, (), habitat.due, ())
        readback.compare_point(BytesIO(row), roster, 0, habitat, habitat.due, wheel)


def check_recovery(native, reader):
    """Scan every viable initial planting using the real W9 positive-growth outputs."""
    q = d44.Q
    def query(*args, denied=False):
        child = subprocess.run([native, "plan", *map(str, args)], capture_output=True, timeout=30)
        if child.returncode != int(denied) or (denied and child.stdout):
            raise ValueError(f"unexpected plan result {args} {child.returncode} {child.stderr!r}")
        return child.stdout.decode("ascii")

    for bad in ((1, 15, 4), (2, 14, 4), (2, 15, 0), (2, 15, 5), (2, 65537, 4),
                (2, 2**32 + 15, 4), (-1, 15, 4), ("2x", 15, 4), (2, 15)):
        query(*bad, denied=True)
    if any(query(*args) != "unreachable\n" for args in ((2, 5, 1), (7, 3471, 1), (8, 65535, 1))):
        raise ValueError("impossible recovery")
    growth = [y for _, _, y in Struct("<3I").iter_unpack(d44.run(reader, "--growth"))]
    if len(growth) != 8 * q + 1:
        raise ValueError("W9 growth table length")
    masses = range(4 * q, 8 * q + 1)
    peak = 0
    for steps in range(7):
        for goal in range(1, 5):
            # Delivery at entry 2 leaves 3Q + delivery on the injured plot.
            # The ith mass below is due to exactly Q + i raw units of planting.
            threshold = 2 * goal * q
            exact = q + next(i for i, x in enumerate(masses) if x >= threshold)
            safe = q + max((i + 1 for i, x in enumerate(masses) if x < threshold), default=0)
            result = query(2, 7 + 2 * steps, goal)
            want = f"first_bloom=7 exact_raw={exact} safe_raw={safe} nodes="
            if not result.startswith(want):
                raise ValueError(f"expected {want}, got {result}")
            peak = max(peak, int(result[len(want):]))
        if steps < 6:
            masses = [growth[x] for x in masses]
    if min(masses) != 8 * q or peak != 60:
        raise ValueError("growth or search bound")
    print(f"W9 matched all 28 recovery boundaries over {len(masses)} plantings, up to {peak} nodes.")


def check(native, reader):
    rows = d44.Readback()
    for mode in ("protect", "cut"):
        compare(native, mode, rows)
    d44.run(native, "unknown", denied=True)
    decoded = d44.run(reader, "--rows", pack("<I", rows.n) + rows.data)
    if rows.n != 2 * N or decoded != rows.expected:
        raise ValueError("W15 row or lane mismatch")
    print(f"Commute matched {rows.n} D44 closes, W15 re-encodings and all {rows.n * 16} cohort masses.")
    check_recovery(native, reader)


if __name__ == "__main__":
    parser = ArgumentParser(allow_abbrev=False)
    parser.add_argument("--native", type=Path, required=True)
    parser.add_argument("--reader", type=Path, required=True)
    args = parser.parse_args()
    check(args.native.resolve(strict=True), args.reader.resolve(strict=True))
