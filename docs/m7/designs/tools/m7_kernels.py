#!/usr/bin/env python3
"""Capture the eight M7 Rust suites serially or check a saved capture offline.

python3 -ISB designs/tools/m7_kernels.py --capture /tmp/kernels.json --runs 11
python3 -ISB designs/tools/m7_kernels.py --check /tmp/kernels.json --render /tmp/kernels.md
python3 -ISB designs/tools/m7_kernels.py --check /tmp/kernels.json --verify /tmp/kernels.md
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import math
from pathlib import Path
import platform
import re
import shutil
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
from typing import NamedTuple

TOOLS = Path(__file__).resolve().parent
if __package__:
    from .m7_core_truth import CORE
else:
    if sys.flags.isolated:
        sys.path.append(str(TOOLS))
    from m7_core_truth import CORE

VM = "sim_kernel_vm_v1"
RENDER = "render_core_v2"
PHYSICS = "physics_core_v2"
WORLD_SIM = "world_sim_core_v2"
# Native schema, ID prefix and row count are independent of the measured data.
SUITES = {
    RENDER: ("RenderCore v2", 1, "R", 12),
    "anim_core_v2": ("AnimCore v2", 2, "K", 8),
    "world_render_core_v2": ("WorldRenderCore v2", "world_render_core_v2.0", "G", 18),
    PHYSICS: ("PhysicsCore v2", 2, "P", 16),
    WORLD_SIM: ("WorldSimCore v2", 1, "W", 18),
    "ops_studio_core_v2": ("OpsStudioCore v2", 1, "O", 18),
    "procgen_core_v2": ("ProcGenCore v2", 1, "P", 12),
    VM: ("SimKernelVM v1.1", 1, "K", 6),
}
FLAGS = "--edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings".split()
TIMES = {RENDER: "opt_us", PHYSICS: "optimized_us", VM: "vm_w1_us"}
ABI = {
    RENDER: r"RenderCore v2 ABI: size, alignment and \d+ field offsets of \d+ GPU structs proven at compile time",
    "anim_core_v2": r"AnimCore v2 ABI OK \(\d+ structs verified\)",
    "world_render_core_v2": r"ABI OK \(\d+ compile-time proofs verified\)",
    PHYSICS: r"PhysicsCore v2 ABI Layout Proofs \(.*\): PASS",
    "ops_studio_core_v2": "OpsStudioCore v2 ABI layout check: OK",
    "procgen_core_v2": "ProcGenCore v2 ABI layout check: OK",
    VM: "Sapphire M7 SimKernelVM ABI & Scratch Proofs: PASS",
}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def flags(machine):
    return FLAGS + (["-C", "target-feature=-fma"] if machine.lower() in ("x86_64", "amd64") else [])


def decode(text):
    def unique(items):
        data = dict(items)
        require(len(data) == len(items), "duplicate JSON member")
        return data
    return json.loads(text, object_pairs_hook=unique)


def encode(data):
    return json.dumps(data, sort_keys=True, separators=(",", ":"), allow_nan=False)


def fingerprint(data):
    # An integrity check for accidental changes, not a signature.
    body = {k: v for k, v in data.items() if k != "sha256"}
    return hashlib.sha256(encode(body).encode()).hexdigest()



class Kit(NamedTuple):
    """Resolve measured files and published pins together, including runtime shader reads."""
    tools: Path
    core: dict


CURRENT = Kit(TOOLS, CORE)


def relative(path, kit=CURRENT):
    return path.resolve().relative_to(kit.tools).as_posix()


def shaders(kit=CURRENT):
    """R12 reads these WGSL files at run time, outside compiler dependency tracking."""
    require(not (kit.tools / "designs/tools").exists(), "shadow WGSL corpus")
    files = sorted((kit.tools / "transfer/src/bin").glob("*.wgsl"))
    files.extend(kit.tools / p for p in ("transfer/src/bloom.wgsl", "transfer/src/bin/glyphs/filter.wgsl",
                                     "graphics/src/overlay.wgsl"))
    return files


def sources(name, kit=CURRENT):
    """Reconstruct this kit's literal includes offline. Compare with rustc when building."""
    todo, hashes = [kit.tools / (name + ".rs")], {}
    if name == RENDER:
        todo.extend(shaders(kit))
    while todo:
        path = todo.pop()
        key = relative(path, kit)
        if key in hashes:
            continue
        raw = path.read_bytes()
        hashes[key] = hashlib.sha256(raw).hexdigest()
        if path.suffix == ".rs":
            src = raw.decode()
            files = re.findall(r'(?:#\[path = |include_(?:str|bytes)!\()"([^"]+)"', src)
            if path.name == "mod.rs":
                files += [m + ".rs" for m in re.findall(r"^mod (\w+);", src, re.M)]
            todo.extend(path.parent / f for f in files)
    return hashes


