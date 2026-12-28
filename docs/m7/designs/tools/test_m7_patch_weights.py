"""D43 ordered .sloot edits, with a rational oracle for the trusted B7 cook.

The RON adapter target is correctly rounded binary64, as for Luau numbers.
Model that boundary with float(), never a decimal-to-fixed shortcut. No RON
parser, production .sloot writer or package digest verification runs here.
"""
from fractions import Fraction
import math
import os
import random
import shutil
import subprocess
import unittest

if __package__:
    from . import luau_check, m7_api
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api


SCALE = 1 << 16
MAX = (1 << 32) - 1
LIMITS = {"mul": (0, MAX), "add": (-(1 << 31), (1 << 31) - 1)}


def quantize(kind, number):
    x = float(number)
    if not math.isfinite(x):
        raise ValueError("nonfinite operand")
    scaled = Fraction.from_float(x) * SCALE
    low, high = LIMITS[kind]
    if not low <= scaled <= high:
        raise ValueError("operand range")
    return round(scaled)


def patch(weight, ops):
    if type(weight) is not int or not 0 <= weight <= MAX:
        raise ValueError("base weight")
    for kind, number in ops:
        operand = Fraction(quantize(kind, number), SCALE)
        exact = weight * operand if kind == "mul" else weight + operand
        if not 0 <= exact <= MAX:
            raise ValueError("result range")
        weight = round(exact)
    return weight


class WeightContract(unittest.TestCase):
    def test_binary64_then_nearest_even_including_negative_ties(self):
        # This decimal lies just above a tie but first rounds to the tie in binary64.
        self.assertEqual(quantize("mul", "0.00000762939453125000001"), 0)
        self.assertEqual(quantize("mul", math.nextafter(0.5 / SCALE, 1)), 1)
        for n, expected in ((-2.5, -2), (-1.5, -2), (-0.5, 0), (0.5, 0), (1.5, 2), (2.5, 2)):
            self.assertEqual(quantize("add", n / SCALE), expected)
        for kind, (low, high) in LIMITS.items():
            for raw in (low, high):
                self.assertEqual(quantize(kind, raw / SCALE), raw)
            for bad in (math.nextafter(low / SCALE, -math.inf), math.nextafter(high / SCALE, math.inf),
                        -math.inf, math.inf, math.nan, 1e300):
                with self.assertRaises(ValueError):
                    quantize(kind, bad)

    def test_order_and_integer_rounding_after_each_complete_operation(self):
        self.assertEqual(patch(8, [("add", -2), ("mul", 2)]), 12)
        self.assertEqual(patch(8, [("mul", 2), ("add", -2)]), 14)
        self.assertEqual(patch(3, [("add", -0.5)]), 2)
        self.assertEqual(patch(3, [("add", 0.5)]), 4)
        self.assertEqual(patch(5, [("mul", 0.5)]), 2)
        self.assertEqual(patch(7, [("mul", 0.5)]), 4)
        self.assertEqual(patch(1, [("mul", 0.5), ("mul", 2)]), 0)
        self.assertEqual(patch(8, [("add", 1 / SCALE)] * SCALE), 8)
        self.assertEqual(patch(8, [("mul", 1 + 1 / SCALE)] * 8192), 8)

    def test_bounds_even_for_finite_and_subunit_excess(self):
        self.assertEqual(patch(MAX, [("mul", 0)]), 0)
        self.assertEqual(patch(MAX, [("mul", 1)]), MAX)
        self.assertEqual(patch(SCALE, [("mul", MAX / SCALE)]), MAX)
        self.assertEqual(patch(32768, [("add", -32768)]), 0)
        for w, op in ((0, ("add", -1 / SCALE)), (MAX, ("add", 1 / SCALE)),
                      (MAX, ("mul", MAX / SCALE)), (MAX, ("mul", 1 + 1 / SCALE)),
                      (MAX + 1, ("mul", 0)), (-1, ("mul", 0)), (0.5, ("mul", 1))):
            with self.assertRaises(ValueError):
                patch(w, [op, ("mul", 0)])


