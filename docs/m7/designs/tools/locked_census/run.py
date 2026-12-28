"""Rebuild the host-only trial and cross-check its locked ten rows with D44."""
from dataclasses import replace
from pathlib import Path
import platform
from struct import Struct
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import test_m7_regional_ecology as lc5

ROW = Struct("<4i64sB")


def oracle(blob):
    rows = tuple(ROW.iter_unpack(blob))
    if len(rows) != 30:
        raise ValueError("incomplete native fixture")
    opening, native, scalar = {}, {}, {}
    for i, (*totals, data, _) in enumerate(rows[:10]):
        row = lc5.restore(128 + i, totals, data, clock=(0, 100))
        if any(oa or oy or not fa or not fy for oa, oy, fa, fy in row.lanes):
            raise ValueError("inactive or ordinary input")
        opening[row.key] = row
        staged, receipts, ceiling = lc5.prepare(row, True)
        final = lc5.finish(staged, True)
        scalar[row.key] = final
        *totals, data, _ = rows[20 + i]
        native[row.key] = lc5.restore(row.key, totals, data, clock=(1, 200))
        for step, state in enumerate((staged, final), 1):
            expected, detail = state.save()
            if receipts or rows[10 * step + i] != (*expected, detail, ceiling):
                raise ValueError(f"mismatch in habitat {128+i}, stage {step}")
    print("Python D44 parity for 10 locked rows, staged and final, including ceilings")
    # Both endpoints finish at cover 1 with 8 and 2 featured producer adults.
    # Exercise the pin, destination room and source excess as distinct limits.
    q = lc5.Q
    for request, limit, allowed in ((1, 4, 1), (5, 4, 2), (5, 7, 1)):
        route = (9, 128, 129, request * q)
        frozen = lc5.pin_routes(opening, [route], True)
        if frozen != (route,):
            raise ValueError("unexpected opening route pin")
        for permit in (False, True):
            moved = allowed * q if permit else 0
            expected = scalar.copy()
            for key, adults in ((128, 8*q - moved), (129, 2*q + moved)):
                row = scalar[key]
                expected[key] = replace(row, lanes=((0, 0, adults, 0), *row.lanes[1:]))
            for state in (native, scalar):
                outcome = lc5.migrate(state, [(9, 128, 129, permit)], {},
                                      (q, limit*q, lc5.CAP), frozen=frozen)
                if outcome != (expected, {9: moved}, {}):
                    raise ValueError(f"post-growth mismatch for {request=}, {limit=}, {permit=}")
    print("Python LC15 post-growth parity for route 9 blocked/open, moved 0/65536 raw")


def main():
    compiler = ["clang++", "-O3", "-std=c++17", "-Wall", "-Wextra", "-Werror", "-ffp-contract=off"]
    print(platform.system(), platform.release(), platform.machine())
    print(subprocess.check_output(["clang++", "--version"], text=True).splitlines()[0])
    print(" ".join(compiler), "bloom.cpp")
    with tempfile.TemporaryDirectory(dir="/private/tmp" if sys.platform == "darwin" else None) as scratch:
        binary = Path(scratch) / "bloom"
        subprocess.run([*compiler, HERE / "bloom.cpp", "-o", binary], check=True)
        oracle(subprocess.check_output([binary, "--dump"]))
        sys.stdout.flush()
        subprocess.run([binary], check=True)


if __name__ == "__main__":
    main()
