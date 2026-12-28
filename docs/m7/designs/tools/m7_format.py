#!/usr/bin/env python3
"""Compare the D35 B1–B8 examples with shorter B1 and B6 bindings offline.
Supply a trusted StyLua 2.6.0 executable to reproduce both captures.
No Luau is run or typechecked.
"""
import argparse
import copy
from hashlib import sha256
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile

if __package__:
    from . import m7_authoring as bench, m7_edit
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_authoring as bench
    import m7_edit


DIRECTORY = Path(__file__).resolve().parent / "luau_types"
CONFIG = DIRECTORY / "authoring.toml"
CONFIG_HASH = "64dcf15692c650e4de0a0c065a4352732b738f8d5840f5e0bd658208c406846e"
CAPTURE = DIRECTORY / "authoring.lines"
CAPTURE_HASH = "388ee38a63aff55da418aa629745c0877d7710843f36ce9310c550ada212e049"
SHORT_CAPTURE = DIRECTORY / "authoring-short.lines"
SHORT_CAPTURE_HASH = "08368c409a1f8751f19a1cd96a0244911d560c9aabdeafd2c66c008fd39f2e60"
ATOMIC = bench.m7_api.PILOT / "knell_atomic.luau"
ATOMIC_HASH = "a202bc566fcf113eb5a2885de16a187e2b3e13a36735c411fbaa7f195484b8cd"
CONSENT = bench.m7_api.PILOT / "consent.luau"
CONSENT_HASH = "6a3293ba3e548226cb4c9c2abbd651a5a6befbc72d7024d9a3feae7a4177c4f0"
VERSION = "stylua 2.6.0"

# The short forms move these obligations into the SDK. They do not remove
# any failure path from the comparison or earn intent credit for host work.
GUARDS = {
    "B1": "Stop on the first command error and publish neither change.",
    "B6": "Show no prompt if the local slot, pending mandate or disclosed subject is absent, "
          "or if the request fails.",
}


def invoke(cmd, body=b""):
    run = subprocess.run(cmd, input=body, capture_output=True, timeout=30)
    if run.returncode or run.stderr:
        detail = run.stderr.decode(errors="replace").strip()
        raise ValueError(f"StyLua failed (exit {run.returncode}) {detail}")
    return run.stdout


def checked(path, expected):
    data = path.read_bytes()
    if sha256(data).hexdigest() != expected:
        raise ValueError(f"{path.name} changed. Review both samples before updating the pin.")
    return data


def check_body(body):
    # These fixtures have exactly two directive lines and no other
    # comments. Mask string literals first so strings like "--strict" pass while
    # inline or block comment/formatting escapes are still rejected.
    strict, mode, code = body.split("\n", 2)
    masked_code = m7_edit._mask_luau_strings(code)
    if (strict != "--!strict" or mode not in ("--@sim", "--@stage", "--@cook", "--@test")
            or "--" in masked_code or "\r" in body or not body.endswith("\n")):
        raise ValueError("Expected LF, strict and mode headers, and no further comments or directives")


def classify(section, expected, ids, tasks):
    """Each @ header pins source and output. Each later row has a task, mark
    and full physical line. A dot excludes only directives and blank lines.
    """
    header, *records = section.splitlines()
    original, normalized = header.split()
    if original != expected:
        raise ValueError(f"{ids[0]} capture does not match the formatter input")
    lines, order = [], []
    for i, record in enumerate(records, 1):
        task, suffix = record.split(" ", 1)
        mark, _, text = suffix.partition(" ")
        lines.append(text + "\n")
        if task not in ids:
            raise ValueError(f"Unknown task {task}")
        if not order or order[-1] != task:
            order.append(task)
        if not text.strip() or text.startswith("--"):
            if mark != ".":
                raise ValueError(f"{task} line {i} must be excluded")
        elif mark not in bench.KEY:
            raise ValueError(f"{task} line {i} needs one review mark")
        else:
            tasks[task]["lines"].append(dict(line=i, kind=mark, text=text))
    if order != ids:
        raise ValueError("Changed B1–B8 task boundaries")
    body = "".join(lines)
    check_body(body)
    if sha256(body.encode()).hexdigest() != normalized:
        raise ValueError(f"{order[0]} normalized body changed")
    for task in order:
        tasks[task]["input_sha256"] = original
        tasks[task]["normalized_sha256"] = normalized
        tasks[task].update(counts(tasks[task]["lines"]))
    return body.encode()


