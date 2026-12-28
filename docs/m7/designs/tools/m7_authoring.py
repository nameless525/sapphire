#!/usr/bin/env python3
"""Audit D35's published B1–B8 examples and optionally tally S71 outcomes.

This is a manual line review bound to six visible Luau fences. It neither
formats nor runs Luau. Re-review changed sources before updating their pins.
"""
import argparse
from hashlib import sha256
import json
import re
import sys
from pathlib import Path

if __package__:
    from . import m7_api
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api


# One mark per nonblank noncomment source line, including all helpers. Direct
# calls also count inside assignments, returns and checks. Count a mixed line
# once. Distinguish calls that *only* wire a builder/transaction or test so a
# reader can see how much the result depends on counting these SDK domains.
KEY = {
    "D": "domain operation",
    "B": "builder or transaction wiring only",
    "T": "Test SDK only",
    "F": "declared record or state field",
    "P": "typed event predicate",
    "-": "other (syntax, helper declaration or local guard)",
}

# Each digest covers the entire UTF-8 fence body with LF, including directives
# and final newline. Split the presentation block once, with no free helpers.
# Each task names setup and a required check, never an observed result.
BLOCKS = (
    ("Rule.when(Events.phase)", "f7bbd50f2db5703b92218380aca003c33fed325cea591b846367f2752072d5b8", (
        ("B1", "Knell phase", "DBP-BBDD---", "Bound enemy, brain and move",
         "Reject the second command and verify neither change publishes."),
    )),
    ('Save.state("rift_surge"', "0d093dfee3fd28ddb597709465e69a2d59df9dfd339ce9b3e079d4ae43fdc3aa", (
        ("B2", "Field reaction", "DDDBBDDDBDDF--", "Caster, hostile targets and named stream",
         "Reject the last hit and roll back all hits, draws and charges."),
    )),
    ('StateMachine.define("harbor_patrol"', "82a72310fa349c75a61335821cabd8809365868d5978447f672edf74b64ba9eb", (
        ("B3", "Persistent patrol", "DFFFFF--DBBD--D--D-DBDB", "Quest activation and alternate route",
         "Keep watching after a reroute and release once on termination."),
    )),
    ('Stage.ui.bind_target("hud_target"', "2cba6d704cac152504d407d22d6141fe0bc5f1b85d5f6ff07acdbf5822571fb3", (
        ("B4", "Target HUD", "DFF-", "HUD template and target view",
         "Check both target slots against the current target."),
        ("B5", "Receipt foley", "DFF-", "Shatter receipt, materials and cue",
         "Check distance and chatter suppression on matching receipts."),
        ("B6", "Mandate prompt", "DD-D-D-DFFFF---", "Local slot, mandate and disclosure",
         "Suppress stale or hidden prompts and never submit a decision."),
    )),
    ("Define.pack_manifest(", "62e926cbe261b627cea9842d99fd18b176078168d6ef4150bd72d63b0a3362ba", (
        ("B7", "Cook patch", "DFF-DFFF-DF-DF-", "Core pack, loot table and theme",
         "Resolve dependencies and verify the patched weight and HUD template."),
    )),
    ('Test.case("incapacitated_contact_is_blocked"', "094c6dea657a83a65617923aa3fc3b7ab133f5c1cbeb8f4c3b70e2a4f8b83438", (
        ("B8", "Rejection test", "TTDDDTDTTTTT-", "Eligible pair and controlled tick",
         "Require the exact denial caused by committed incapacitation."),
    )),
)


def targets(loc, intent):
    if not 0 <= intent <= loc or loc == 0:
        raise ValueError("Expected a nonempty sample with at most one intent mark per line")
    required = (171 * loc + 249) // 250
    return dict(loc=loc, intent=intent, min_intent=required,
                within_152=loc <= 152, at_least_68_4_percent=intent >= required)


def review(source):
    return _review_blocks(source)[0]


def _review_blocks(source):
    blocks = []
    bodies = {}
    m7_api.check_links.prose_lines(source, code_blocks=blocks)
    tasks = []
    for anchor, expected, parts in BLOCKS:
        name = parts[0][0]
        matches = [body for lang, body in blocks if lang.casefold() == "luau" and anchor in body]
        if len(matches) != 1 or source.count(matches[0]) != 1:
            raise ValueError(f"{name} needs one unambiguous visible D35 fence containing {anchor}")
        body = matches[0]
        digest = sha256(body.encode()).hexdigest()
        if digest != expected:
            raise ValueError(f"{name} source changed ({digest}). Review all lines before updating the pin.")
        bodies[digest] = body
        start = source.count("\n", 0, source.index(body)) + 1
        code = [(i, line) for i, line in enumerate(body.splitlines(), start)
                if line.strip() and not line.lstrip().startswith("--")]
        if len(code) != sum(len(part[2]) for part in parts):
            raise ValueError(f"{name} needs one review mark per code line")
        for task, title, marks, setup, check in parts:
            if not marks or set(marks) - KEY.keys():
                raise ValueError(f"Invalid review marks for {task}")
            rows = [dict(line=i, kind=mark, text=line) for (i, line), mark in zip(code, marks)]
            code = code[len(marks):]
            tasks.append(dict(id=task, title=title, block_sha256=digest, block_start=start,
                              loc=len(rows), intent=len(rows) - marks.count("-"),
                              setup=setup, required_check=check, lines=rows))
    rows = [row for task in tasks for row in task["lines"]]
    totals = targets(len(rows), sum(t["intent"] for t in tasks))
    totals["without_wiring_or_test_only"] = sum(row["kind"] in "DFP" for row in rows)
    # Whitespace alone can reverse the density comparison. Expand each local
    # guard into a header, a return and an end. No new intent is introduced.
    guards = sum(bool(re.search(r"\bthen\s+return\b.*\bend\s*$", row["text"])) for row in rows)
    totals["expanded_guards"] = targets(len(rows) + 2 * guards, totals["intent"])
    return dict(status="Provisional D35 source review. Canonical formatting, behavior and SDK qualification pending.",
                source=str(m7_api.D35.relative_to(m7_api.m7.D.parent)), key=KEY, tasks=tasks, totals=totals), bodies


