"""D36 finite decimal input and ordered weight parity. Trusted generated fixtures only."""
from decimal import Decimal, localcontext
import math
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1]))
import luau_check
import m7_api
from test_m7_patch_weights import LIMITS, MAX, SCALE, patch, quantize

WITNESS = "0.00000762939453125000001"


def cases():
    yield SCALE, 0, [("mul", WITNESS)]
    for kind, (low, high) in LIMITS.items():
        literals = ["0", "-0.0", "0.1", "-1e-100", "1e300", "1", "0.5", "-0.5", "1.5"]
        for raw in (low, high, -2.5, -1.5, -0.5, 0.5, 1.5, 2.5, SCALE - 0.5, SCALE + 0.5):
            x = raw / SCALE
            literals.extend(map(repr, (math.nextafter(x, -math.inf), x, math.nextafter(x, math.inf))))
        # Exact decimal midpoints between adjacent binary64 numbers. The even
        # endpoint is first the lower, then the upper of the two candidates.
        with localcontext() as ctx:
            ctx.prec = 100
            a = 0.5 / SCALE
            for _ in range(2):
                b = math.nextafter(a, math.inf)
                midpoint = (Decimal.from_float(a) + Decimal.from_float(b)) / 2
                literals.extend((str(midpoint), str(-midpoint)))
                a = b
        for text in dict.fromkeys(literals):
            for w in (0, 3, 5, 7, SCALE, MAX):
                yield w, 0, [(kind, text)]
    yield 8, 5, [("mul", "1.5")]
    yield 8, 5, [("add", "-2"), ("mul", "2")]
    yield 8, 5, [("mul", "2"), ("add", "-2")]
    yield 1, 0, [("mul", "0.5"), ("mul", "2")]
    yield 0, 0, [("add", "-0.0000152587890625"), ("add", "1")]
    yield MAX, 0, [("add", "0.0000152587890625"), ("mul", "0")]
    yield 8, MAX - 11, [("add", "5"), ("add", "-1")]
    yield 8, MAX - 11, [("add", "5")]
    yield MAX, 2, [("mul", "0")]


def expected(w, salt, edits):
    if w + salt > MAX + 1:
        return "base total"
    fields = []
    for kind, text in edits:
        fields.append(struct.pack(">d", float(text)).hex())
        try:
            fields.append(str(quantize(kind, text)))
            w = patch(w, [(kind, text)])
            fields.append(str(w))
        except ValueError as error:
            return " ".join(fields + [str(error)])
    return " ".join(fields + ["ok" if w + salt <= MAX + 1 else "final total"])


def source(fmt, w, salt, edits):
    # Preserve original tokens. A Python JSON encoder would hide decimal conversion bugs.
    rows = []
    for kind, text in edits:
        tag = "ModifyWeight" + kind.title()
        if fmt == "ron":
            rows.append(f'{tag}(key:"silver_powder",{kind}:{text})')
        elif fmt == "json":
            rows.append(f'{{"{tag}":{{"key":"silver_powder","{kind}":{text}}}}}')
        else:
            rows.append(f'{{op="{tag}",key="silver_powder",{kind}={text}}}')
    batch = ",".join(rows)
    if fmt == "ron":
        return f'ron (silver_powder:{w},salt:{salt},edits:[{batch}])'
    if fmt == "json":
        return f'json {{"silver_powder":{w},"salt":{salt},"edits":[{batch}]}}'
    return f'probe({w},{salt},{{{batch}}})'


