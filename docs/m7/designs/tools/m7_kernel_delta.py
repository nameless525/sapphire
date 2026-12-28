#!/usr/bin/env python3
"""Compare this kit against the preserved M7 source inputs, in balanced process pairs.

--published performs offline validation of both data files and reports.
--capture builds and RUNS trusted code from both the pinned archive and this checkout.
Use --current to name the unmodified m7_kernels format for the second arm.
"""
import argparse
import ast
from contextlib import contextmanager
from hashlib import sha256
from io import BytesIO
from pathlib import Path
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
from zipfile import ZipFile

if __package__:
    from . import m7_kernels as k
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_kernels as k

EVIDENCE = k.TOOLS / "kernel_evidence"
ARCHIVE = EVIDENCE / "m7-start-sources.zip"
ARCHIVE_SHA = "442bc869e69e01dba75ce539b4ab3235ffc4a9f3fafdd3a93332368c2f215627"
OLD, NEW = "before", "after"
BLOCK = 2 * len(k.SUITES)


@contextmanager
def original():
    """The 35 transitive source files plus the test/digest table. No prebuilt code."""
    raw = ARCHIVE.read_bytes()
    k.require(sha256(raw).hexdigest() == ARCHIVE_SHA, "unexpected starting source archive")
    with TemporaryDirectory(prefix="m7_original_") as td, ZipFile(BytesIO(raw)) as z:
        tools = Path(td).resolve()
        for key in z.namelist():
            path = tools / key
            path.resolve().relative_to(tools)
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("xb") as out:
                out.write(z.read(key))
        # Never import the archived Python module, even during capture.
        table = "m7_core_truth.py"
        tree = ast.parse((tools / table).read_bytes())
        value, = (stmt.value for stmt in tree.body if isinstance(stmt, ast.Assign)
                  and any(isinstance(t, ast.Name) and t.id == "CORE" for t in stmt.targets))
        kit = k.Kit(tools, ast.literal_eval(value))
        expected = {p for name in k.SUITES for p in k.sources(name, kit)}
        k.require(set(z.namelist()) == expected | {table}, "incomplete or unused source inputs")
        yield kit


