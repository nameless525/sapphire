#!/usr/bin/env python3
"""Numerical preflight for six of 22 S117 drives and the S118 low mantle and outside corner.

python3 -ISB designs/tools/m7_motion.py --demo
python3 -ISB designs/tools/m7_motion.py --example expected
python3 -ISB designs/tools/m7_motion.py --example measured
python3 -ISB designs/tools/m7_motion.py expected.json measured.json

Use --example for synthetic JSON shapes only. Freeze expected independently.
Each case lists legacy IDs in original order and maps Step 8 and final sample
IDs to expected support/face IDs including generation. Encode limb, patch,
time and any view/tap in sample IDs. Provide all required loaded samples.
Use L@ or R@ followed by a nonblank plant ID for each legacy foot span.
Pose IDs are opaque nonblank text. The two schedules may differ.
Check the meaning, generation and completeness of frozen IDs independently.
The two legacy hand windows require the exact IDs and order shown by
--example expected. For mantle_0.53 (0.53 m wrist target on a 0.50 m
ledge) use "811" through "818". For outside_corner use the 40 original
held palms at ticks 962–998, including the seven ray misses, in tick order
with L before R on ties (e.g. "L@965", "R@965").
Check any additional holds in both pose schedules and the native replay.

In measured, legacy_mm maps each plant to its original sum of sole peaks,
each mantle frame to its worst original wrist miss or each corner hold sample
to its nearest-face distance. In both pose streams supply actual support and
nonnegative errors in mm. Measure tangential slide from plant onset in the
support frame, sink beyond softness, and wrist and hand against assigned
targets. Count probe misses, lost holds, early releases and joint or body
envelope violations across each case. Missing measurements invalidate input.
Export distances losslessly, widening native f32 metres before conversion.
Repeat the original native tests, including the 75% fit-off span floors
and full climb. This file checks the absolute plant floors per foot.

Exit 0 for a clean preflight or completed example, 1 for breached limits,
2 for invalid evidence. This cannot verify annotation provenance, geometry,
additional D1 limits or engine behavior. No M7 qualification.
"""
import argparse
from decimal import Decimal, InvalidOperation
import json
from operator import eq
from pathlib import Path
import re
from struct import pack, unpack


# M6 observations at 185b06b4. See D16 "Retire the four exemptions" for
# S117 foot plants and D8 "Dynamic traversal and reach" for S118 hand windows.
FEET = {"forward_3": 3.5, "30deg_3": 76.1, "45deg_3": 74.0,
        "side_0.5": 224.2, "side_1": 149.1, "turn160_4": 18.3}
MANTLE, CORNER = "mantle_0.53", "outside_corner"
CASES = (*FEET, MANTLE, CORNER)
STAGES = ("step8", "final")
FAULTS = ("missed_probes", "lost_holds", "early_releases", "limit_violations")
FOOT = {"slide_mm": 5, "float_mm": 3, "sink_mm": 2}
HAND = {"wrist_mm": 2, "hand_mm": 2}
# feet_fit.rs compares against 0.02_f32 in metres, slightly below 20 mm.
# Widen before scaling and store as exact Decimal so boundary comparisons never suffer
# float64 rounding upward (e.g. Decimal("19.999999552965163") stays strictly < cutoff).
PLANT_LIMIT_MM = Decimal(str(unpack("<f", pack("<f", 0.02))[0] * 1000))
MIN_PLANTS_PER_FOOT = {"forward_3": 3, "30deg_3": 3, "45deg_3": 3,
                       "side_0.5": 2, "side_1": 3, "turn160_4": 1}
MANTLE_IDS = tuple(map(str, range(811, 819)))
CORNER_IDS = tuple(f"{hand}@{tick}" for tick in range(962, 999)
                   for hand, start, end in (("L", 965, 978), ("L", 990, 998),
                                            ("R", 962, 965), ("R", 978, 990))
                   if start <= tick <= end)


def unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result or not key.strip():
            raise ValueError(f"duplicate or blank key {key!r}")
        result[key] = value
    return result


def exact(row, keys, where):
    if not isinstance(row, dict):
        raise ValueError(f"{where} requires a JSON object")
    if row.keys() != keys:
        missing = keys - row.keys()
        detail = (f"missing {min(missing, key=repr)!r}" if missing
                  else f"unexpected {min(row.keys() - keys, key=repr)!r}")
        raise ValueError(f"{where} {len(row)}/{len(keys)} entries, {detail}")


def valid_id(value):
    if type(value) is not str or not value.strip():
        return False
    if not value.isascii():
        value.encode("utf8")  # Reject unpaired surrogates, including escaped JSON input.
    return True


def sample_label(key):
    return key if key.isprintable() else ascii(key)