LUAU = """
local function probe(w, salt, edits)
    local function total()
        local ok, reason = pcall(checkTotal, {silver_powder = w, salt = salt})
        assert(ok or string.find(reason, "loot total overflow", 1, true), reason)
        return ok
    end
    if not total() then print("base total") return end
    local fields = {}
    local bytes = buffer.create(8)
    for _, p in edits do
        buffer.writef64(bytes, 0, p.mul or p.add)
        table.insert(fields, string.format("%08x%08x", buffer.readu32(bytes, 4), buffer.readu32(bytes, 0)))
        local ok, op = pcall(lower, p)
        if not ok then
            assert(string.find(op, if p.mul then "invalid multiplier" else "invalid addend", 1, true), op)
            table.insert(fields, "operand range")
            print(table.concat(fields, " "))
            return
        end
        table.insert(fields, tostring(op.raw))
        local success, value = pcall(applyWeight, w, op)
        if not success then
            assert(string.find(value, "invalid patched weight", 1, true), value)
            table.insert(fields, "result range")
            print(table.concat(fields, " "))
            return
        end
        w = value
        table.insert(fields, tostring(w))
    end
    table.insert(fields, if total() then "ok" else "final total")
    print(table.concat(fields, " "))
end
"""


def malformed():
    for fmt, sep in (("ron", 'mul:'), ("json", '"mul":')):
        doc = source(fmt, 8, 5, [("mul", "1.5")])
        yield doc.replace(sep, sep + "2," + sep), "duplicate field"
        yield doc.replace(sep, sep.replace("mul", "add") + "0," + sep), "field"
        yield doc.replace("," + sep + "1.5", ""), "missing field"
        yield doc.replace("ModifyWeightMul", "Wrong"), "variant"
        yield doc.replace("1.5", '"1.5"'), "Expected float" if fmt == "ron" else "expected f64"
        yield doc.replace("8", "4294967296"), "out of bounds" if fmt == "ron" else "expected u32"
        yield doc + " junk", "trailing characters"
        yield doc.replace(':"silver_powder"', ':"unknown"'), "unknown key"
        yield source(fmt, 8, 5, []), "empty"
    yield source("ron", 8, 5, [("mul", "1.5f32")]), "64-bit floating point"
    for bad in ("NaN", "inf", "-inf"):
        yield source("ron", 8, 5, [("mul", bad)]), "nonfinite"


def run(command, lines):
    result = subprocess.run(command, text=True, input="\n".join(lines) + "\n", stdout=subprocess.PIPE,
                            cwd=HERE, check=True, timeout=120)
    return result.stdout.splitlines()


def verify():
    vectors = list(cases())
    want = [expected(*v) for v in vectors]
    runner = luau_check.build()
    code = [m7_api.assemble("cook"), LUAU] + [source("luau", *v) for v in vectors]
    results = run([runner, "pilot", "weights.luau"], code)
    if results[:1] != ["pilot cook\t1\t1"] or len(results) != len(vectors) + 1:
        raise ValueError(f"expected pilot cook and {len(vectors)} traces, got {len(results)} lines")
    for doc, got, ref in zip(code[2:], results[1:], want):
        if got != ref:
            raise ValueError(f"{doc}\nreceived {got}\nexpected {ref}")
    print(f"Luau and rational oracle agree on {len(vectors)} cases")
    inputs = [source(fmt, *v) for fmt in ("ron", "json") for v in vectors]
    bad, errors = zip(*malformed())
    with tempfile.TemporaryDirectory() as target:
        cargo = ["cargo", "run", "--offline", "--locked", "--quiet", "--target-dir", target]
        outputs = run(cargo, inputs + list(bad))
        if len(outputs) != len(inputs) + len(bad):
            raise ValueError("missing or extra Rust trace")
        for doc, got, ref in zip(inputs, outputs, want * 2):
            if got != ref:
                raise ValueError(f"{doc}\nreceived {got}\nexpected {ref}")
        for doc, got, ref in zip(bad, outputs[len(inputs):], errors):
            if got != ref and not (got.startswith("parse error:") and ref in got):
                raise ValueError(f"{doc}\nreceived {got}\nexpected {ref}")
        print(f"RON and JSON agree on {len(inputs)} inputs and reject {len(bad)} malformed records")
        witness = source("json", *vectors[0])
        default = run(cargo + ["--no-default-features"], [witness])
        if default != ["3ee0000000000001 1 1 ok"]:
            raise ValueError(f"recheck default serde_json control {witness}: {default}")
        print(f"JSON {WITNESS} default = {default[0]}, float_roundtrip = {want[0]}")


if __name__ == "__main__":
    verify()