def pins(name, kit=CURRENT):
    """Read the Rust scorecard constants, including VM K1's two extra digests."""
    src = (kit.tools / (name + ".rs")).read_text(encoding="utf-8")
    _, _, prefix, count = SUITES[name]
    ids = [prefix + str(i) for i in range(1, count + 1)]

    def table(key, value, extra=()):
        body = src.split("pub const " + key + ":", 1)[1].split("\n];", 1)[0]
        pairs = re.findall(r'\("([^"]+)",\s*' + value + r'\)', body)
        result = dict(pairs)
        require(len(result) == len(pairs) and set(result) == set(ids).union(extra), f"{name} {key}")
        return result

    baseline = table("BASELINES", r'"([^"]+)"')
    values = table("PINNED_COUNTS", r'\[([0-9_, ]+)\]')
    extras = ("K1.tail4051", "K1.multi10") if name == VM else ()
    digests = table("PINNED_DIGEST", r'(0x[0-9a-f]{16})', extras)
    rows = []
    for kid in ids:
        a, b, c, d = map(int, values[kid].split(","))
        row = dict(id=kid, baseline=baseline[kid], digest=digests[kid],
                   work=[a, b] if a else [], bytes=[c, d] if c else [])
        if extras and kid == "K1":
            row.update(digest_4051=digests[extras[0]], digest_multi10=digests[extras[1]])
        rows.append(row)
    return rows


def record(name, suite, report, kit=CURRENT):
    """Append one complete process in order. Discard derived percentages and design estimates."""
    _, schema, _, count = SUITES[name]
    items = report["gates" if name == VM else "kernels"]
    require(report["suite"] == name and report["schema_version"] == schema
            and report["all_passed"] is True and report["savings_target_pct"] == 70
            and report["state_digest"] == report["overall_state_digest"] == kit.core[name][1]
            and len(items) == report.get("kernel_count", count) == count, f"{name} header or digest")
    suite["digest"] = report["overall_state_digest"]
    if name == RENDER:
        actual = [(r["name"], r["bytes"]) for r in report["wgsl_contracts"] if "/" in r["name"]]
        inputs = [(relative(p, kit).replace("/src/bin/", "/").replace("/src/", "/"), p.stat().st_size)
                  for p in shaders(kit)]
        require(actual == inputs, "R12 WGSL corpus mismatch")
    work, base_b, opt_b = "v2_work", "baseline_bytes", "v2_bytes"
    if name == PHYSICS:
        work, base_b, opt_b = "optimized_work", "mem_baseline_bytes", "mem_optimized_bytes"
    for i, item in enumerate(items):
        context = f"{name} row {i + 1}"
        require(item["passed"] is True and item["invariant_ok"] is True, context)
        row = {key: item[key] for key in ("id", "name", "digest", "baseline")}
        if name == VM and row["id"] == "K1":
            row.update(digest_4051=item["digest_4051"], digest_multi10=item["digest_multi10"])

        def pair(first, second):
            return [item[first], item[second]] if first in item or second in item else []

        row["work"] = pair("baseline_work", work)
        row["bytes"] = pair(base_b, opt_b)
        times = pair("scalar_us" if name == VM else "baseline_us", TIMES.get(name, "v2_us"))
        if len(suite["rows"]) == i:
            suite["rows"].append(dict(row, labels=[], us=[]))
        saved = suite["rows"][i]
        require(all(saved[k] == v for k, v in row.items()), context + " changed across runs")
        saved["labels"].append(item["savings"])
        if times:
            saved["us"].append(times)


def fair(row):
    return row["baseline"].startswith(("standard: ", "m6: "))