def distance(value, where, name="", sample_id=None):
    if type(value) is int and value >= 0:
        return value
    if type(value) is Decimal and value.is_finite() and value >= 0:
        return value
    if type(value) is float:
        return distance(Decimal(str(value)), where, name, sample_id)
    if sample_id is not None:
        where = f"{where} {sample_label(sample_id)}"
    field = f"{where} {name}" if name else where
    raise ValueError(f"{field} requires a finite nonnegative distance")


def legacy_coverage(case, ids, samples, where):
    # Equal in order implies uniqueness because the measured keys are unique.
    if type(samples) is dict and len(samples) == len(ids):
        if all(map(eq, ids, samples)):
            return
        # Permutations are legal. Remove every ID from a copy of the index.
        remaining = samples.copy()
        for key in ids:
            remaining.pop(key, None)
        if not remaining:
            return
        del remaining
    keys = dict.fromkeys(ids).keys()
    if len(keys) != len(ids):
        raise ValueError(f"{case} duplicate legacy sample")
    exact(samples, keys, where)


def check_legacy(case, ids, samples, issues):
    if not isinstance(ids, list) or not ids or not all(map(valid_id, ids)):
        raise ValueError(f"{case} invalid legacy sample list")
    if case == MANTLE and tuple(ids) != MANTLE_IDS:
        raise ValueError(f"{case} requires legacy IDs '811' through '818' in order")
    if case == CORNER and tuple(ids) != CORNER_IDS:
        raise ValueError(f"{case} requires the 40 ordered palm IDs from --example expected")
    where = case + " legacy"
    legacy_coverage(case, ids, samples, where)
    if case in FEET:
        counts = {"L": 0, "R": 0}
        for key in ids:
            side, _, plant = key.partition("@")
            if side not in counts or not plant.strip():
                raise ValueError(f"{where} requires L@plant or R@plant, got {key!r}")
            counts[side] += 1
        minimum = MIN_PLANTS_PER_FOOT[case]
        if min(counts.values()) < minimum:
            raise ValueError(f"{where} requires at least {minimum} plants per foot")
    peak = later = -1
    over = 0
    for key in ids:
        value = distance(samples[key], where, key)
        if value > peak:
            peak = value
        if case == MANTLE and key != MANTLE_IDS[0] and value > later:
            later = value
        if case == CORNER and value > 30:
            over += 1
    summary = f"legacy peak {peak} mm"
    if case in FEET and (peak >= 20 or peak >= PLANT_LIMIT_MM):
        issues.append("legacy slide >=0.02_f32 m")
    if case == MANTLE:
        summary += f", excluding first {later} mm"
        if peak > Decimal("124.1") or later > Decimal("116.9"):
            issues.append("legacy wrist regression")
    if over:
        issues.append(f"{over} nearest-face samples >30 mm")
    return summary


def check_stage(case, stage, targets, samples, issues):
    prefix = f"{case} {stage}"
    if not isinstance(targets, dict) or not targets:
        raise ValueError(f"{case} empty or invalid {stage} schedule")
    exact(samples, targets.keys(), prefix)
    limits = FOOT if case in FEET else HAND
    fields = {"support", *limits}
    peaks = dict.fromkeys(limits, (-1, ""))
    wrong = 0
    for key, target in targets.items():
        if not valid_id(key):
            raise ValueError(f"{prefix} invalid sample ID")
        sample = samples[key]
        if type(sample) is not dict or sample.keys() != fields:
            exact(sample, fields, f"{prefix} {sample_label(key)}")
        support = sample["support"]
        # Equal plain strings share the target's validity, including UTF-8.
        if not valid_id(target) or type(support) is not str:
            raise ValueError(f"{prefix} {sample_label(key)} invalid support")
        if support != target:
            if not valid_id(support):
                raise ValueError(f"{prefix} {sample_label(key)} invalid support")
            wrong += 1
        for name in limits:
            value = distance(sample[name], prefix, name, key)
            # Keep the lexicographically last ID when two peaks tie.
            candidate = value, key
            if candidate > peaks[name]:
                peaks[name] = candidate
    if wrong:
        issues.append(f"{stage} wrong support on {wrong} samples")
    summary = f", {stage} {len(samples)}/{len(targets)}"
    for name, cap in limits.items():
        value, key = peaks[name]
        summary += f" {name}={value}"
        if value > cap or (name == "slide_mm" and value == cap):
            issues.append(f"{stage} {sample_label(key)} {name}={value}")
    return summary


