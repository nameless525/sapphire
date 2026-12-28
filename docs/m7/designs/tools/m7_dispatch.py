"""Audit the two historical native runs or replay a new --raw capture.

The historical runs retain only medians and screening decisions. Native
--check regenerates their non-timing columns. For new runs use --raw FILE
to verify every summary against the paired samples and pinned signatures.
Use --lifetime FILE for binding and end-to-end trials, including --single.
Use --v5 for the v5.0 captures in the archive, or --v5 FILE for a new --v5-router capture.
"""
import argparse
from decimal import Decimal, InvalidOperation
from fractions import Fraction
from hashlib import sha256
from math import ceil
from pathlib import Path
import re
import sys

if __package__:
    from .check_links import prose_lines, split_table_cells
else:
    if __name__ == "__main__" and sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from check_links import prose_lines, split_table_cells


HERE = Path(__file__).resolve().parent
SAMPLE = HERE / "luau_dispatch_sample.txt"
REPORT = HERE.parent / "m7-optimization.md"
CAPTURE = "071c72b5e3dc069daff557dfd37ceabcd9438e27a6ff450a3b2dc0d1c8e7567c"
LAYOUTS = {"MC": 16, "DA": 32}
CASES = ("zero", "sparse", "moderate", "filtered", "near-dense", "dense")
METHOD = (
    ("Host and compiler", "macOS ARM64 · Apple LLVM 17.0.0 (clang-1700.6.3.2)"),
    ("Build", "C++17 · `-O3 -DNDEBUG -fno-lto -ffp-contract=off`"),
    ("Timed work", "Native scope selection and ordered digest only · no Luau VM"),
    ("Paired values", "Forward → indexed"),
    ("Workload", "seed 730035 · 64 fixtures · 14 events per batch"),
    ("Medians", "9 warm alternating pairs · 16,384 batches per arm · 512 full rebuilds per separate sample"),
    ("Quartile screen", "Nonempty fanout and indexed Q3 below forward Q1"),
    ("Evidence retained", "Medians and decisions only · no individual timings or Q1/Q3 values"),
)