def check_suite(name, suite, runs, kit=CURRENT):
    require(set(suite) == {"sources", "tests", "digest", "abi", "rows"}, name + " fields")
    require(suite["sources"] == sources(name, kit), name + " source set or SHA-256 changed")
    require(type(suite["tests"]) is int and (suite["tests"], suite["digest"]) == kit.core[name],
            name + " test count or overall digest")
    abi = suite["abi"]
    require(abi is None if name == WORLD_SIM else re.fullmatch(ABI[name], abi), name + " ABI")
    expected = pins(name, kit)
    require(len(suite["rows"]) == len(expected), name + " row count")
    for row, pin in zip(suite["rows"], expected):
        context = name + " " + pin["id"]
        require(set(row) == pin.keys() | {"name", "labels", "us"}, context + " fields")
        require(encode({k: row[k] for k in pin}) == encode(pin), context + " ID, baseline, digest or counts")
        require(row["name"] and row["name"].isprintable(), context + " name")
        # Exact counts can rule out a label. Keep the native timing decision:
        # the executable classifies before rounding its times for JSON.
        labels = ("no fair baseline",)
        if fair(row):
            counts = (v for v in (row["work"], row["bytes"]) if v)
            if any(10 * b > 3 * a for a, b in counts):
                labels = ("below target",)
            else:
                labels = ("meets target", "below target") if row["work"] else ("meets target",)
        require(len(row["labels"]) == runs and all(v in labels for v in row["labels"]), context + " label")
        require(isinstance(row["us"], list) and len(row["us"]) == (runs if pin["work"] else 0),
                context + " sample count")
        for pair in row["us"]:
            require(isinstance(pair, list) and len(pair) == 2 and all(
                type(t) in (float, int) and math.isfinite(t) and t > 0 for t in pair), context + " times")


def check(data, kit=CURRENT):
    """Verify a receipt against this checkout without running a compiler or benchmark."""
    require(set(data) == {"schema", "runs", "machine", "host", "system", "rustc", "flags",
                          "started_utc", "finished_utc", "suites", "sha256"}, "capture fields")
    require(type(data["schema"]) is int and data["schema"] == 1
            and type(data["runs"]) is int and data["runs"] > 0, "schema or runs")
    require(data["flags"] == flags(data["machine"]) and data["rustc"].startswith("rustc ")
            and "\nhost: " in data["rustc"] and "\nLLVM version: " in data["rustc"], "rustc or flags")
    require(all(data[k] and data[k].isprintable() for k in ("host", "system", "machine")), "host metadata")
    times = [datetime.strptime(data[k], "%Y-%m-%dT%H:%M:%SZ") for k in ("started_utc", "finished_utc")]
    require(times[0] <= times[1], "capture order")
    require(data["suites"].keys() == SUITES.keys() == kit.core.keys(), "incomplete suite set")
    for name in SUITES:
        check_suite(name, data["suites"][name], data["runs"], kit)
    require(data["sha256"] == fingerprint(data), "capture checksum")
    return data


def load(path):
    return check(decode(Path(path).read_text(encoding="utf-8")))


def run(*args, kit=CURRENT):
    result = subprocess.run(args, cwd=kit.tools, capture_output=True, text=True, timeout=300)
    require(result.returncode == 0, f"{args[0]} failed ({result.returncode})\n"
            + (result.stderr or result.stdout)[-2000:])
    return result.stdout.strip()


def build(rustc, options, folder, name, kit=CURRENT):
    expected = sources(name, kit)
    files = set()
    for is_test in (True, False):
        exe = folder / (name + ("_test" if is_test else ""))
        deps = exe.with_suffix(".d")
        run(rustc, *options, *(["--test"] if is_test else []), name + ".rs",
            f"--emit=dep-info={deps},link={exe}", kit=kit)
        # Relative input names under designs/tools contain no spaces.
        deps_line = deps.read_text(encoding="utf-8").splitlines()[0].split(": ", 1)[1]
        files.update(relative(kit.tools / f, kit) for f in deps_line.split())
    if name == RENDER:
        files.update(relative(p, kit) for p in shaders(kit))
    require(files == expected.keys(), f"{name} unexpected inputs {files ^ expected.keys()}")
    require(expected == sources(name, kit), name + " inputs changed while compiling")
    output = run(folder / (name + "_test"), "--test-threads=1", kit=kit)
    match = re.search(r"^test result: ok\. (\d+) passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;", output, re.M)
    require(match and int(match[1]) == kit.core[name][0], f"{name} tests, expected {kit.core[name][0]}\n{output[-250:]}")
    abi = None if name == WORLD_SIM else run(folder / name, "--check-abi", kit=kit).splitlines()[0]
    return dict(tests=int(match[1]), abi=abi, sources=expected, rows=[])