def check_cases(pairs):
    lines, failed = {}, False
    for case, plan, row in pairs:
        if type(case) is not str or case not in CASES or case in lines:
            raise ValueError("unexpected or repeated case")
        exact(plan, {"legacy_ids", *STAGES}, case)
        exact(row, {"legacy_mm", *STAGES, *FAULTS}, case)
        issues = []
        summary = check_legacy(case, plan["legacy_ids"], row["legacy_mm"], issues)
        for key in FAULTS:
            if type(row[key]) is not int or row[key] < 0:
                raise ValueError(f"{case} invalid count {key}")
            if row[key]:
                issues.append(f"{key}={row[key]}")
        for stage in STAGES:
            summary += check_stage(case, stage, plan[stage], row[stage], issues)
        failed |= bool(issues)
        lines[case] = f"{case} {summary}  " + ("FAIL " + ", ".join(issues) if issues else "OK")
        del plan, row
    if len(lines) != len(CASES):
        raise ValueError("incomplete motion case stream")
    return [lines[case] for case in CASES], failed


def check(expected, measured):
    exact(expected, set(CASES), "expected cases")
    exact(measured, set(CASES), "measured cases")
    return check_cases((case, expected[case], measured[case]) for case in CASES)


def case_rows(path):
    """Split only the outer JSON object. Leave every key and value to json."""
    source = path.read_text(encoding="utf8")
    decode = json.JSONDecoder(object_pairs_hook=unique, parse_float=Decimal).raw_decode
    whitespace = re.compile(r"[ \r\n\t]*").match

    def consume(pos, token):
        pos = whitespace(source, pos).end()
        if not source.startswith(token, pos):
            raise ValueError(f"{path} expected {token!r} at character {pos}")
        return whitespace(source, pos + len(token)).end()

    seen = set()
    pos = 0
    for _ in CASES:
        pos = consume(pos, "," if seen else "{")
        case, pos = decode(source, pos)
        if type(case) is not str or case not in CASES or case in seen:
            raise ValueError(f"{path} unexpected or repeated case")
        seen.add(case)
        row, pos = decode(source, consume(pos, ":"))
        yield case, row
        del row
    if consume(pos, "}") != len(source):
        raise ValueError(f"{path} trailing data")


def paired_cases(expected, measured):
    # Decode each measured case once. Only out-of-order plans need buffering.
    plans = case_rows(expected)
    pending = {}
    for case, row in case_rows(measured):
        while case not in pending:
            key, plan = next(plans)
            pending[key] = plan
            del plan
        yield case, pending.pop(case), row
        del row
    # The last yield precedes validation of the expected file's closing brace.
    next(plans, None)


def example():
    expected, measured = {}, {}
    for case in CASES:
        if case in FEET:
            ids = [f"{foot}@{i}" for i in range(MIN_PLANTS_PER_FOOT[case]) for foot in "LR"]
        else:
            ids = list(MANTLE_IDS if case == MANTLE else CORNER_IDS)
        plan = expected[case] = {"legacy_ids": ids}
        row = measured[case] = dict.fromkeys(FAULTS, 0)
        legacy = row["legacy_mm"] = dict.fromkeys(ids, 1)
        if case == MANTLE:
            legacy[ids[0]], legacy[ids[1]] = 124.1, 116.9
        else:
            legacy[ids[0]] = 30 if case == CORNER else 19.999
        for stage in STAGES:
            plan[stage] = {"L@1": "surface#1"}
            sample = dict(FOOT, slide_mm=4.999) if case in FEET else dict(HAND)
            row[stage] = {"L@1": dict(sample, support="surface#1")}
    return expected, measured


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--demo", action="store_true")
    modes.add_argument("--example", choices=("expected", "measured"))
    parser.add_argument("files", nargs="*", type=Path)
    args = parser.parse_args(argv)
    if len(args.files) != (0 if args.demo or args.example else 2):
        parser.error("use expected.json measured.json or one example mode")
    if args.example:
        expected, measured = example()
        print(json.dumps(expected if args.example == "expected" else measured, indent=2))
        return 0
    try:
        if args.demo:
            print("Historical negative baseline, M6 185b06b4 (six of 22 drives). "
                  "New contact measurements unavailable.")
            for case, peak in FEET.items():
                print(case, peak, "mm", "over 20 mm" if Decimal(str(peak)) >= PLANT_LIMIT_MM else "control")
            print("Mantle wrist (0.53 m target, 0.50 m ledge) 124.1 mm, excluding first 116.9 mm")
            print("Corner nearest face 235.2 mm, eight samples over 30 mm, seven ray misses")
            print("Synthetic boundary example only")
            lines, failed = check(*example())
        else:
            lines, failed = check_cases(paired_cases(*args.files))
    except (OSError, ValueError, InvalidOperation, RecursionError) as exc:
        parser.error(str(exc))
    print(*lines, "Numerical preflight only. No M7 qualification.", sep="\n")
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