TRIALS = 500 * 10
FIRST_MIN = 4981
CUMULATIVE_MIN = 4998


def tally(rows):
    """Tally paired outcomes by preassigned case and trial number, without inferring independence."""
    seen, first, final, unsafe = set(), [], [], []
    if not isinstance(rows, list):
        raise ValueError("Expected a JSON array of trial rows")
    for n, row in enumerate(rows, 1):
        if not isinstance(row, list) or len(row) not in (3, 4):
            raise ValueError(f"Row {n} needs a case, trial, initial outcome and at most one correction")
        case, trial, *attempts = row
        if (type(case) is not int or not 1 <= case <= 500 or
                type(trial) is not int or not 1 <= trial <= 10 or (case, trial) in seen):
            raise ValueError(f"Invalid or duplicate case/trial at row {n}")
        seen.add((case, trial))
        if any(a not in ("pass", "fail", "timeout", "unsafe") for a in attempts):
            raise ValueError(f"Invalid outcome at row {n}")
        if attempts[0] == "pass" and len(attempts) > 1:
            raise ValueError(f"Correction after a pass at row {n}")
        if attempts[0] != "pass":
            first.append([case, trial])
        if attempts[-1] != "pass":
            final.append([case, trial])
        if "unsafe" in attempts:
            unsafe.append([case, trial])
    if len(seen) != TRIALS:
        raise ValueError(f"Expected all {TRIALS} trials, received {len(seen)}")
    return dict(first=TRIALS - len(first), cumulative=TRIALS - len(final),
                first_failures=sorted(first), cumulative_failures=sorted(final), unsafe=sorted(unsafe),
                meets_counts_and_safety=(TRIALS - len(first) >= FIRST_MIN and
                                         TRIALS - len(final) >= CUMULATIVE_MIN and not unsafe))


def display(report, lines):
    print(report["status"])
    print(report["source"])
    if lines:
        print("   ".join(f"{k} {v}" for k, v in KEY.items()))
    for task in report["tasks"]:
        print(f"{task['id']}  {task['intent']:2}/{task['loc']:2} intent  {task['title']:<18} "
              f"L{task['lines'][0]['line']}–{task['lines'][-1]['line']}")
        if lines:
            print("    Setup needed", task["setup"])
            print("    Required check", task["required_check"])
            print("    Fence SHA-256", task["block_sha256"])
            for row in task["lines"]:
                print(f"    {row['line']:4} {row['kind']}  {row['text']}")
    t = report["totals"]
    print(f"{t['loc']} LOC (limit 152), {t['intent']}/{t['loc']} intent "
          f"({t['intent']/t['loc']:.2%}, need {t['min_intent']} for 68.4%).")
    expanded = t["expanded_guards"]
    print(f"With three-line guards the same code scores {expanded['intent']}/{expanded['loc']} "
          f"({expanded['intent']/expanded['loc']:.2%}).")
    print(f"Excluding builder/transaction wiring and Test-only credit gives "
          f"{t['without_wiring_or_test_only']}/{t['loc']}.")
    print(f"S71 requires {FIRST_MIN}/{TRIALS} initial, {CUMULATIVE_MIN}/{TRIALS} cumulative and no unsafe attempts.")
    result = report["s71"]["tally"]
    if result is None:
        print("No SapphireBench-500 outcomes supplied.")
    else:
        verdict = "meet" if result["meets_counts_and_safety"] else "miss"
        print(f"Supplied outcomes {verdict} the count and safety thresholds. Initial {result['first']}, "
              f"cumulative {result['cumulative']}, unsafe trials {len(result['unsafe'])}. "
              "Use --json for failure IDs.")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lines", action="store_true", help="include per-line review, hashes and setup")
    parser.add_argument("--json", action="store_true", help="emit the full review as JSON")
    parser.add_argument("--trials", type=Path, help="JSON array of [case 1..500, trial 1..10, initial, "
                        "optional correction] rows with outcomes pass, fail, timeout or unsafe")
    args = parser.parse_args(argv)
    try:
        report = review(m7_api.D35.read_text(encoding="utf-8"))
        result = tally(json.loads(args.trials.read_text(encoding="utf-8"))) if args.trials else None
    except (ValueError, OSError) as exc:
        parser.error(str(exc))
    report["s71"] = dict(trials=TRIALS, first_min=FIRST_MIN, cumulative_min=CUMULATIVE_MIN, tally=result)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        display(report, args.lines)
    return int(result is not None and not result["meets_counts_and_safety"])


if __name__ == "__main__":
    sys.exit(main())