def _row(record, layout, case):
    words = record.split()
    label = f"{layout} {case}"
    n = LAYOUTS[layout]
    fanout = (0, 1, n // 4, n // 2, n - 1, n)[CASES.index(case)]
    if (len(words) != 12 or words[:3] != [layout, case, str(fanout)]
            or not all(re.fullmatch(r"\d+\.\d{2}", w) for w in words[3:10])
            or not re.fullmatch(r"0x[0-9a-f]{1,16}", words[-1])):
        raise ValueError(f"invalid dispatch record for {label}")
    forward, indexed, calls, left, right, old, new = map(Decimal, words[3:10])
    if (forward != (14 * n if fanout else 0) or indexed != calls or calls > 14 * fanout
            or (case != "filtered" and calls != 14 * fanout)
            or round(Decimal(round(calls * 64)) / 64, 2) != calls):
        raise ValueError(f"incorrect visits or calls for {label}")
    if min(left, right, old, new) <= 0:
        raise ValueError(f"nonpositive median for {label}")
    crossover = None
    if words[10] != "retain-forward":
        if fanout == 0 or left <= right:
            raise ValueError(f"no dispatch saving for {label}")
        crossover = max(1, ceil((new - old) / (left - right)))
        if words[10] != f"{crossover}.00":
            raise ValueError(f"incorrect crossover for {label}")
    gain = round(100 * (left - right) / left, 2)
    return (forward, indexed), (left, right), (old, new), gain, crossover


def _table(lines, label, header, expected):
    """Require visible, consecutive records. Ignore spacing and row order."""
    def cells(line):
        return tuple(" ".join(cell.split()) for cell in split_table_cells(line))

    starts = [i for i, line in enumerate(lines) if line.startswith("|") and cells(line) == header]
    if len(starts) != 1:
        raise ValueError(f"missing or duplicate {label} header")
    start = starts[0] + 1
    divider = cells(lines[start]) if start < len(lines) else ()
    if len(divider) != len(header) or not all(re.fullmatch(r":?-+:?", c) for c in divider):
        raise ValueError(f"invalid {label} divider")
    actual = []
    for line in lines[start + 1:]:
        if not line.startswith("|"):
            break
        actual.append(cells(line))
    if len(actual) != len(expected):
        raise ValueError(f"missing {label} rows or unexpected extra records")
    if sorted(actual) != sorted(expected):
        raise ValueError(f"incorrect {label} row: {next(row for row in expected if row not in actual)}")


def _summary(report, first, repeat):
    lines = prose_lines(report)
    _table(lines, "dispatch method", ("Native capture", "Both sessions"), METHOD)
    expected = []
    for layout, fanout in (("MC", 1), ("DA", 1), ("MC", 4), ("DA", 8), ("DA", 31)):
        label = f"{layout} · {fanout} of {LAYOUTS[layout]}"
        for name, run in (("First", first), ("Repeat", repeat)):
            visits, dispatch, rebuild, gain, batches = run[layout, fanout]
            verdict = "Fail · retain forward"
            if batches:
                verdict = f"Pass · {batches} " + ("batch" if batches == 1 else "batches")
            expected.append((label, name, " → ".join(f"{v:,.0f}" for v in visits),
                             " → ".join(f"{v:,.2f}" for v in dispatch),
                             " → ".join(f"{v:,.2f}" for v in rebuild),
                             f"{gain}%".replace("-", "−"), verdict))
    header = ("Subscribers", "Run", "Visits per batch", "Dispatch (ns)", "Rebuild (ns)",
              "Time saved", "Screen and crossover")
    _table(lines, "dispatch summary", header, expected)
    for layout, width in LAYOUTS.items():
        gains = sorted(run[layout, 1][3] for run in (first, repeat))
        pattern = rf"([+−0-9.-]+)–([+−0-9.-]+)% less(?: time)? with {width} scopes"
        if re.findall(pattern, "\n".join(lines)) != [tuple(map(str, gains))]:
            raise ValueError(f"incorrect two-run dispatch range for {layout}")


def validate(sample, report):
    """Return the expected output of native --check, without the timing data."""
    lines = [" ".join(line.split()) for line in sample.splitlines()]
    records = [line for line in lines if line.startswith(("Exact trace parity:", "MC ", "DA "))]
    method = [list(map(int, re.findall(r"\d+", line))) for line in lines if line.startswith("Median of ")]
    if len(records) != 26 or method != [[9, 16384, 14, 64, 512]] * 2:
        raise ValueError("expected two complete twelve-case dispatch captures")
    runs, signatures = [], []
    for offset in (0, 13):
        trace = [records[offset]]
        rows = {}
        for layout in LAYOUTS:
            for case in CASES:
                record = records[offset + len(trace)]
                words = record.split()
                row = _row(record, layout, case)
                rows[layout, int(words[2])] = row
                trace.append(" ".join(words[:6] + words[-1:]))
        runs.append(rows)
        signatures.append(trace)
    if signatures[0] != signatures[1]:
        raise ValueError("dispatch trace, counts or digests differ across captures")
    _summary(report, *runs)
    if sha256(sample.encode()).hexdigest() != CAPTURE:
        raise ValueError("historical dispatch capture changed, review its provenance")
    return signatures[0]


# In run order, first build FI / IF, rebuilt binary IF / FI.
RAW_DIGESTS = (
    "eaa87dfcfaf08c802a46975b80d1515e6479e9595af55437ef0fd120161b8e18",
    "684b0138b569d0f72f29aeb08e88fac9b7589c740f8a27f2ac2ccceeea75df1a",
    "0bccd3330493d397fea4d3ae1a3661a0ea5cbfa28dec9efd96582356c3fc395d",
    "03a0a2d54b3c96cc25cb23dee94dbb7b002599e52642ef6bb142aa6d5cc1575f",
)
GATHER_DIGESTS = (
    "25c157c9052d91e56c265384446c273f90c05f36521cf4055a486a0e90e787a2",
    "66bbe378285ebb302519f53d302714593cbf44679432a387fd1d3355d0d3736f",
    "febf856556d7c198eceab2dfc5f6d348d28fa5d47b94da24d3e67afeaa92664b",
    "ffa6beab34214a0d473b2dda0f5161e2bebce12c51382dd26b2c803ac57abc6a",
)
RAW_COLUMNS = ("Selector workload", "Build 1 FI", "Build 1 IF", "Build 2 IF", "Build 2 FI",
               "Passes", "Reuse batches")


def check(*, include_lifetime=False):
    """Verify the report and return the expected --check or --check-all trace."""
    report = REPORT.read_text(encoding="utf-8")
    signatures = validate(SAMPLE.read_text(encoding="utf-8"), report)
    lines = prose_lines(report)
    for gather in (False, True):
        summaries = list(archived_results(signatures, gather))
        columns = ("Gather control", *RAW_COLUMNS[1:]) if gather else RAW_COLUMNS
        _table(lines, "gather dispatch" if gather else "paired dispatch", columns, summaries)
    identities, runs = _lifetime_archive(signatures[0])
    _table(lines, "binding lifetime", LIFETIME_COLUMNS, list(_lifetime_rows(identities, runs)))
    if include_lifetime:
        return signatures[:1] + list(identities.values()) + signatures[1:]
    return signatures


PAIRS, DISPATCH_RUNS, REBUILDS = 9, 16384, 512
RAW_HEADER = (
    f"Median of {PAIRS} warm alternating pairs, {DISPATCH_RUNS} 14-event batches per arm "
    f"over 64 fixtures. {REBUILDS} full rebuilds per separate sample.",
    "MC/DA mask bytes per layout 512/1024 + metadata 256/512 + shared union 32.",
    "Retain forward on empty or unless indexed dispatch Q3 is below forward Q1.",
    "profile case fanout visits_f visits_i calls_per_batch equal_hash",
    "phase pair order total_ns_f total_ns_i",
    "summary total_ns_Q1_median_Q3_each_arm dispatch_f dispatch_i rebuild_f rebuild_i "
    "saved_pct break_even_batches",
)


def _quartiles(lines, phase, label, reverse):
    """Return Q1, median and Q3 per arm as total integer nanoseconds."""
    samples = []
    for number, line in enumerate(lines, 1):
        fields = line.split()
        order = "FI" if bool(number % 2) != reverse else "IF"
        if (len(fields) != 5 or fields[:3] != [phase, str(number), order]
                or not all(re.fullmatch(r"[1-9][0-9]{0,18}", v) and int(v) < 2**63
                           for v in fields[3:])):
            raise ValueError(f"invalid {label} {phase} pair {number}")
        samples.append(tuple(map(int, fields[3:])))
    return [sorted(arm)[2:7:2] for arm in zip(*samples)]


def validate_raw(raw):
    """Verify all 12 cases against the pinned trace and report ns per operation."""
    return _replay(raw)[0]


def _forward_control(line):
    """The compiler version is free text. Brackets are reserved for the mode."""
    match = re.fullmatch(
        r"Native scope selection \+ digest only, no Luau VM\. "
        r"[^\s\[\]]+(?: +[^\s\[\]]+)*(?P<gather> \[gather\])?[ \t]*", line)
    if not match:
        raise ValueError("invalid raw dispatch header or forward control")
    return match["gather"] is not None


def _replay(raw, trace=None):
    if trace is None:
        trace = validate(SAMPLE.read_text(encoding="utf-8"), REPORT.read_text(encoding="utf-8"))
    parity, *signatures = trace
    results = {}
    lines = raw.splitlines()
    start = 2 + len(RAW_HEADER)
    size = 2 + 2 * PAIRS
    header = list(lines[2:start])
    reverse = len(header) == len(RAW_HEADER) and header[-2].endswith(" (indexed first)")
    if reverse:
        header[-2] = header[-2].removesuffix(" (indexed first)")
    if (len(lines) != start + size * len(signatures) or lines[0] != parity
            or tuple(header) != RAW_HEADER):
        raise ValueError("invalid raw dispatch header, seed, trace or record count")
    gather = _forward_control(lines[1])

    def ns(arm, runs):
        return " / ".join(f"{total / runs:.2f}" for total in arm)

    report = [
        "| Case | Dispatch F (ns) | Dispatch I (ns) | Rebuild F (ns) | Rebuild I (ns) "
        "| Time saved | Break-even batches |",
        "|---|---:|---:|---:|---:|---:|---:|",
    ]
    for signature in signatures:
        case = lines[start:start + size]
        start += size
        layout, name, fanout, *_ = signature.split()
        label = f"{layout} {name}"
        if case[0] != signature:
            raise ValueError(f"incorrect trace, counts or digest for {label}")
        f, i = _quartiles(case[1:1 + PAIRS], "dispatch", label, reverse)
        old, new = _quartiles(case[1 + PAIRS:-1], "rebuild", label, reverse)
        saved = f[1] - i[1]
        gain = f"{100 * saved / f[1]:.2f}"
        verdict = "retain-forward"
        if int(fanout) and i[2] < f[0]:
            # Compare unrounded totals, allowing a cheaper rebuild.
            extra = new[1] - old[1]
            batches = max(1, ceil(Fraction(extra * DISPATCH_RUNS, saved * REBUILDS)))
            verdict = f"{batches}.00"
        expected = ["summary", *map(str, f + i + old + new), gain, verdict]
        if case[-1].split() != expected:
            raise ValueError(f"incorrect raw summary for {label}")
        results[label] = (gain, None if verdict == "retain-forward" else batches)
        report.append(f"| {label} | {ns(f, DISPATCH_RUNS)} | {ns(i, DISPATCH_RUNS)} "
                      f"| {ns(old, REBUILDS)} | {ns(new, REBUILDS)} | {gain}% "
                      f"| {verdict.removesuffix('.00')} |")
    return "\n".join(report), reverse, results, gather


def archived_results(trace, gather=False):
    runs = []
    prefix, digests = ("gather", GATHER_DIGESTS) if gather else ("arm64", RAW_DIGESTS)
    for number, digest in enumerate(digests, 1):
        path = HERE / "dispatch" / f"{prefix}-{number:02}.txt"
        raw = path.read_text(encoding="utf-8")
        if sha256(raw.encode()).hexdigest() != digest:
            raise ValueError(f"paired sample changed: {path.name}")
        _, reverse, results, actual_gather = _replay(raw, trace)
        if actual_gather != gather:
            raise ValueError(f"unexpected forward control: {path.name}")
        if reverse != (number in (2, 3)):
            raise ValueError(f"unexpected initial arm: {path.name}")
        runs.append(results)
    for label in runs[0]:
        gains, crossovers = zip(*(run[label] for run in runs))
        values = [f"{gain}%".replace("-", "−") if Decimal(gain) else "≈0%" for gain in gains]
        passing = [n for n in crossovers if n is not None]
        bounds = sorted({min(passing), max(passing)}) if passing else []
        yield (label, *values, f"{len(passing)}/4", "–".join(map(str, bounds)) or "—")


LIFETIME_DIGESTS = (
    "ea5f6c27fe6970107dab66e832a3ec3a1a8896b565d647b2b779b91828432cf8",
    "4041449a4e2728e7e9db19c4a07e4a426ba9e0f98afd5fa2ab3b7e1b8831ec78",
    "092ff7da0dc5e1ab9844f6aa8e205d7b74a0c21da8c380656dc100262688f749",
    "ab6e0985054f0fb25c1e88426d4b98c036920f48d193cb5c3d80ae721699c625",
)
LIFETIME_COLUMNS = ("Workload", "Index build only", "1 batch", "4 batches", "16 batches", "64 batches")
PHASES = ("bind", "life1", "life4", "life16", "life64")
LIFETIME_CASES = ("zero", "thin", *CASES[1:])


def _lifetime(raw, parity, signatures=None, *, single=False):
    """Read 14 workloads, each with a direct bind and four end-to-end comparisons."""
    lines = raw.splitlines()
    size = 1 + PAIRS * len(PHASES)
    if len(lines) != 6 + size * len(LAYOUTS) * len(LIFETIME_CASES):
        raise ValueError("incomplete or extra binding lifetime records")
    reverse = lines[2].endswith("IF first.")
    order = "IF" if reverse else "FI"
    mode = "single" if single else "lifetime"
    arms = ("F=forward gather. I=single-scope index with forward gather fallback."
            if single else "F=original indexed bind or forward gather lifetime. I=tiled indexed.")
    if (lines[0] != parity or not re.fullmatch(
            rf"Native bind and dispatch, no Luau VM\. [^\s\[\]][^\[\]]* \[{mode}\]", lines[1]) or lines[2:6] != [
                f"9 warm alternating pairs, 512 binds or 8192 batches per arm, 8 manifests, 64 fixtures, {order} first.",
                arms,
                "profile case input_hash hash_1 hash_4 hash_16 hash_64",
                "phase pair order total_ns_f total_ns_i"]):
        raise ValueError("incorrect lifetime seed, header or method")
    index = 6
    found, data = {}, {}
    for profile in LAYOUTS:
        for case in LIFETIME_CASES:
            label = f"{profile} {case}"
            identity = lines[index]
            if (not re.fullmatch(label + r"( 0x[0-9a-f]{1,16}){5}", identity)
                    or (signatures is not None and identity != signatures[label])):
                raise ValueError(f"lifetime input or trace mismatch: {label}")
            found[label] = identity
            index += 1
            data[label] = []
            for phase in PHASES:
                f, i = _quartiles(lines[index:index + PAIRS], phase, label, reverse)
                index += PAIRS
                gain = Decimal(100 * (f[1] - i[1])) / f[1]
                outcome = "win" if i[2] < f[0] else "loss" if f[2] < i[0] else "overlap"
                data[label].append((f, i, gain, outcome))
    return reverse, found, data


def _lifetime_archive(parity):
    runs, identities = [], None
    for number, digest in enumerate(LIFETIME_DIGESTS, 1):
        path = HERE / "dispatch" / f"lifetime-{number:02}.txt"
        raw = path.read_text(encoding="utf-8")
        if sha256(raw.encode()).hexdigest() != digest:
            raise ValueError(f"lifetime sample changed: {path.name}")
        reverse, identities, data = _lifetime(raw, parity, identities)
        if reverse != (number in (2, 3)):
            raise ValueError(f"unexpected initial lifetime arm: {path.name}")
        runs.append(data)
    return identities, runs


def lifetime_results(parity):
    return _lifetime_rows(*_lifetime_archive(parity))


def _lifetime_rows(identities, runs):
    for label in identities:
        row = [label]
        for samples in zip(*(run[label] for run in runs)):
            gains = [trial[2] for trial in samples]
            outcomes = {trial[3] for trial in samples}
            suffix = " W" if outcomes == {"win"} else " L" if outcomes == {"loss"} else ""
            row.append(f"{min(gains):.2f} to {max(gains):.2f}{suffix}".replace("-", "−"))
        yield tuple(row)


def _single_trial(raw):
    header = raw.splitlines()[:2]
    return len(header) == 2 and header[1].endswith(" [single]")


def validate_lifetime(raw):
    """Show normalized total ns per bind, or per batch including binding cost."""
    parity = validate(SAMPLE.read_text(encoding="utf-8"), REPORT.read_text(encoding="utf-8"))[0]
    signatures, _ = _lifetime_archive(parity)
    _, _, data = _lifetime(raw, parity, signatures, single=_single_trial(raw))
    rows = ["| Case | Phase | F (ns) | I (ns) | Saved | Quartiles |", "|---|---|---:|---:|---:|---|"]
    for label, results in data.items():
        for phase, (f, i, gain, outcome) in zip(PHASES, results):
            operations = REBUILDS if phase == "bind" else 8192
            left, right = (" / ".join(f"{t / operations:.2f}" for t in arm) for arm in (f, i))
            rows.append(f"| {label} | {phase} | {left} | {right} | {gain:.2f}% | {outcome} |")
    return "\n".join(rows)


V5_ROUTER_DIGESTS = (
    "ed085247ba6d52812a844f45704acf1cc54b98c2a2aa12d14c35cd5acd4118cd",
    "e33693342af8a9e510e3cefdfae6666b17640e19cefdccd3ad59b041aa7e5893",
    "18692839e6331940be543f3d924dca1dfbb1bc7eadc7861b178047f938195bf0",
    "e3643ab7da4c3ee9ddd80104b441552f9e16b0af80fd1902e8aa0e8a9daa66a1",
)


V5_HISTORICAL = "v5.0 Robin-Hood (historical)"
V5_CURRENT = "v5.9 DisclosureMap v2"
# The lines that the current program prints after the disclosure sections, in this order.
V5_TAIL = ("v5_router_v2", "v5_pred_v21", "v5_stage_v52", "v53_phys_abi", "v54_jobs_abi",
           "v55_lw_abi", "v56_p5_abi", "v57_procgen_abi")


class _Fields(dict):
    """The key=value words of one capture line. A missing key or a word without "=" is a ValueError."""

    def __init__(self, line):
        super().__init__()
        self.name, *words = line.split()
        for word in words:
            key, equals, value = word.partition("=")
            if not equals:
                raise ValueError(f"bad field {word!r} in {self.name}")
            self[key] = value

    def __missing__(self, key):
        raise ValueError(f"missing field {key} in {self.name}")

    def number(self, key):
        try:
            value = Decimal(self[key])
        except InvalidOperation:
            value = Decimal("NaN")
        if not value.is_finite():
            raise ValueError(f"field {key} in {self.name} is not a number")
        return value


def _saved(fields, left, right, saved, label):
    """Check a printed percentage against two printed values, each rounded to two decimals."""
    f, i, pct = (fields.number(name) for name in (left, right, saved))
    half = Decimal("0.005")
    if f <= half or i < 0:
        raise ValueError(f"invalid {left} or {right} for {label}")
    low = 100 * (1 - (i + half) / (f - half)) - half
    high = 100 * (1 - max(i - half, Decimal(0)) / (f + half)) + half
    if not low <= pct <= high:
        raise ValueError(f"incorrect {saved} for {label}")


def _v5_summary(name, f, i, runs):
    left, right = (arm[1] / runs for arm in (f, i))
    return [name, f"{left:.2f}", f"{right:.2f}", f"{100.0 * (left - right) / left:.2f}"]


def _v5_tail(lines):
    if len(lines) > len(V5_TAIL):
        raise ValueError("extra trailing lines in v5 capture")
    if [line.split(" ", 1)[0] for line in lines] != list(V5_TAIL):
        raise ValueError("missing or misplaced trailing lines in v5 capture")
    router, pred = (_Fields(line) for line in lines[:2])
    if (router["rules"], router["csr_bytes"], router["fixed_bytes"]) != ("62", "2430", "10560"):
        raise ValueError("incorrect table bytes in v5_router_v2")
    _saved(router, "fixed_bytes", "csr_bytes", "ram_saved_pct", "v5_router_v2")
    _saved(router, "base_ns", "v2_ns", "saved_pct", "v5_router_v2")
    _saved(pred, "base_ns", "v21_ns", "saved_pct", "v5_pred_v21")


def validate_v5(raw=None):
    """Verify one --v5-router capture, or the 4 captures of the v5.0 Robin-Hood map in the archive."""
    parity, *signatures = validate(SAMPLE.read_text(encoding="utf-8"), REPORT.read_text(encoding="utf-8"))
    rom_digests = {" ".join(words[:2]): words[-1] for words in map(str.split, signatures)}
    identities, _ = _lifetime_archive(parity)

    def parse_one(text, expected_reverse=None):
        lines = text.splitlines()
        if len(lines) < 10 or lines[0] != parity:
            raise ValueError("v5 capture parity mismatch")
        if "[v5-router]" not in lines[1]:
            raise ValueError("missing [v5-router] header")
        # The v5.0 map compared 4 entries at most. The current one always compares 12.
        historical = lines[1].startswith("Sapphire Luau v5.0 ")
        tariff = "4.00" if historical else "12.00"
        reverse = lines[2].endswith("IF first.")
        if expected_reverse is not None and reverse != expected_reverse:
            raise ValueError("unexpected initial arm order in v5 capture")
        rom, dyn, disc = {}, {}, {}
        idx = 4
        # 12 static ROM CSR sections (MC/DA x 6 cases)
        for layout in LAYOUTS:
            for case in CASES:
                label = f"{layout} {case}"
                if not lines[idx].startswith(f"v5_rom {label} "):
                    raise ValueError(f"missing v5_rom {label}")
                if lines[idx] != f"v5_rom {label} {rom_digests[label]}":
                    raise ValueError(f"v5_rom trace parity mismatch for {label}")
                f, i = _quartiles(lines[idx + 1:idx + 1 + PAIRS], "dispatch", label, reverse)
                s_parts = lines[idx + 1 + PAIRS].split()
                if s_parts != [*_v5_summary("summary_rom", f, i, DISPATCH_RUNS), "0.00"]:
                    raise ValueError(f"invalid summary_rom for {label}")
                rom[label] = (f, i, Decimal(s_parts[3]))
                idx += 2 + PAIRS
        # 14 dynamic EventRouter64 lifetime sections (MC/DA x 7 cases)
        for layout in LAYOUTS:
            for case in LIFETIME_CASES:
                label = f"{layout} {case}"
                if not lines[idx].startswith(f"v5_dyn {label} "):
                    raise ValueError(f"missing v5_dyn {label}")
                sig_body = lines[idx].removeprefix("v5_dyn ")
                if sig_body != identities[label]:
                    raise ValueError(f"v5_dyn trace parity mismatch for {label}")
                idx += 1
                phases = {}
                for phase in PHASES:
                    f, i = _quartiles(lines[idx:idx + PAIRS], phase, label, reverse)
                    idx += PAIRS
                    gain = Decimal(100 * (f[1] - i[1])) / f[1]
                    outcome = "win" if i[2] < f[0] else "loss" if f[2] < i[0] else "overlap"
                    phases[phase] = (f, i, gain, outcome)
                dyn[label] = phases
        # 4 disclosure sections (Q=64, 256, 1024, 4096)
        for q in (64, 256, 1024, 4096):
            if not lines[idx].startswith(f"v5_disclosure Q={q} "):
                raise ValueError(f"missing v5_disclosure Q={q}")
            hdr = _Fields(lines[idx])
            if hdr.number("max_psl") >= 4 or hdr["probes_rh"] != tariff:
                raise ValueError(f"SO6 probe tariff of {tariff} violated at Q={q}")
            _saved(hdr, "probes_lin", "probes_rh", "probe_saved_pct", f"Q={q}")
            if not historical:
                if hdr.number("drops"):
                    raise ValueError(f"dropped keys at Q={q}")
                _saved(hdr, "hash_map_bytes", "total_bytes", "ram_saved_pct", f"Q={q}")
            f, i = _quartiles(lines[idx + 1:idx + 1 + PAIRS], "lookup", f"Q={q}", reverse)
            s_parts = lines[idx + 1 + PAIRS].split()
            if s_parts != _v5_summary("summary_disclosure", f, i, 4096):
                raise ValueError(f"invalid summary_disclosure at Q={q}")
            disc[q] = (f, i, Decimal(s_parts[3]), hdr.number("probe_saved_pct"))
            idx += 2 + PAIRS
        if not historical:
            _v5_tail(lines[idx:])
        elif idx != len(lines):
            raise ValueError("extra trailing lines in v5 capture")
        return {"rom": rom, "dyn": dyn, "disclosure": disc, "reverse": reverse,
                "version": V5_HISTORICAL if historical else V5_CURRENT}

    if raw is not None:
        try:
            return parse_one(raw)
        except IndexError:
            raise ValueError("v5 capture ends early") from None

    runs = []
    for number, digest in enumerate(V5_ROUTER_DIGESTS, 1):
        path = HERE / "dispatch" / f"v5-router-{number:02}.txt"
        text = path.read_text(encoding="utf-8")
        if sha256(text.encode()).hexdigest() != digest:
            raise ValueError(f"v5-router sample changed: {path.name}")
        runs.append(parse_one(text, expected_reverse=(number in (2, 3))))
    # Verify 0 persistent lifetime regressions across all 4 alternating captures.
    persistent_losses = []
    for label in runs[0]["dyn"]:
        for phase in PHASES[1:]:
            outcomes = {r["dyn"][label][phase][3] for r in runs}
            if outcomes == {"loss"}:
                persistent_losses.append((label, phase))
    if persistent_losses:
        raise ValueError(f"v5 dynamic lifetime regression(s): {persistent_losses}")
    return {"runs": runs, "persistent_losses": 0}


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--raw", type=Path, help="verify one luau_dispatch --raw capture")
    group.add_argument("--lifetime", type=Path, help="analyze a full bind + dispatch capture")
    group.add_argument("--v5", nargs="?", const="archive", help="verify the v5.0 archive, or one --v5-router capture")
    args = parser.parse_args()
    try:
        if args.v5:
            if args.v5 == "archive":
                res = validate_v5()
                print(f"Verified 4 alternating v5-router captures of {res['runs'][0]['version']}: persistent_losses={res['persistent_losses']}/56.")
            else:
                res = validate_v5(Path(args.v5).read_text(encoding="utf-8"))
                print(f"Verified single v5-router capture of {res['version']}: {len(res['rom'])} ROM, {len(res['dyn'])} dynamic, {len(res['disclosure'])} disclosure cases.")
        elif args.lifetime:
            raw = args.lifetime.read_text(encoding="utf-8")
            table = validate_lifetime(raw)
            if _single_trial(raw):
                print("Q1 / median / Q3. F = forward gather, I = single-scope index. "
                      "Moderate, filtered, near-dense and dense include fallback to forward gather.\n")
            else:
                print("Q1 / median / Q3. F = original indexed bind or gather lifetime, I = tiled index.\n")
            print(table)
        elif args.raw:
            raw = args.raw.read_text(encoding="utf-8")
            table, _, _, gather = _replay(raw)
            mode = "forward gather" if gather else "branching forward"
            print(f"Each arm shows Q1 / median / Q3. F = {mode}, I = indexed.\n")
            print(table)
        else:
            check()
            print("Two historical runs, eight dispatch captures and four lifetime captures match the report.")
    except (OSError, ValueError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
