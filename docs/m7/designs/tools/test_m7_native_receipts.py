"""Retained D7, ED12 and ED14 evidence. No native builds or fresh measurements."""
from collections import Counter, defaultdict
from fractions import Fraction
import gzip
from itertools import groupby, permutations, product
import json
from math import ceil
from pathlib import Path
from statistics import median
import struct
import subprocess
import sys
import unittest

if __package__:
    from .fp_gate import verify as fp
    from .glam import verify as glam
    from .jolt.queue.stripes import check as stripes
    from .jolt.queue.timing import check as timing
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from fp_gate import verify as fp
    from glam import verify as glam
    from jolt.queue.stripes import check as stripes
    from jolt.queue.timing import check as timing


def retained(directory):
    return subprocess.check_output([sys.executable, "-ISB", directory / "check.py"],
                                   timeout=10, encoding="utf-8")


def samples(module, name):
    with gzip.open(module.HERE / (name + ".json.gz")) as source:
        return json.load(source)


class QueueTimings(unittest.TestCase):
    def costs(self, rounds, modes):
        stats = []
        for mode in modes:
            ticks = sorted(t for pair in rounds.values() for t in pair[mode])
            self.assertEqual(len(ticks), 12 * 96)
            stats.append([median(ticks), ticks[ceil(.95 * len(ticks)) - 1],
                          ticks[ceil(.99 * len(ticks)) - 1], ticks[-1]])
        # The three-way report only publishes p50 and p95.
        for column in list(zip(*stats))[:4 if len(modes) == 2 else 2]:
            yield from (f"{ns / 1000:.2f}" for ns in column)
        for control in modes[:-1]:
            ratios = [Fraction(sum(pair[modes[-1]]), sum(pair[control])) for pair in rounds.values()]
            yield f"{float(median(ratios) - 1):+.2%}"
            yield f"{sum(x < 1 for x in ratios)}/12"

    def test_order_balance_pooled_tails_and_paired_costs(self):
        for module, modes in [(timing, ("shared", "split")), (stripes, ("shared", "split", "striped"))]:
            report = iter(line.split() for line in retained(module.HERE).splitlines()
                          if line.strip() and line.strip()[0].isdigit())
            orders = list(permutations(modes))
            for name in ("capture", "repeat"):
                cells = defaultdict(dict)
                for (r, n, w), group in groupby(samples(module, name), key=lambda row: row[:3]):
                    self.assertNotIn(r, cells[n, w])
                    cells[n, w][r] = {mode: times for _, _, _, mode, times in group}
                self.assertEqual(set(cells), set(product((64, 1024), (1, 2, 4, 8))))
                for (n, w), rounds in sorted(cells.items()):
                    with self.subTest(check=module.__name__, run=name, contacts=n, width=w):
                        self.assertEqual(set(rounds), set(range(12)))
                        self.assertEqual(Counter(map(tuple, rounds.values())),
                                         {order: 12 // len(orders) for order in orders})
                        self.assertEqual(next(report), [str(n), str(w), *self.costs(rounds, modes)])
            self.assertIsNone(next(report, None))

    def test_invalid_rounds_and_samples(self):
        for module in (timing, stripes):
            rows = samples(module, "capture")
            first, second, *rest = rows
            for bad in (rows[:-1], [second, first, *rest], [first, first, *rest]):
                with self.assertRaises(ValueError):
                    module.summary(bad)
            times = first[-1]
            for value in (None, True, 1.5, 0, -1, 20_000_000_000):
                wrong = times[1:] if value is None else [value, *times[1:]]
                with self.subTest(module=module.__name__, value=value), self.assertRaises(ValueError):
                    module.summary([[*first[:-1], wrong], second, *rest])


def rotate(q, v, split):
    """Round each operation to binary32. Only the second cross-product term varies."""
    def f32(x):
        return struct.unpack("<f", struct.pack("<f", x))[0]

    def dot(a, b):
        x, y, z = (f32(i * j) for i, j in zip(a, b))
        return f32(f32(x + y) + z)

    u, w = q[:3], q[3]
    scale = f32(f32(w * w) - dot(u, u))
    projection = 2 * dot(u, v)
    result = []
    for i, j, k in ((0, 1, 2), (1, 2, 0), (2, 0, 1)):
        # For these inputs the product and difference fit exactly in binary64.
        second = u[k] * v[j]
        cross = f32(f32(u[j] * v[k]) - (f32(second) if split else second))
        partial = f32(f32(scale * v[i]) + f32(projection * u[i]))
        result.append(f32(partial + f32(2 * w * cross)))
    return struct.pack(">3f", *result)


class FloatingPointControls(unittest.TestCase):
    def test_rotation_witness(self):
        for name, digest in (("probe.rs", glam.PROBE), ("unfused.patch", glam.PATCH),
                             ("arm64.txt", glam.CAPTURE)):
            glam.check(glam.HERE / name, digest)
        lines = (glam.HERE / "arm64.txt").read_text().splitlines()
        # Stock ASIMD groups dot4 differently from SSE2. Only the split build must agree.
        for lto in ("fat", "thin"):
            self.assertIn(f"base {lto} SSE2 dot mismatches /4096 dot4=1626 dot3=0", lines)
            self.assertIn(f"split {lto} SSE2 dot mismatches /4096 dot4=0 dot3=0", lines)
        self.assertIn("base thin M6 math tests passed=83 failed=0", lines)
        self.assertIn("split thin M6 math tests passed=80 failed=3", lines)
        self.assertEqual(len(glam.FAILS), 3)
        case, = [line for line in lines if line.startswith("case 0 ")]
        inputs = struct.unpack(">12f", bytes.fromhex(case.split(maxsplit=3)[3]))
        outputs = {}
        for line in lines:
            if " rotate " in line:
                variant, _, bits = line.split(maxsplit=2)
                outputs[variant] = bytes.fromhex(bits)
        self.assertNotEqual(outputs["base"], outputs["split"])
        for variant in ("base", "split"):
            self.assertEqual(rotate(inputs[:4], inputs[-3:], variant == "split"), outputs[variant])

    def test_linked_scan_rejects_holes_imports_and_unattributed_fusion(self):
        # Synthetic tool outputs exercise the scanner without Apple tooling.
        loads = b"sectname __text segname __TEXT addr 0x10 size 0x38\nnundefsym 2"
        imports = b"_malloc\n_free\n"
        code = b"""probe:
(__TEXT,__text) section
8fp_probe6linear:
10: fmul.4s
14: fmul.4s
18: fadd.4s
8fp_probe7product:
1c: fmul.4s
8fp_probe5cross:
20: fmul.4s
8fp_probe6rotate:
24: fmul.4s
9Transform4lerp:
28: fmul.4s
2c: fmla.4s
8fp_probe8mat4_mul:
30: fmul.4s
8fp_probe9mat3a_mul:
34: fmul.4s
8fp_probe14affine3a_xform:
38: fmul.4s
8fp_probe12vec4_fma_dot:
3c: fmul.4s
8fp_probe13vec3a_fma_dot:
40: fmul.4s
other:
44: ret
"""

        def scan(dump=code, symbols=imports, extended=False):
            outputs = {"otool": loads, "nm": symbols, "xcrun": dump}
            return glam.scan(lambda tool, *args: outputs[tool], "probe", extended=extended)

        self.assertEqual(scan(), "linear=0 product=0 cross=0 rotate=0 blend=1")
        self.assertEqual(
            scan(extended=True),
            "linear=0 product=0 cross=0 rotate=0 blend=1 mat4_mul=0 mat3a_mul=0 affine3a_xform=0 vec4_fma_dot=0 vec3a_fma_dot=0",
        )
        for old, new in [(b"20:", b"24:"), (b"44: ret", b""), (b"ret", b"unknown"),
                         (b"ret", b"fmla.4s"), (b"fmla", b"fmsub")]:
            with self.subTest(change=new), self.assertRaises(ValueError):
                scan(code.replace(old, new))
        for symbols in (b"_malloc", b"_malloc\n_malloc", b"_malloc\n_fmaf"):
            with self.assertRaises(ValueError):
                scan(symbols=symbols)

    def test_expected_assembly_distinguishes_helpers_and_hardware(self):
        counts = Counter()
        self.assertEqual(set(fp.LTO), {"off", "thin", "fat"})
        for target in fp.TARGETS:
            expected = fp.expected(target)
            cases = ["plain", "sub", "neg", "tail", "bits"]
            if target.startswith("x86_64"):
                cases.extend(["local_plain", "local_fused"])
            self.assertEqual(set(expected), {name + width for name in cases for width in ("32", "64")})
            for name, lines in expected.items():
                ops = [line.split()[0] for line in lines]
                if "plain" in name:
                    self.assertIn("mul", ops[0])
                    self.assertIn("add", ops[1])
                    category = "separate"
                elif name.startswith(("sub", "neg")):
                    self.assertIn("mul", ops[0])
                    self.assertIn("sub", ops[1])
                    category = "separate"
                elif target.startswith("aarch64") or name.startswith("local"):
                    self.assertIn("fmadd", ops[0])
                    category = "hardware"
                else:
                    category = "jump" if name.startswith("tail") else "call"
                    helper = "fmaf" if name.endswith("32") else "fma"
                    ref = helper if "windows" in target else f"*{helper}@GOTPCREL(%rip)"
                    op = "jmp" if category == "jump" else "callq"
                    self.assertEqual([s.split()[1] for s in lines if s.startswith(op)], [ref])
                counts[category] += len(fp.LTO)
        self.assertEqual(counts, dict(separate=102, hardware=48, jump=12, call=12))


class LegacyVM(unittest.TestCase):
    def test_visits_and_persistent_script_state(self):
        directory = Path(__file__).resolve().parent / "legacy_vm"
        retained(directory)
        index = (directory / "index.txt").read_text().splitlines()
        fight, = [row for row in index if row.startswith("fight ")]
        beat = int(fight.split("beat=")[1].split()[0])
        visits = defaultdict(list)
        checksums = set()
        tick = 0
        for line in (directory / "trace.txt").read_text().splitlines()[1:]:
            kind, *fields = line.split()
            if kind != "step":
                visits[tick].append((kind, *fields))
                continue
            tick += 1
            checksums.add(fields[1])
            self.assertEqual(list(map(int, fields[3:6])), [1, beat, 2] if tick >= beat else [0, 0, 0])
        self.assertEqual(len(checksums), 2 * beat + 1)
        self.assertEqual(set(visits), {1, beat + 1})
        for visit, events in visits.items():
            again = visit > beat
            choices = ["light", "again", "leave"] if again else ["light", "leave"]
            self.assertEqual([row[1:] for row in events if row[0] == "choices"],
                             [tuple("dialogue-guide-choice-" + c for c in choices)])
            self.assertEqual([row[1] for row in events if row[0] == "effect"], [] if again else ["0", "1"])


if __name__ == "__main__":
    unittest.main()