def counts(rows):
    # Test-only includes the four fields of the wrapped mobile budget.
    # Count mixed calls once, preserving the credit for a domain operation.
    kinds = [r["kind"] for r in rows]
    return dict(loc=len(rows), intent=len(rows) - kinds.count("-"),
                without_wiring_or_test_only=sum(k in "DFP" for k in kinds))


def audit(tasks, inputs, capture, pin, samples):
    sections = checked(capture, pin).decode().split("@ ")
    if sections[0] or len(sections) != 1 + len(inputs):
        raise ValueError("Expected one capture per formatter input")
    for (ids, body), section in zip(inputs, sections[1:]):
        check_body(body)
        for task in ids:
            tasks[task] = dict(tasks[task], lines=[])
        captured = classify(section, sha256(body.encode()).hexdigest(), ids, tasks)
        samples.append((ids[0], body.encode(), captured))
    totals = counts([row for task in tasks.values() for row in task["lines"]])
    totals.update(bench.targets(totals["loc"], totals["intent"]))
    return dict(capture_sha256=pin, tasks=list(tasks.values()), totals=totals)


def _group_pass(work, cmd, files):
    # Even a sample that is already formatted needs an acknowledgement.
    # Keep the filenames, config name and thread count independent of the host.
    run = subprocess.run([*cmd, "--verbose", "--color", "Never", "--no-ignore-vcs",
                          "--num-threads", "4", *files], cwd=work,
                         input=b"", capture_output=True, timeout=30)
    if run.returncode or run.stdout:
        raise ValueError(f"StyLua failed (exit {run.returncode}) {run.stderr.decode(errors='replace').strip()}")
    lines = iter(run.stderr.decode().splitlines())
    error = "Unexpected StyLua verification log. Use --separate for individual checks."
    if next(lines, "") != "debug: resolved options: Opt {":
        raise ValueError(error)
    options = set()
    for line in lines:
        if line == "}":
            break
        if not line.startswith("    ") or re.search(r"\b(?:warn(?:ing)?|error):", line, re.IGNORECASE):
            raise ValueError(error)
        options.add(line.strip())
    if (not {"verify: true,", "no_editorconfig: true,", "respect_ignores: false,"} <= options
            or next(lines, "") != "debug: config: explicit config path provided at authoring.toml"
            or next(lines, "") != "debug: creating a pool with 4 threads"):
        raise ValueError(error)
    pending = set(files)
    for line in lines:
        event = re.fullmatch(r"debug: formatted (\w+\.luau) in [0-9]+(?:\.[0-9]+)?(?:ns|[µμu]s|ms|s)", line)
        if not event or event[1] not in pending:
            raise ValueError(error)
        pending.remove(event[1])
    if pending:
        raise ValueError(error)


def reproduce(binary, config, samples, separate):
    if invoke([binary, "--version"]) != (VERSION + "\n").encode():
        raise ValueError(f"Expected {VERSION}")
    with tempfile.TemporaryDirectory(prefix="sapphire-stylua-") as directory:
        work = Path(directory)
        path = work / "authoring.toml"
        path.write_bytes(config)
        cmd = [binary, "--config-path", path if separate else path.name, "--no-editorconfig", "--verify"]
        if separate:
            for label, body, captured in samples:
                first = invoke([*cmd, "-"], body)
                if invoke([*cmd, "-"], first) != first:
                    raise ValueError(f"{label} formatting is not idempotent")
                if first != captured:
                    raise ValueError(f"{label} formatting differs from the capture")
            checked(path, CONFIG_HASH)
            return
        files = {f"sample{i}.luau": sample for i, sample in enumerate(samples)}
        for name, (_, body, _) in files.items():
            (work / name).write_bytes(body)
        for message in ("differs from the capture", "is not idempotent"):
            _group_pass(work, cmd, files)
            checked(path, CONFIG_HASH)
            for name, (label, _, captured) in files.items():
                actual_bytes = (work / name).read_bytes()
                if actual_bytes != captured:
                    actual_sha = sha256(actual_bytes).hexdigest()
                    captured_sha = sha256(captured).hexdigest()
                    raise ValueError(
                        f"{label} formatting {message} (sha256 {actual_sha} != {captured_sha})"
                    )


