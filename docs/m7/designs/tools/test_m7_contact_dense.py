"""D3 sweep comparisons. --bench times Python and --native replays C++17."""
from itertools import product
import os
from pathlib import Path
from random import Random
import shutil
from statistics import median
from struct import pack
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter_ns
import unittest

if __package__:
    from .experiments import contact
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import contact


FULL = (1 << 192) - 1
POINT = (0,) * 6
DENSE = (-4000,) * 3 + (4000,) * 3


def workloads():
    parents, queries, masks = contact._scene(Random(0x71C))
    dense = [DENSE] * len(queries)
    yield "coherent", parents, queries, masks
    yield "dense", parents, dense, masks
    yield "unequal dense", parents, [tuple(x+i for x in DENSE) for i in range(384)], masks
    yield "mixed", parents, dense[:64]+queries[64:], masks
    yield "cold", parents, queries[:8], masks[:8]
    shuffled = list(zip(queries, masks))
    Random(3).shuffle(shuffled)
    seq, eligible = zip(*shuffled)
    yield "shuffled", parents, seq, eligible
    # Every coarse box hits, but none of the children actually overlaps.
    yield "straddling", [POINT]*192, [(-2,)*6, (2,)*6]*192, [FULL]*384


def paired(repeats=13):
    """Include validation, mask building, allocation, bypass and complete output."""
    for label, p, q, m in workloads():
        oracle = contact._oracle(p, q, m)
        times = [[], []]
        kernels = (contact.gather, contact.gather_blocked)
        for i in range(repeats):
            for j in ((1, 0) if i % 2 else (0, 1)):
                start = perf_counter_ns()
                actual, _ = kernels[j](p, q, m)
                times[j].append(perf_counter_ns()-start)
                if actual != oracle:
                    raise AssertionError(label)
        print(label, *(f"{median(row)/1000:.2f}" for row in times), "us")


def native_inputs():
    """Independent scalar expectations accompany every frozen epoch."""
    for label, p, q, m in workloads():
        yield label.replace(" ", "_"), [(p, q, m)]
    churn = []
    rng = Random(0x713)
    for i in range(12):
        p, q, m = contact._scene(rng)
        order = list(range(len(p)))
        rng.shuffle(order)
        p = [p[j] for j in order]
        masks = {mask: sum(1 << j for j, old in enumerate(order) if mask >> old & 1)
                 for mask in set(m)}
        if i % 3 == 0:
            q[64:128] = [DENSE]*64
        m = [masks[bits] & rng.getrandbits(192) for bits in m]
        churn.append((p, q, m))
    yield "churn", churn
    # Touches and mixed coverage at both u64 boundaries, partial packet,
    # signed i32 limits and a nonempty set of uncertain parents.
    parents = [(-2,)*3+(2,)*3 for _ in range(192)]
    for i in (0, 63, 64, 127, 128, 191):
        parents[i] = (-2,)*3+(1,)*3
    queries = [(-2,)*6, (2,)*6]*32 + [(-(1 << 31),)*3 + ((1 << 31)-1,)*3]
    yield "ties_tail", [(parents, queries, [FULL ^ (1 << i) for i in range(65)])]
    for hits in (47, 48, 143, 144):
        p = [POINT]*hits + [(9,)*6]*(192-hits)
        yield f"partial{hits}", [(p, [POINT, (2,)*6]*192, [FULL]*384)]


def separated_inputs():
    """Distinct swept boxes, interleaved roles, changing eligibility and edits."""
    rng = Random(0xD304)
    for count in (2, 3):
        frames = []
        for k in range(6):
            axis = k % 3
            def box(index, half):
                center = [rng.randrange(-20, 21) for _ in range(3)]
                center[axis] += (index*2-count+1)*1000
                return tuple(v + sign*half for sign in (-1, 1) for v in center)
            parents = [box(i % count, 10) for i in range(192)]
            queries = [box(i % count, rng.randrange(40, 96)) for i in range(384)]
            rng.shuffle(queries)
            masks = [rng.getrandbits(192) for _ in queries]
            if k >= 3:
                parents.reverse()
            frames.append((parents, queries, masks))
        yield f"clusters{count}", frames
    # One ambiguous pair in the final block must defeat the certificate.
    edges = [(-(1 << 31),)*6, ((1 << 31)-1,)*6]
    p, q = edges*96, edges*192
    q[-1] = (0,)*6
    yield "extreme_last", [(p, q, [FULL]*len(q))]


def native_stream(trial=False, stream=False):
    cases = list(native_inputs())
    if trial:
        cases.extend(separated_inputs())
    if stream:
        cases = [(label, frames) for label, frames in cases if label.startswith("clusters")]
    trace = bytearray(pack("<I", len(cases)))
    for label, frames in cases:
        trace.extend(pack("<31sI", label.encode("ascii"), len(frames)))
        for p, q, m in frames:
            expected = contact._oracle(p, q, m)
            trace.extend(pack("<I", len(q)))
            for box in p:
                trace.extend(pack("<6i", *box))
            for axis in zip(*q):
                trace.extend(pack(f"<{len(q)}i", *axis))
            for bits in (*m, *expected):
                trace.extend(bits.to_bytes(24, "little"))
    return trace