def utc():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def prepare(runs, host, kits):
    require(type(runs) is int and runs > 0, "runs must be positive")
    require(host is None or (host.isprintable() and not re.search(r"[/\\`<>]", host)),
            "--host must be a public hardware model")
    for kit in kits:
        for name in SUITES:
            pins(name, kit)  # Detect incomplete source pins before paying for a build.
    rustc = shutil.which("rustc") or shutil.which(str(Path.home() / ".cargo/bin/rustc"))
    require(rustc, "rustc is required for --capture")
    machine = platform.machine()
    data = dict(schema=1, runs=runs, machine=machine, host=host or "unspecified hardware",
                system=platform.system() + " " + platform.release(), rustc=run(rustc, "-vV"),
                flags=flags(machine), started_utc=utc())
    return rustc, data


def capture(runs=11, host=None):
    rustc, header = prepare(runs, host, (CURRENT,))
    suites = {}
    data = dict(header, suites=suites)
    with TemporaryDirectory(prefix="m7_kernels_") as temp:
        folder = Path(temp).resolve()
        for name in SUITES:
            print(f"Building and testing {name}", file=sys.stderr, flush=True)
            suites[name] = build(rustc, data["flags"], folder, name)
        names = list(SUITES)
        for i in range(runs):
            print(f"Measuring round {i+1}/{runs}", file=sys.stderr, flush=True)
            for name in names:
                record(name, suites[name], decode(run(folder / name, "--json")))
                if i == 0:
                    check_suite(name, suites[name], 1)
            names = names[1:] + names[:1]
    data["finished_utc"] = utc()
    data["sha256"] = fingerprint(data)
    return check(data)


def change(row):
    """Median of within-process relative changes, independent of arm medians."""
    return median((b - a) / a for a, b in row["us"])


def timing(values):
    center = median(values)
    mad = median(abs(x - center) for x in values)
    return f"{center:,.2f} ({mad:,.2f})"


def table_row(row):
    base = opt = delta = "—"
    if row["us"]:
        base, opt = map(timing, zip(*row["us"]))
        if fair(row):
            delta = f'{change(row):+.1%}'
    counts = [" → ".join(f"{n:,}" for n in row[k]) or "—" for k in ("work", "bytes")]
    labels = row["labels"]
    label = labels[0] if len(set(labels)) == 1 else f'{labels.count("meets target")}/{len(labels)} meet'
    columns = [row["id"], base, opt, delta, *counts, label, row["baseline"]]
    return "| " + " | ".join(v.replace("|", r"\|") for v in columns) + " |"


