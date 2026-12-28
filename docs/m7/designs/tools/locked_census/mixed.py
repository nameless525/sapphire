"""Mixed census host replay. Times exclude activation, other owners and service dispatch."""
import argparse
from dataclasses import replace
from pathlib import Path
import platform
import random
from statistics import median
import struct
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import test_m7_native_fold as native
from test_m7_pressure import fixture

service, eco = native.service, native.eco
model = service.model
pressure = model.pressure
NAMED = struct.Struct("<I16sII")
WIDTHS = ("scalar", "32-442", "32-82", "64-442", "64-82", "128-442", "128-82")


def original(image):
    """Transmit the four original fields, with no ordinal conversion or slot table."""
    parts = [pressure.HEADER.pack(image.root, image.world, image.realm, image.generation, image.epoch)]
    for owner, name, start, size in image.directory:
        key = name.encode("ascii")
        if not key or len(key) > 16 or b"\0" in key:
            raise ValueError("unrepresentable typed name")
        parts.append(NAMED.pack(owner, key, start, size))
    return b"".join(parts) + image.data


def exact_input(image, rows):
    data = original(image)
    banks = native.Banks(rows)
    return b"".join((data[:64], banks.mass[0], banks.detail(0), data[64:]))


def opening(rows, saved):
    banks = native.Banks(rows)
    if saved is not None:
        # Saved AoS -> host SoA, outside timing. Keep each fixture's own ten orchards.
        for k, values in enumerate(saved):
            if k not in native.KEYS:
                native.write(banks.mass[0], k, values)
    return banks


def inputs(index, saved=None):
    """Rotate the directory and vary the ten orchards after the first fixture."""
    image = replace(fixture(index), realm=7)
    cooked = model.canonical(image)
    direct = model.Direct(image, cooked)
    parts = [pressure.HEADER.pack(image.root, image.world, image.realm, image.generation, image.epoch)]
    for owner, name, offset, length in image.directory:
        parts.append(pressure.ENTRY.pack(owner, pressure.GROUPS.index((owner, name)), offset, length))
    rows = tuple(service.rows())
    if index:
        rng = random.Random(44128 + index)
        edges = (0, 1, 7, eco.Q, 3*eco.Q-1, 3*eco.Q, 4*eco.Q-1, 4*eco.Q, eco.CAP-1, eco.CAP)

        def lane():
            n = rng.choice(edges) if index % 2 else rng.randrange(eco.CAP+1)
            young = rng.randrange(n+1)
            return 0, 0, n-young, young
        rows = tuple(replace(row, lanes=tuple(lane() for _ in range(4)), cover=rng.randrange(3))
                     for row in rows)
    banks = opening(rows, saved)
    parts.extend((image.data, cooked, banks.mass[0], banks.detail(0), original(image)))
    groups = b"".join(direct.get(image, j) for j in range(20))
    return b"".join(parts), groups, rows


def reference(rows, permit, saved=None):
    banks = opening(rows, saved)
    cuts = {}

    def observe(phase):
        if phase in ("prepare", "fold"):
            cuts[phase] = bytes(banks.mass[1]) + bytes(banks.detail(1))

    jobs = service.issued_jobs(service.READ, service.kernel.PACKET)
    visits, moved, paid, ceilings = native.run(banks, jobs, permit, observe=observe)
    if visits != list(range(256)) or paid:
        raise ValueError("incomplete census or unexpected stocking")
    # Cross-check the Python mixed trial against the independent D44 scalar equations.
    grown = tuple(eco.sweep(row, True) for row in rows)
    pins = eco.pin_routes({row.key:row for row in rows}, native.ROUTE, True)
    final, receipts, _, effects = service.settlement(pins, grown, permit)
    if moved != receipts or ceilings != {key:c for key, _, c in effects}:
        raise ValueError("route or ceiling mismatch")
    with banks.read() as (mass, detail):
        for key, expected in final:
            if (native.totals(mass, key), detail[native.span(key)]) != expected:
                raise ValueError(f"scalar mismatch in habitat {key}")
        cuts["settled"] = bytes(mass) + bytes(detail)
    for phase in cuts:
        cuts[phase] += bytes(ceilings[k] for k in native.KEYS)
    cuts["route 9"] = struct.pack("<i", moved[9])
    return cuts


def verify_replays(binary, fixtures, option, arms, saved=None):
    blob = b"".join(f[0] for f in fixtures)
    output = subprocess.check_output([binary, option], input=blob, timeout=60)
    offset = 0
    for index, (_, groups, rows) in enumerate(fixtures):
        for permit in (False, True):
            expected = dict(groups=groups, **reference(rows, permit, saved))
            for arm in arms:
                for phase, data in expected.items():
                    if output[offset:offset+len(data)] != data:
                        raise ValueError(f"fixture {index}, {permit=}, {arm}, {phase} differs from Python")
                    offset += len(data)
    if len(output) != offset:
        raise ValueError("unexpected native output")
    print(f"{len(fixtures)} fixtures x 2 route verdicts x {len(arms)} arms matched all 20 reads, "
          "staged, grown and settled bytes, ceilings and transfer")