def native(bench=False, *, trial=False, stream=False):
    compiler = os.environ.get("CXX", "c++")
    source = Path(__file__).resolve().parent / "experiments" / "contact_replay.cpp"
    with TemporaryDirectory() as temp:
        exe = Path(temp) / "contact-replay"
        subprocess.run([compiler, "-O3", "-std=c++17", str(source), "-o", str(exe)],
                       check=True, timeout=60)
        trace = native_stream(trial or stream or not bench, stream)
        mode = "--stream" if stream else "--split" if trial else "--bench"
        args = [exe] + ([mode] if bench else [])
        output = subprocess.run(args, input=trace, capture_output=True, timeout=90, check=True)
        if not bench:
            trace[-1] ^= 1   # Fail if the final mask word is skipped.
            rejected = subprocess.run(args, input=trace, capture_output=True, timeout=30)
            if rejected.returncode != 1 or b"mismatch" not in rejected.stderr:
                raise AssertionError("missed a changed oracle bit")
        return output.stdout.decode("ascii")


class GatherBlocks(unittest.TestCase):
    @unittest.skipUnless(os.name == "posix" and sys.byteorder == "little" and
                         shutil.which(os.environ.get("CXX", "c++")), "requires little-endian POSIX C++17")
    def test_native_replay(self):
        self.assertEqual(native(), "parity ok\n")

    def check(self, parents, queries, masks):
        oracle = contact._oracle(parents, queries, masks)
        old, before = contact.gather_packets(parents, queries, masks)
        sap, _ = contact.gather(parents, queries, masks)
        actual, after = contact.gather_blocked(parents, queries, masks)
        self.assertEqual(actual, oracle)
        self.assertEqual(sap, oracle)
        self.assertEqual(actual, old)
        return before, after

    def test_costs_and_original_controls(self):
        observed = {name: self.check(p, q, m) for name, p, q, m in workloads()}
        self.assertEqual(
            observed,  # 8-query packets, blocked gather
            {
                "coherent": (62352, 5514), "dense": (443562, 16920),
                "unequal dense": (443562, 16920), "mixed": (443562, 7487),
                "cold": (1386, 341), "shuffled": (300240, 15301),
                "straddling": (443562, 8394),
            },
        )

    def test_disjoint_inners_and_inclusive_ties(self):
        # No common intersection. A wide enough parent still touches all
        # leaves. One unit shorter must lose exactly the positive half.
        queries = [(-2,)*6, (2,)*6] * 32
        parents = [(-2,)*3 + (2,)*3] * 192
        masks = [FULL ^ (1 << (i%64)) for i in range(64)]
        for i in (0, 63, 64, 127, 128, 191):
            parents[i] = (-2,)*3 + (1,)*3
        self.check(parents, queries, masks)
        result, _ = contact.gather_blocked(parents, queries, masks)
        self.assertTrue(result[0] >> 191 & 1)
        self.assertFalse(result[1] >> 191 & 1)
        # A valid bit only in the last query still belongs in the union.
        self.check(parents, queries, [0]*63 + [1 << 190])

    def test_capacity_tails_and_uncertainty(self):
        for bad in (None, 3, (False,)*6, (float("nan"),)*6, (1 << 31,)*6, (1,)*3+(0,)*3):
            self.check([POINT]*191+[bad], [DENSE]*64, [FULL]*64)
            self.check([POINT]*192, [DENSE]*127+[bad], [FULL]*128)
        for index in (-1, True, 1.0, 1 << 192):
            for kernel in (contact.gather, contact.gather_blocked):
                self.assertRaises(ValueError, kernel, [POINT], [POINT], [index])
        for p, q, m in (([POINT]*193, [DENSE]*64, [FULL]*64), ([POINT], [DENSE]*64, [0]*63)):
            self.assertRaises(ValueError, contact.gather_blocked, p, q, m)
        for p, q in product((0, 1, 31, 32, 63, 64, 65, 128, 191, 192),
                            (0, 1, 7, 8, 63, 64, 65, 71, 128, 131)):
            self.check([POINT]*p, [DENSE]*q, [FULL if i % 2 else 0 for i in range(q)])

    def test_rebuild_after_every_edit_and_threshold(self):
        rng = Random(713)
        p, q, m = contact._scene(rng)
        for _ in range(20):
            rng.shuffle(p)
            i, j = rng.randrange(192), rng.randrange(384)
            p[i] = DENSE if p[i] != DENSE else POINT
            q[j] = p[i]
            m[j] ^= 1 << i
            self.check(p, q, m)
        # Vary the number of outer hits around 3/4, including a single
        # unresolved parent behind a large all-hit set.
        for hits in (143, 144, 145, 192):
            for partial in (0, 1, 143, 144):
                if hits >= partial:
                    parents = ([DENSE]*(hits-partial) + [POINT]*partial + [(9,)*6]*(192-hits))
                    self.check(parents, [(-2,)*6, POINT]*32, [FULL]*64)


def comparison_rows():
    names = {"coherent": "coherent rows", "dense": "full overlap", "cold": "short batch",
             "straddling": "disjoint points"}
    for label, p, q, m in workloads():
        if label in names:
            prior, before = contact.gather_packets(p, q, m)
            trial, after = contact.gather_blocked(p, q, m)
            if prior != trial:
                raise AssertionError(label)
            yield ("D3 " + names[label], "bound comparisons", before, after,
                   f"8-query packets vs Morton-sorted 64-query blocks & 4-wide SoA SAP on {len(q)} sweeps and {len(p)} parents. "
                   "Includes hull builds, center-bbox Morton pass, and fallback. Excludes masks and candidate visits.")


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        paired()
    elif sys.argv[1:] == ["--native"]:
        print("ns/epoch flat packet block guarded flat+emit packet+emit block+emit guarded+emit")
        print(native(True), end="")
    elif sys.argv[1:] in (["--split"], ["--stream"]):
        print("ns/epoch flat block guarded split flat+emit block+emit guarded+emit split+emit")
        print(native(True, trial=True, stream=sys.argv[1] == "--stream"), end="")
    else:
        unittest.main()