def render(data):
    check(data)
    suites = data["suites"]
    runs = data["runs"]
    rows = [r for name in SUITES if name != VM for r in suites[name]["rows"]]
    comparable = [r for r in rows if fair(r)]
    out = [
        "# M7 native kernel evidence", "",
        f"Of {len(rows)} kernels, {len(comparable)} have an M6 or standard comparison. "
        f"Within those {len(comparable)}, {sum(change(r) > 0 for r in comparable)} took longer "
        f"by paired median, {sum(r['work'][1] > r['work'][0] for r in comparable)} did more counted work "
        f"and {sum(r['bytes'][1] > r['bytes'][0] for r in comparable)} used more counted bytes. "
        "These groups overlap. The six SimKernelVM gates are separate.", "",
        f"Captured from {data['started_utc']} to {data['finished_utc']} on {data['host']} "
        f"({data['system']}, {data['machine']}) with `{data['rustc'].splitlines()[0]}`. "
        f"Each suite ran in {runs} fresh processes, one process at a time. "
        "The first suite rotated each round. The tables use the single-worker measurements. "
        "The host scheduler chose the cores.", "",
        "**Read each row independently.** Work counts use each fixture’s own unit. Bytes cover the storage "
        "that fixture counts. Live process memory, GPU cost, whole frames and sustained device performance "
        "remain unmeasured here. Changes in work, digest or fixture scope can invalidate comparisons to "
        "earlier builds even when an ID stays the same. Do not add rows or infer a release speedup. "
        "Use the [paired M7 comparison](m7-kernel-delta.md) to compare this candidate with its predecessor.", "",
        "| Suite | Rows | Rust tests | ABI check | Overall state digest | Source |",
        "|---|---:|---:|---|---|---|",
    ]
    for name, (title, _, _, count) in SUITES.items():
        suite = suites[name]
        abi = "compile time" if suite["abi"] is None else "`--check-abi`"
        out.append(f"| [{title}](#{name.replace('_', '-')}) | {count} | {suite['tests']} | {abi} | "
                   f"`{suite['digest']}` | [Rust](tools/{name}.rs) |")
    out.extend([
        "", "## Reading the comparisons", "",
        "- Each time cell gives the median in microseconds and the median absolute deviation in parentheses. "
        "Each sample is the elapsed time reported by the Rust fixture for that arm. "
        "The Δ column takes the median of the percentage changes within processes. Positive means slower.",
        "- Arrows run from baseline to candidate. The suite names the baseline. A standard algorithm "
        "need not represent M6. Synthetic and uncached arms receive no savings credit. A dash marks a "
        "missing or inapplicable comparison.",
        "- Each process labels a row **meets target** when all applicable reductions reach 70%. "
        "Mixed labels show how many processes met the target. Only correctness, digests and counts gate "
        "the native results. Timings can vary with scheduling and load.",
    ])
    for name, (title, _, _, _) in SUITES.items():
        out.extend(["", f'<a id="{name.replace("_", "-")}"></a>', "", "## " + title, ""])
        if name == VM:
            out.extend(["K1 and K3 compare scalar bytecode to the VM at one worker. Work counts dispatches. "
                        "K2 compares only bytes. K4–K6 check invariants. Multiworker and AOT times and "
                        "design estimates are excluded.", ""])
        if name == WORLD_SIM:
            out.extend(["W18 uses the one-worker time. The eight-worker scaling run is excluded.", ""])
        out.extend(["| ID | Base µs (MAD) | Candidate µs (MAD) | Δ time | Work | Bytes | Label | Baseline |",
                    "|---|---:|---:|---:|---:|---:|---|---|"])
        out.extend(map(table_row, suites[name]["rows"]))
    out.extend([
        "", "## Reproduction", "",
        "The [capture tool](tools/m7_kernels.py) checks native test counts and suite digests against the "
        "[published values](tools/m7_core_truth.py). Every process must pass and return the pinned row "
        "digests and counts. SHA-256 covers binary and test source inputs from Rust dependency files, "
        "plus the WGSL files R12 reads at runtime. The offline check needs only Python 3.9+ and the same "
        "source tree. It checks the record and report without rerunning timings.", "",
        f"Rust flags were `{' '.join(data['flags'])}`. Test binaries used `--test` and "
        "`--test-threads=1`. Capture looks for `rustc` on PATH and then in `~/.cargo/bin`. "
        "Use `--host` with a public hardware model to record it. The model otherwise stays unrecorded.", "",
        "See the [retained arm64 pairs and labels](tools/kernel_evidence/arm64.json). "
        "The canonical payload SHA-256 for this report is "
        f"`{data['sha256']}`.", "",
        "```sh",
        "python3 -ISB designs/tools/m7_kernels.py --check designs/tools/kernel_evidence/arm64.json --verify designs/m7-kernel-evidence.md",
        f"python3 -ISB designs/tools/m7_kernels.py --capture /tmp/kernels.json --runs {runs}",
        "python3 -ISB designs/tools/m7_kernels.py --check /tmp/kernels.json --render /tmp/kernels.md",
        "```", "",
    ])
    return "\n".join(out)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--capture", type=Path, metavar="JSON", help="build, test and measure")
    action.add_argument("--check", type=Path, metavar="JSON", help="check existing data offline")
    output = parser.add_mutually_exclusive_group()
    output.add_argument("--render", type=Path, metavar="MD", help="write the report")
    output.add_argument("--verify", type=Path, metavar="MD", help="compare the report byte for byte")
    parser.add_argument("--runs", type=int, help="fresh processes per suite (default 11)")
    parser.add_argument("--host", help="public hardware model, e.g. Apple M5")
    args = parser.parse_args(argv)
    if args.check and (args.runs is not None or args.host is not None):
        parser.error("--runs and --host apply only to --capture")
    data_path, md_path = args.capture or args.check, args.render or args.verify
    if md_path and data_path.resolve() == md_path.resolve():
        parser.error("JSON and Markdown need separate paths")
    try:
        if args.capture:
            data = capture(11 if args.runs is None else args.runs, args.host)
            data_path.write_text(encode(data) + "\n", encoding="utf-8")
        else:
            data = load(data_path)
        if args.render:
            args.render.write_bytes(render(data).encode())
        if args.verify:
            require(args.verify.read_bytes() == render(data).encode(), "Markdown differs from capture")
        print(f"Checked {len(SUITES)} suites, {data['runs']} processes each, SHA-256 {data['sha256']}")
    except (OSError, ValueError, KeyError, IndexError, TypeError, AttributeError, OverflowError,
            subprocess.SubprocessError) as exc:
        parser.exit(1, f"m7_kernels: {exc}\n")


if __name__ == "__main__":
    main()