def schedule(runs):
    """Even Williams square. Repeat its rows with opposite arm order."""
    suites = list(k.SUITES)
    n = len(suites)
    k.require(type(runs) is int and runs > 0 and runs % BLOCK == 0 and n % 2 == 0,
              f"--runs must be a positive multiple of {BLOCK}")
    # 0, 1, -1, 2, -2, ... visits each rank once. The successive signed
    # differences cover every nonzero residue exactly once mod even n.
    offsets = [(p + 1) // 2 if p % 2 else -p // 2 for p in range(n)]
    result = []
    for r in range(runs):
        row = []
        for offset in offsets:
            i = (r + offset) % n
            first = (OLD, NEW)[(i + r + r // n) % 2]
            row.append([suites[i], first])
        result.append(row)
    return result


def capture(runs, host):
    plan = schedule(runs)
    with original() as start, TemporaryDirectory(prefix="m7_pair_") as td:
        kits = {OLD: start, NEW: k.CURRENT}
        rustc, header = k.prepare(runs, host, kits.values())
        docs = {arm: dict(header, suites={}) for arm in kits}
        dirs = {arm: Path(td).resolve() / arm for arm in kits}
        for arm, kit in kits.items():
            dirs[arm].mkdir()
            for name in k.SUITES:
                print(f"Building and testing {arm} {name}", file=sys.stderr, flush=True)
                docs[arm]["suites"][name] = k.build(rustc, header["flags"], dirs[arm], name, kit)
        executed = []
        for r, row in enumerate(plan):
            print(f"Measuring pair {r + 1}/{runs}", file=sys.stderr, flush=True)
            executed.append([])
            for name, first in row:
                for arm in (first, NEW if first == OLD else OLD):
                    suite, kit = docs[arm]["suites"][name], kits[arm]
                    output = k.run(dirs[arm] / name, "--json", kit=kit)
                    k.record(name, suite, k.decode(output), kit)
                    if r == 0:
                        k.check_suite(name, suite, 1, kit)
                executed[-1].append([name, first])
        finish = k.utc()
        for arm, doc in docs.items():
            doc["finished_utc"] = finish
            doc["sha256"] = k.fingerprint(doc)
            k.check(doc, kits[arm])
    pair = dict(schema=1, archive_sha256=ARCHIVE_SHA, before=docs[OLD],
                after_sha256=docs[NEW]["sha256"], order=executed)
    pair["sha256"] = k.fingerprint(pair)
    return pair, docs[NEW]


def check(pair, current):
    keys = {"schema", "archive_sha256", "before", "after_sha256", "order", "sha256"}
    k.require(set(pair) == keys and type(pair["schema"]) is int and pair["schema"] == 1,
              "comparison fields")
    k.require(pair["archive_sha256"] == ARCHIVE_SHA, "wrong source archive")
    k.require(pair["sha256"] == k.fingerprint(pair), "comparison checksum")
    k.require(pair["after_sha256"] == current["sha256"], "different second capture")
    before = pair["before"]
    k.require(all(before[key] == val for key, val in current.items() if key not in ("suites", "sha256")),
              "different times, sample counts, toolchain or hardware")
    k.check(current)
    k.require(pair["order"] == schedule(current["runs"]), "unbalanced execution schedule")
    with original() as start:
        k.check(before, start)


def category(old, new):
    # A digest can cover a different arithmetic or collision contract even when
    # sample counts match. Keep all such changes visible, out of speed summaries.
    for key in ("id", "name", "baseline", "digest", "digest_multi10", "digest_4051"):
        if old.get(key) != new.get(key):
            return "changed"
    for key in ("work", "bytes"):
        if old[key][:1] != new[key][:1]:
            return "changed"
    if old["work"] != new["work"] or old["bytes"] != new["bytes"]:
        return "recounted"
    return "same"


def compare(old, new, orders):
    """Summarize only candidate timings. Include both directions of the paired run."""
    tag = category(old, new)
    if not old["us"] or not new["us"]:
        return tag, ["—"] * 4, None
    a, b = [list(t[1] for t in row["us"]) for row in (old, new)]
    k.require(len(a) == len(b) == len(orders), "different arm lengths")
    changes = [(y - x) / x for x, y in zip(a, b)]
    split = [median(d for d, arm in zip(changes, orders) if arm == first) for first in (OLD, NEW)]
    wins = sum(d < 0 for d in changes)
    values = [k.timing(a), k.timing(b)]
    if tag == "changed":
        return tag, values + ["—", "—"], None
    values += [f"{median(changes):+.1%}", f"{split[0]:+.1%} / {split[1]:+.1%}"]
    return tag, values, (wins, sum(d > 0 for d in changes), *split)


def counts(old, new):
    def fmt(row):
        return f"{row[1]:,}" if row else "—"
    a, b = map(fmt, (old, new))
    return a if a == b else a + " → " + b


def render(pair, current):
    check(pair, current)
    start = pair["before"]
    runs = current["runs"]
    groups = []
    all_rows = []
    results = []
    for name, (title, _, _, _) in k.SUITES.items():
        orders = [dict(row)[name] for row in pair["order"]]
        before, after = (doc["suites"][name] for doc in (start, current))
        rows = []
        for a, b in zip(before["rows"], after["rows"]):
            tag, values, result = compare(a, b, orders)
            all_rows.append(tag if result else "changed" if tag == "changed" else "untimed")
            if result:
                results.append(result)
            extra = f"{result[0]} / {result[1]}" if result else "—"
            cells = [a["id"], tag, *values, extra, counts(a["work"], b["work"]), counts(a["bytes"], b["bytes"])]
            rows.append("| " + " | ".join(cells) + " |")
        groups.extend(["", f"## {title}", "",
                       f"[Source](tools/{name}.rs) · {before['tests']} → {after['tests']} native tests.", "",
                       "| ID | Pins | Start µs (MAD) | Now µs (MAD) | Δ | Start first / now first | Faster / slower | Work | Bytes |",
                       "|---|---|---:|---:|---:|---:|---:|---:|---:|", *rows])

    def strong(winner):
        return sum(g[winner] * 8 >= runs * 7 and all((x < 0 if winner == 0 else x > 0) for x in g[2:])
                   for g in results)

    def total(doc):
        return sum(s["tests"] for s in doc["suites"].values())

    intro = [
        "# M7 compared with its starting point", "",
        f"The eight native suites grew from **{total(start):,} to {total(current):,} tests**. "
        f"Of {len(all_rows)} rows, {all_rows.count('same')} timed rows kept the same published pins, "
        f"{all_rows.count('recounted')} kept the output and control pins but changed candidate counters, "
        f"{all_rows.count('changed')} changed their comparison or output, "
        f"and {all_rows.count('untimed')} others have no clock.", "",
        f"Among the {len(results)} timed rows with matching output and control pins, "
        f"**{strong(0)} consistently ran faster** and **{strong(1)} consistently ran slower** on this host. "
        f"Here consistent means at least {runs * 7 // 8} of {runs} pairs with the same strict sign "
        "and both order-specific medians pointing that way. This descriptive rule says nothing about "
        "the size of an effect, causality or statistical significance.", "",
        "## What changed", "",
        "The start arm is the M7 research kit before this revision. Both columns measure the candidate code "
        "in the respective kit. For comparisons to a standard algorithm or an M6 baseline, see "
        "[the current native evidence](m7-kernel-evidence.md).", "",
        "- **same** means matching fixture name, baseline, work and byte counters and state digest. "
        "**recounted** allows changes to candidate counts only. Equal pins still allow differences in "
        "coverage, precision, layout or code generation. The digest summarizes the recorded fixture.",
        "- **changed** includes a different name, control, control count or digest. Read those absolute "
        "costs when budgeting the new work. Their ratios, wins and losses are withheld. In particular, "
        "the old static P10 sweeps and the moving two-layer P10 solve answer different questions.",
        "- Time cells show median and median absolute deviation in microseconds. Δ is the median of "
        "paired percentage changes. Negative means faster. The next column divides those pairs by "
        "which executable ran first. Faster / slower counts strict comparisons and omits ties.",
        "- Work and bytes give the candidate counters, with arrows for changed values. Work units belong "
        "to each row. Bytes exclude anything the fixture does not count. Use the single-worker timings "
        "for W18 and the VM. No estimate of whole frames, GPU time, device performance or engine savings "
        "follows by adding rows.", "",
        "## Capture design", "",
        f"{current['started_utc']} to {current['finished_utc']}, {current['host']} "
        f"({current['system']}, {current['machine']}), `{current['rustc'].splitlines()[0]}`. "
        "The compiler, flags, ABI gates and test policy match the current evidence. Each suite starts "
        f"{runs} fresh processes per kit. Each pair runs consecutively. Only one measured process runs "
        "at a time. The OS controls scheduling and background load.", "",
        "The first eight rounds put every suite in every position once and put every ordered pair of "
        "distinct suites next to each other once within a round. The next eight repeat that schedule "
        "with the two executables reversed in every position. Longer runs repeat complete blocks.",
    ]
    outro = [
        "", "## Reproduce the comparison", "",
        "The [starting archive](tools/kernel_evidence/m7-start-sources.zip) contains only inputs for the "
        "eight native suites, including shaders, case data and the digest table. The "
        "[comparison tool](tools/m7_kernel_delta.py) pins its SHA-256. The offline check reconstructs "
        "the input sets, reads both sets of source constants, checks counts, runtime digests, order, "
        "timing records and hashes, then reproduces both reports. It cannot verify elapsed time independently.", "",
        "The [starting measurements and actual process order](tools/kernel_evidence/before-after.json) "
        "bind the [current measurements](tools/kernel_evidence/arm64.json) by hash. The comparison payload "
        f"SHA-256 is `{pair['sha256']}`.", "",
        "Run `--published` to verify without compiling. For a fresh capture use a trusted copy on an idle host. "
        "The second command compiles and executes programs from both source trees.", "",
        "```sh",
        "python3 -ISB designs/tools/m7_kernel_delta.py --published",
        f"python3 -ISB designs/tools/m7_kernel_delta.py --capture /tmp/comparison.json --current /tmp/current.json --runs {runs}",
        "python3 -ISB designs/tools/m7_kernel_delta.py --check /tmp/comparison.json --current /tmp/current.json --render /tmp/comparison.md",
        "python3 -ISB designs/tools/m7_kernels.py --check /tmp/current.json --render /tmp/current.md",
        "```", "",
    ]
    return "\n".join(intro + groups + outro)


def read(path):
    return k.decode(path.read_text(encoding="utf-8"))


def published():
    pair = read(EVIDENCE / "before-after.json")
    current = read(EVIDENCE / "arm64.json")
    for path, md in (("m7-kernel-delta.md", render(pair, current)), ("m7-kernel-evidence.md", k.render(current))):
        k.require((k.TOOLS.parent / path).read_bytes() == md.encode(), "report differs: " + path)
    return pair, current


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--published", action="store_true")
    action.add_argument("--capture", type=Path, metavar="COMPARISON_JSON")
    action.add_argument("--check", type=Path, metavar="COMPARISON_JSON")
    parser.add_argument("--current", type=Path, metavar="CURRENT_JSON")
    parser.add_argument("--render", type=Path, metavar="REPORT_MD")
    parser.add_argument("--runs", type=int, help=f"multiple of {BLOCK}, default {BLOCK}")
    parser.add_argument("--host", help="public hardware model")
    args = parser.parse_args()
    if args.published and (args.render or args.current):
        parser.error("--published takes no other options")
    if not args.capture and (args.host is not None or args.runs is not None):
        parser.error("--host and --runs apply only to --capture")
    if not args.published and not args.current:
        parser.error("--current is required")
    paths = [p.resolve() for p in (args.render, args.current, args.capture, args.check, ARCHIVE) if p]
    if len(set(paths)) != len(paths):
        parser.error("archive, comparison, current data and report need separate paths")
    try:
        if args.published:
            pair, current = published()
        elif args.capture:
            pair, current = capture(BLOCK if args.runs is None else args.runs, args.host)
            check(pair, current)
            for path, doc in ((args.capture, pair), (args.current, current)):
                path.write_text(k.encode(doc) + "\n", encoding="utf-8")
        else:
            pair, current = map(read, (args.check, args.current))
            check(pair, current)
        if args.render:
            args.render.write_bytes(render(pair, current).encode())
        print(f"Checked {current['runs']} paired rounds, SHA-256 {pair['sha256']}")
    except (OSError, ValueError, KeyError, IndexError, TypeError, AttributeError, OverflowError,
            subprocess.SubprocessError) as exc:
        parser.exit(1, f"m7_kernel_delta: {exc}\n")


if __name__ == "__main__":
    main()