class CookParity(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            raise unittest.SkipTest("Luau pilot needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            raise unittest.SkipTest(str(error)) from error
        cls.runner = luau_check.build()

    def run_cook(self, source, count=1, failure=None):
        run = subprocess.run([self.runner, "pilot", "cook.luau"], text=True, timeout=30,
                             input=source, capture_output=True)
        if failure:
            self.assertEqual(run.returncode, 1, run.stderr)
            self.assertTrue(run.stderr.rstrip().endswith(failure), run.stderr)
            self.assertEqual(run.stdout, "")
        else:
            self.assertEqual(run.returncode, 0, run.stderr)
            self.assertEqual(run.stdout, f"pilot cook\t{count}\t1\n")

    def test_binary64_inputs_and_checked_results(self):
        source = [m7_api.assemble("cook"), """
local function probe(w, p, raw, expected)
    local ok, op = pcall(lower, p)
    if raw == nil then assert(not ok) return end
    assert(ok and op.raw == raw)
    if raw == 0 then assert(1 / op.raw == math.huge) end
    local success, result = pcall(applyWeight, w, op)
    assert(if expected == nil then not success else success and result == expected)
end
"""]
        rng = random.Random(43)
        for kind, (low, high) in LIMITS.items():
            operands = ["0.00000762939453125000001", "0.1", "0.5", "-0.5", "1.5", "1", "0", "-0.0",
                        "1e300", "-1e-100", repr(low / SCALE), repr(high / SCALE),
                        repr(math.nextafter(high / SCALE, math.inf))]
            operands.extend(repr(n / SCALE) for n in (-1.5, -1, -0.5, 0.5, 1, 1.5, SCALE + 1))
            vectors = [(w, n) for w in (0, 1, 3, 8, SCALE, MAX - 1, MAX) for n in operands]
            for _ in range(256):
                w = rng.randrange(MAX + 1)
                raw = rng.randint(low, high)
                vectors.append((w, repr(raw / SCALE)))
                # Also exercise successful multiplies near the largest accepted product.
                if kind == "mul":
                    w = (MAX * SCALE) // max(1, raw)
                    vectors.append((min(w, MAX), repr(raw / SCALE)))
            for w, text in vectors:
                raw = result = "nil"
                try:
                    raw = quantize(kind, text)
                    result = patch(w, [(kind, text)])
                except ValueError:
                    pass
                source.append(f'probe({w}, {{op="ModifyWeight{kind.title()}", key="silver_powder", '
                              f'{kind}={text}}}, {raw}, {result})')
        self.run_cook("\n".join(source))

    def test_ordered_author_patches_and_failure_before_publication(self):
        one = '{ op = "ModifyWeightMul", key = "silver_powder", mul = 1.5 },'
        minus = '{ op = "ModifyWeightAdd", key = "silver_powder", add = -2 },'
        twice = '{ op = "ModifyWeightMul", key = "silver_powder", mul = 2 },'
        self.run_cook(m7_api.assemble("cook", mutation=(one, minus + twice)), count=2)
        # An intermediate table can exceed the draw range as long as each
        # row is valid and the complete overlay fits before sampler rebuild.
        edits = minus.replace("-2", "5") + minus.replace("-2", "-1")
        self.run_cook(m7_api.assemble("cook", mutation=(one, edits)) + """
local boundary = registry()
boundary.loot["core:loot/vault_chests"].salt = 4294967284
assert(cook(boundary).weights.silver_powder == 12)
""", count=2)
        for edits, error in ((twice + minus, "wrong loot patch"),
                             (one + minus.replace("-2", "-13") + twice, "invalid patched weight"),
                             (one + "[3] = " + twice, "expected dense patches"),
                             (one.replace("mul =", "add = 0, mul ="), "unexpected cook field add"),
                             (minus.replace("-2", "math.huge"), "invalid addend"),
                             (one.replace("1.5", "-1e-100"), "invalid multiplier"),
                             (one.replace("1.5", "0/0"), "invalid multiplier")):
            self.run_cook(m7_api.assemble("cook", mutation=(one, edits)), failure=error)

    def test_tiny_steps_final_total_and_lock(self):
        self.run_cook(m7_api.assemble("cook") + """
local tiny = lower({op = "ModifyWeightAdd", key = "silver_powder", add = 1 / SCALE})
local w = 8
for _ = 1, SCALE do w = applyWeight(w, tiny) end
assert(w == 8)
checkTotal({silver_powder = 0, salt = 0})
checkTotal({silver_powder = MAX_WEIGHT, salt = 1})
assert(not pcall(checkTotal, {silver_powder = MAX_WEIGHT, salt = 2}))
local releases = {"0.2.10", "0.3.0", "0.2.7", "0.2.9"}
assert(resolve(releases, nil) == "0.2.10")
assert(resolve(releases, "0.2.7") == "0.2.7")
assert(not pcall(resolve, {"0.2.10", "0.2.9"}, "0.2.7"))
""")


if __name__ == "__main__":
    unittest.main()