def review(source, stylua=None, *, separate=False):
    if separate and stylua is None:
        raise ValueError("--separate requires --stylua")
    raw, bodies = bench._review_blocks(source)
    tasks = {t["id"]: dict(t, source=raw["source"], guard=GUARDS.get(t["id"])) for t in raw["tasks"]}
    config = checked(CONFIG, CONFIG_HASH)
    inputs = [([part[0] for part in parts], bodies[digest]) for _, digest, parts in bench.BLOCKS]
    samples = []
    baseline = audit(tasks, inputs, CAPTURE, CAPTURE_HASH, samples)

    # Keep B4–B5 verbatim from the original unformatted Stage fence. Substitute
    # the entire B6 listener, sharing the existing strict and mode directives.
    stage = bodies[tasks["B6"]["block_sha256"]]
    prelude, listener, _ = stage.partition("Stage.events.tick_receipts(")
    atomic = checked(ATOMIC, ATOMIC_HASH).decode()
    prompt = checked(CONSENT, CONSENT_HASH).decode()
    check_body(prompt)
    if not listener or not prompt.startswith("--!strict\n--@stage\n"):
        raise ValueError("Expected a Stage listener and Stage binding for B6")
    changed = [(["B1"], atomic), (["B4", "B5", "B6"], prelude + prompt.split("\n", 2)[2])]
    paired = copy.deepcopy(tasks)
    for task, path, digest in (("B1", ATOMIC, ATOMIC_HASH), ("B6", CONSENT, CONSENT_HASH)):
        paired[task] = dict(tasks[task], source=str(path.relative_to(bench.m7_api.m7.D.parent)),
                            block_start=1, block_sha256=digest)
    short = audit(paired, changed, SHORT_CAPTURE, SHORT_CAPTURE_HASH, samples)
    if stylua is not None:
        reproduce(Path(stylua).resolve(strict=True), config, samples, separate)
    return dict(baseline, source=raw["source"], formatter=VERSION, reproduced=stylua is not None,
                config_sha256=CONFIG_HASH, key=bench.KEY, short=short,
                status="Line review only. Behavior and SDK qualification remain unverified.")


def display(report, lines):
    print("Reproduced with two verified passes." if report["reproduced"] else "Checked archived review only.")
    print(report["formatter"], report["source"])
    if lines:
        print("   ".join(f"{k} {v}" for k, v in report["key"].items()))
    print("D35 baseline")
    display_sample(report, lines)
    print("Paired sample with atomic Knell and a bound mandate prompt")
    display_sample(report["short"], lines)
    print(report["status"])


def display_sample(report, lines):
    for task in report["tasks"]:
        print(f"{task['id']}  {task['intent']:2}/{task['loc']:2} intent  {task['title']}")
        if lines:
            print("    Setup needed", task["setup"])
            print("    Required check", task["required_check"])
            if task["guard"]:
                print("    Required guard", task["guard"])
            print("    Source", task["source"], "block SHA-256", task["block_sha256"])
            if task["input_sha256"] != task["block_sha256"]:
                print("    Combined Stage input SHA-256", task["input_sha256"])
            print("    Normalized input SHA-256", task["normalized_sha256"])
            for row in task["lines"]:
                print(f"    {row['line']:3} {row['kind']}  {row['text']}")
    t = report["totals"]
    print(f"{t['loc']} LOC (limit 152), {t['intent']}/{t['loc']} intent "
          f"({t['intent']/t['loc']:.2%}, need {t['min_intent']} for 68.4%).")
    print(f"Excluding pure wiring and Test-only lines including budget fields "
          f"gives {t['without_wiring_or_test_only']}/{t['loc']} intent.")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--stylua", type=Path, help="rerun a trusted StyLua 2.6.0 executable")
    parser.add_argument("--separate", action="store_true", help="use the individual stdin checks with --stylua")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--lines", action="store_true", help="show marks by normalized fence line")
    mode.add_argument("--json", action="store_true", help="emit the full report")
    args = parser.parse_args(argv)
    try:
        report = review(bench.m7_api.D35.read_bytes().decode(), args.stylua, separate=args.separate)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.error(str(error))
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        display(report, args.lines)


if __name__ == "__main__":
    main()