def verify(binary, fixtures):
    verify_replays(binary, fixtures, "--dump", ("directory scalar", "ORD1 scalar", "ORD1 4/4/2",
                                               "directory scalar SIMD", "ORD1 4/4/2 SIMD"))
    # The independent stream has no ORD1 bytes. Require explicit refusal
    # for every rotation and for corruptions in the last chunk.
    image = replace(fixture(), realm=7)
    exact = []
    expected = bytearray()
    for _, _, rows in fixtures:
        exact.append(exact_input(image, rows))
        expected.append(1)
        for permit in (False, True):
            replay = image.data + b"".join(reference(rows, permit).values())
            expected.extend(replay * 2)  # scalar and vector growth
    bad = [replace(fixture(i), realm=7) for i in range(1, 20)]
    for field, invalid in enumerate((13, "method", 312, 12)):
        last = list(image.directory[-1])
        last[field] = invalid
        bad.append(replace(image, directory=(*image.directory[:-1], tuple(last))))
    for changed in bad:
        exact.append(exact_input(changed, fixtures[0][2]))
        expected.append(0)
    actual = subprocess.check_output([binary, "--exact-dump"], input=b"".join(exact), timeout=60)
    if actual != expected:
        raise ValueError("exact-only typed directory parity or refusal mismatch")
    print(f"Original directory order, 5 chunks of 4 names x {len(fixtures)} fixtures x 2 route verdicts x 2 arms. "
          "19 rotations and 4 damaged descriptors refused. No ORD1 or address table on this path.")
    print("Each replay visits 256 habitats, 1024 lane steps, 10 preparations and 10 folds.")


def width_trial(binary, sanitize):
    import test_m7_incident_frontier as incident
    prefix = incident.prefix
    cells = tuple(prefix.TOTAL.iter_unpack(prefix.NATIVE))
    for family, saved in (("dense", None), ("saved", cells)):
        cases = [inputs(i, saved) for i in range(20)]
        blob, groups, rows = cases[0]
        if saved is not None:
            banks = opening(rows, saved)
            actual = tuple(native.totals(banks.mass[0], k) for k in range(256))
            details = tuple((k, bytes(banks.detail(0)[native.span(k)])) for k in native.KEYS)
            if (groups, actual, details) != (incident.j.IMAGE.data, cells, prefix.DETAIL):
                raise ValueError("different saved opening")
            for permit in (False, True):
                mass = reference(rows, permit, saved)["settled"]
                if tuple(native.totals(mass, k) for k in range(256)) != incident.scalar_census(permit)[0]:
                    raise ValueError("different settled census")
            print("Saved fixture 0 matched the opening and both scalar incident results for all 256 habitats.")
        print(f"{family} ordinary rows")
        verify_replays(binary, cases, "--width-dump", WIDTHS, saved)
        if sanitize:
            continue
        raw = subprocess.check_output([binary, "--width-bench"], input=blob, timeout=60)
        samples = [[None]*101 for _ in WIDTHS]
        for line in raw.splitlines():
            r, i, ns = line.split()
            r, i = int(r), int(i)
            if not (0 <= i < len(WIDTHS) and 0 <= r < 101 and samples[i][r] is None and float(ns) > 0):
                raise ValueError("unexpected timing sample")
            samples[i][r] = float(ns)
        print("101 shuffled rounds x 1024 calls, 32 warmups. Numeric directory, open route. No WU credit.")
        print("arm       median_ns   p95_ns   max_ns   paired_median_change_vs_32-442")
        for arm, timings in zip(WIDTHS, samples):
            ordered = sorted(timings)
            change = 100*(median(a/b for a, b in zip(timings, samples[1]))-1)
            print(f"{arm:<9} {ordered[50]:9.2f} {ordered[95]:8.2f} {ordered[100]:8.2f} {change:+8.2f}%")


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--sanitize", action="store_true", help="check undefined behavior and bounds, skip timings")
    parser.add_argument("--portable", action="store_true", help="use widened Clang vectors on all hosts")
    parser.add_argument("--widths", action="store_true", help="compare BS1 and detail widths on both openings")
    args = parser.parse_args()
    compiler = ["clang++", "-O3", "-std=c++17", "-Wall", "-Wextra", "-Werror", "-ffp-contract=off"]
    if args.portable:
        compiler.append("-DM7_PORTABLE_GROWTH")
    if args.sanitize:
        compiler.extend(["-fsanitize=undefined,bounds", "-fno-sanitize-recover=all", "-fno-omit-frame-pointer"])
    print(platform.system(), platform.release(), platform.machine())
    print(subprocess.check_output(["clang++", "--version"], text=True).splitlines()[0])
    print(" ".join(compiler), "mixed.cpp")
    with tempfile.TemporaryDirectory(dir="/private/tmp" if sys.platform == "darwin" else None) as work:
        binary = Path(work) / "mixed"
        subprocess.run([*compiler, HERE / "mixed.cpp", "-o", binary], check=True, timeout=120)
        if args.widths:
            width_trial(binary, args.sanitize)
            return
        print("Dense ordinary rows. 'exact' refers to the ordered typed directory.")
        fixtures = [inputs(i) for i in range(20)]
        verify(binary, fixtures)
        sys.stdout.flush()
        subprocess.run([binary, "--check"], input=fixtures[0][0], check=True, timeout=60,
                       stdout=subprocess.DEVNULL)
        print("Stale binding, directory, payload, calendar and cohort controls passed.", flush=True)
        print("All 524289 individual ordinary masses per lane and 1024 additional randomized banks "
              "matched scalar growth, with separate and aliased output.", flush=True)
        if not args.sanitize:
            print("Warm host, original order, open route 9. Full replays include freeze, guard, 20 reads, both halves, "
                  "preparation, fold, route and output copy. Activation is separate. No WU credit.", flush=True)
            subprocess.run([binary], input=fixtures[0][0], check=True, timeout=60)


if __name__ == "__main__":
    main()
