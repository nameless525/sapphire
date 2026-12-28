#!/usr/bin/env python3
"""Offline S22 rotation diagnostic (M7 Capacity §1.2 and Acceptance §1).

python3 -ISB designs/tools/m7_latency.py --smoke
python3 -ISB designs/tools/m7_latency.py --example schedule > schedule.json
python3 -ISB designs/tools/m7_latency.py --example probes > probes.jsonl
python3 -ISB designs/tools/m7_latency.py schedule.json probes.jsonl
python3 -ISB designs/tools/m7_latency.py schedule.json probes.jsonl --against ref.json ref.jsonl

Freeze one JSON schedule per steady run, device, condition, generation and arm.
Use --example for matching files. Supply run and matched block IDs, source
synthetic or device, and arm candidate, reference or unlatched.
Modes are DT60-QFT120, DT60-native60, DT120-QFT360, DT120-native120,
MH60-120, ML30-60 and ML30-120. Keep other modes and transitions separate.
Register slot_count and phase_zero_ns, the nominal time of scheduled slot 0
at a common fixed-control phase. Use unsigned integer ns on a calibrated clock.
Register cycle_slots covering the full repeating schedule across both arms,
including all deterministic patterns. The minimum with 60 Hz control is
fps / gcd(fps,60) scheduled slots. Use the full common multiple if longer.

For each isolated above-threshold step in plan supply [bin, sign, onset_slot].
Slot j covers [j/fps, (j+1)/fps) seconds from phase_zero_ns. Set bins to
the number of equal subdivisions of each slot. Randomize within bins.
Give every (bin, sign, onset_slot mod cycle_slots) the same positive
probe count. Use physical onset throughout.
With --against, compare candidate to reference or unlatched within one block.
Match the ordered plan and all schedule fields except run, arm and absolute
clock origin. Report differences of arm percentiles, without pooling.

Supply one ordered JSONL projection from a verified raw trace. The header
repeats run, source, mode, arm, block, phase_zero_ns and cycle_slots.
Its slot_feedback array comes from the full presentation trace with
[cutoff_ns, outcome] per scheduled slot in order, including skips. Include
the cutoff before the first eligible slot. Use null for missing feedback.
Each probe has zero-based id, direction (-1 or 1), onset_ns and result.
Use "no-response" only for a witnessed failure under the registered
observation rule. Use "missing" for unknown evidence. Otherwise result
has the following fields.

  published_ns, raw_seq     publication of the onset report
  prior                     [cutoff_ns, prefix_seq] immediately before eligibility
  slots                     [cutoff_ns, prefix_seq, outcome] for every scheduled
                            opportunity from first eligible to actual sampled
  latest_ns                 publication of final selected report
  patch_ns, submit_ns       final late patch (null if unlatched), final submit
  scan_ns, photon_ns        scan start, first changed center photon
  uncertainty_ns            symmetric error bound on photon minus onset

Prefix sequences identify the last included report. A null prior sequence
means the coherent prefix is empty. Use one reason per skipped opportunity
(repeat, acquire-failed or miss). Use null for an unsampled prefix there
unless a tie requires a witness. The final slot is latched, fallback or
unlatched (control arm only). Equal display timestamps require coherent
sequence inclusion. Fixed control is exclusive and belongs to a separate
test. Exclude deliberately unused VBlanks.
End with {"end":N,"dropped":0,"sha256":"..."} over header and probes, each
encoded as sorted-key compact ASCII JSON plus LF. Keep original raw seals.

Exit 0 reports a diagnostic, 2 rejects invalid input. All percentiles use
nearest rank over probes (one vote per step, no bin reweighting). Phase
summaries are descriptive. Only whole-run response uses the inclusive
limits. Legacy schedules with only bins and [bin, sign] plans and the old
header without block, cycle_slots and slot_feedback remain descriptive, as
do unbalanced plans. Limits and frequencies use exact [numerator, denominator].
The slots field counts opportunities on probe paths. fallback_frequency is
the legacy name for probe_fallback_frequency (responding probes).
slot_fallback_frequency uses every scheduled slot, including skips.
Timing bounds propagate measurement error only. A no-response diagnostic
is a failure even with missing evidence elsewhere. Qualification remains
open. Independently verify provenance, clock alignment, the true schedule
period, pairing, phase randomization, calibration at bin edges, cutoff ties,
display feedback, trial adequacy, paired confidence bounds and non-regression.
"""
import argparse
from collections import Counter
from fractions import Fraction
from hashlib import sha256
import json
from math import gcd
from pathlib import Path


# Scheduled fps, provisional allowance in microseconds.
MODES = {
    "DT60-QFT120": (60, 10920), "DT60-native60": (60, 14870),
    "DT120-QFT360": (120, 5890), "DT120-native120": (120, 8560),
    "MH60-120": (60, 14410), "ML30-60": (30, 22500), "ML30-120": (30, 13250),
}
IDENTITY = "run source mode arm"
SKIPPED = ("repeat", "acquire-failed", "miss")
TIMES = "published_ns latest_ns submit_ns scan_ns photon_ns"
SECOND = 1_000_000_000


def _encode(row):
    return json.dumps(row, sort_keys=True, separators=(",", ":")) + "\n"


def _unique(pairs):
    row = {}
    for k, v in pairs:
        if k in row:
            raise ValueError(f"duplicate key {k!r}")
        row[k] = v
    return row


def _fields(row, names):
    if not isinstance(row, dict) or row.keys() != set(names.split()):
        raise ValueError(f"expected exactly {names}")
    return row


def _uint(n):
    if type(n) is not int or not 0 <= n < 2**64:
        raise ValueError("expected unsigned 64-bit integer")
    return n


def _sign(n):
    if type(n) is not int or n not in (-1, 1):
        raise ValueError("expected signed direction -1 or 1")
    return n


def _array(row, size):
    if not isinstance(row, list) or len(row) != size:
        raise ValueError(f"expected array of length {size}")
    return row


def _control_cycle(fps):
    return fps // gcd(fps, 60)


def _schedule(text):
    s = json.loads(text, object_pairs_hook=_unique)
    joint = isinstance(s, dict) and "cycle_slots" in s
    extra = " block phase_zero_ns cycle_slots slot_count" if joint else ""
    _fields(s, IDENTITY + " bins plan" + extra)
    plan, bins = s["plan"], _uint(s["bins"])
    for key in (("run", "block") if joint else ("run",)):
        label = s[key]
        if (not isinstance(label, str) or not label or not label.isascii()
                or not label.isprintable() or label.strip() != label):
            raise ValueError(f"expected a printable ASCII {key} ID without outer spaces")
    if s["source"] not in ("synthetic", "device") or s["arm"] not in ("candidate", "reference", "unlatched"):
        raise ValueError("unknown source or arm")
    if not isinstance(s["mode"], str) or s["mode"] not in MODES:
        raise ValueError("expected a registered steady mode")
    if not isinstance(plan, list) or not 2 <= bins <= len(plan):
        raise ValueError("expected at least two phase bins and a plan covering them")
    if joint:
        _uint(s["phase_zero_ns"])
        cycle = _uint(s["cycle_slots"])
        if not cycle or cycle % _control_cycle(MODES[s["mode"]][0]):
            raise ValueError("cycle_slots must cover the full display/control cycle")
        slots = _uint(s["slot_count"])
    counts, cells = Counter(), Counter()
    for entry in plan:
        phase, sign = _array(entry, 3 if joint else 2)[:2]
        counts[_uint(phase), _sign(sign)] += 1
        if joint:
            if _uint(entry[2]) >= slots:
                raise ValueError("onset slot outside the registered schedule")
            cells[phase, sign, entry[2] % cycle] += 1
    if {p for p, d in counts} != set(range(bins)) or {d for p, d in counts} != {-1, 1}:
        raise ValueError("plan must cover every bin and both directions")
    coverage = [{"negative": counts[i, -1], "positive": counts[i, 1]} for i in range(bins)]
    balanced = False
    if joint:
        balanced = len(cells) == 2 * bins * cycle and len(set(cells.values())) == 1
        for group in coverage:
            group["residues"] = {}
        for (phase, sign, residue), count in sorted(cells.items()):
            row = coverage[phase]["residues"].setdefault(str(residue), dict(negative=0, positive=0))
            row["negative" if sign < 0 else "positive"] = count
    return s, coverage, balanced


def _responses(arm):
    return ("unlatched",) if arm == "unlatched" else ("latched", "fallback")


def _feedback(schedule, rows):
    """Reconcile with every scheduled opportunity, including those between probes."""
    allowed = SKIPPED + _responses(schedule["arm"])
    index, counts = {}, Counter()
    previous = -1
    for j, item in enumerate(_array(rows, schedule["slot_count"])):
        if item is None:
            counts["missing"] += 1
            continue
        cutoff, kind = _array(item, 2)
        if _uint(cutoff) <= previous or kind not in allowed:
            raise ValueError(f"invalid feedback for scheduled slot {j}")
        index[cutoff] = j
        counts[kind] += 1
        previous = cutoff
    return index, counts


def _measure(r, onset, arm, last_cut, counts):
    _fields(r, TIMES + " raw_seq prior slots patch_ns uncertainty_ns")
    published, latest, submit, scan, photon = (_uint(r[k]) for k in TIMES.split())
    raw = _uint(r["raw_seq"])
    prior, prefix = _array(r["prior"], 2)
    prefix = -1 if prefix is None else _uint(prefix)
    last_time, last_seq = last_cut
    if not (last_time <= _uint(prior) <= published and last_seq <= prefix < raw and onset <= published):
        raise ValueError("invalid report or preceding cutoff")
    if prior == last_time and prefix != last_seq:
        raise ValueError("inconsistent prefix at the shared cutoff")
    slots = r["slots"]
    if not isinstance(slots, list) or not slots:
        raise ValueError("expected eligible through sampled opportunities")
    cutoff = cutoff_with_prefix = prior
    earliest, latest_allowed = published, published
    for i, slot in enumerate(slots):
        t, seq, kind = _array(slot, 3)
        if not (cutoff < _uint(t) and published <= t):
            raise ValueError("out-of-order or ineligible cutoff")
        if seq is None:
            if t == published or kind not in SKIPPED:
                raise ValueError("missing coherent sequence witness")
        else:
            if _uint(seq) < max(raw, prefix):
                raise ValueError("stale sampled prefix")
            # The final selected report was already available at the first
            # cutoff carrying that sequence, even on a repeated frame.
            if seq != prefix:
                earliest, latest_allowed = max(published, cutoff_with_prefix), t
            prefix = seq
            cutoff_with_prefix = t
        if i < len(slots) - 1 and kind not in SKIPPED:
            raise ValueError("expected skipped opportunity")
        cutoff = t
        if not isinstance(kind, str):
            raise ValueError("invalid slot outcome")
        counts[kind] += 1
    if kind not in _responses(arm):
        raise ValueError("expected responding slot for this arm")
    if not earliest <= latest <= latest_allowed or (prefix == raw and latest != published):
        raise ValueError("invalid publication for latest selected sample")
    if kind == "latched":
        if not cutoff <= _uint(r["patch_ns"]) <= submit:
            raise ValueError("patch outside sample-to-submit interval")
    elif r["patch_ns"] is not None:
        raise ValueError("unexpected late patch on ordinary frame")
    if not cutoff <= submit <= scan <= photon:
        raise ValueError("inverted display timestamps")
    counts["tie_excluded"] += int(prior == published)
    counts["tie_included"] += int(slots[0][0] == published)
    return photon, (cutoff, prefix), photon - latest, _uint(r["uncertainty_ns"])


def _join_feedback(result, feedback, index):
    # The preceding cutoff fixes where the consecutive probe interval starts.
    prior = index.get(result["prior"][0])
    if prior is None:
        raise ValueError("preceding cutoff absent from slot feedback")
    for j, (cutoff, _, kind) in enumerate(result["slots"], prior + 1):
        if j >= len(feedback) or feedback[j] != [cutoff, kind]:
            raise ValueError("probe path differs from consecutive scheduled slots")


def _summary(values, ids):
    ranked = sorted(values)
    summary = {key: ranked[(q * len(ranked) - 1) // 1000]
               for key, q in (("p50", 500), ("p95", 950), ("p99", 990), ("p99_9", 999))}
    summary.update(max=ranked[-1], worst_id=ids[values.index(ranked[-1])])
    return summary


def _compare(values, errors, fps, allowance):
    low = sorted(max(0, v - e) for v, e in zip(values, errors))
    high = sorted(v + e for v, e in zip(values, errors))
    checks = {}
    for q in (50, 95):
        cap = Fraction(SECOND * q, 100 * fps) + allowance * 1000
        i = (q * len(values) - 1) // 100
        status = "within" if high[i] <= cap else "outside" if low[i] > cap else "uncertain"
        checks[f"p{q}"] = dict(limit_ns=[cap.numerator, cap.denominator],
                               bounds_ns=[low[i], high[i]], comparison=status)
    return checks


def analyze(schedule_text, lines):
    schedule, coverage, balanced = _schedule(schedule_text)
    fps, allowance = MODES[schedule["mode"]]
    stream, digest = iter(lines), sha256()
    joint = "cycle_slots" in schedule
    names = IDENTITY + (" block" if joint else "")
    identity = {k: schedule[k] for k in names.split()}
    failures, missing = [], []

    def read(fields, *, terminal=False):
        line = next(stream, None)
        if line is None:
            raise ValueError("truncated capture")
        row = _fields(json.loads(line, object_pairs_hook=_unique), fields)
        if not terminal:
            digest.update(_encode(row).encode("ascii"))
        return row

    header = read(names + " phase_zero_ns" + (" cycle_slots slot_feedback" if joint else ""))
    if any(header[k] != v for k, v in identity.items()):
        raise ValueError("capture identity differs from schedule")
    origin = _uint(header["phase_zero_ns"])
    slot_counts = Counter()
    if joint:
        if origin != schedule["phase_zero_ns"] or _uint(header["cycle_slots"]) != schedule["cycle_slots"]:
            raise ValueError("capture origin or cycle differs from independent schedule")
        index, slot_counts = _feedback(schedule, header["slot_feedback"])
    counts = Counter()
    delays, ages, errors = [], [], []
    by_phase = [[] for _ in coverage]
    previous, last_cut = -1, (-1, -1)
    try:
        for i, expected in enumerate(schedule["plan"]):
            row = read("id direction onset_ns result")
            onset = _uint(row["onset_ns"])
            slot, remainder = divmod((onset - origin) * fps, SECOND)
            phase = remainder * schedule["bins"] // SECOND
            observed = [phase, _sign(row["direction"])]
            if joint:
                observed.append(slot)
            if _uint(row["id"]) != i or observed != expected:
                raise ValueError("probe id, phase, direction or onset slot differs from schedule")
            if onset <= previous:
                raise ValueError("overlapping or reordered physical probes")
            result = row["result"]
            if result in ("no-response", "missing"):
                (failures if result == "no-response" else missing).append(i)
                previous = onset
                continue
            previous, last_cut, age, error = _measure(result, onset, header["arm"], last_cut, counts)
            if joint and not slot_counts["missing"]:
                _join_feedback(result, header["slot_feedback"], index)
            by_phase[phase].append(i)
            delays.append(previous - onset)
            ages.append(age)
            errors.append(error)
        end = read("end dropped sha256", terminal=True)
        if _uint(end["end"]) != len(schedule["plan"]) or end["sha256"] != digest.hexdigest():
            raise ValueError("terminal count or digest mismatch")
        dropped = _uint(end["dropped"])
        if next(stream, None) is not None:
            raise ValueError("unexpected data after terminal")
    except (ValueError, RecursionError) as exc:
        raise ValueError(f"{header['run']} at probe {i}, witnessed no-response ids {failures}: {exc}") from exc

    ties = dict(included=counts.pop("tie_included", 0), excluded=counts.pop("tie_excluded", 0))
    report = dict(**identity, qualification="unverified", scheduled_fps=fps, allowance_us=allowance,
                  cycle_slots=schedule.get("cycle_slots"), joint_phase_balanced=balanced,
                  scheduled_slots=schedule.get("slot_count"), slot_outcomes=dict(slot_counts) if joint else None,
                  probes=len(schedule["plan"]), phase_bins=coverage, no_response_ids=failures,
                  missing_ids=missing, dropped=dropped, responses=len(delays), slots=dict(counts), ties=ties,
                  schedule_sha256=sha256(_encode(schedule).encode("ascii")).hexdigest(),
                  probes_sha256=digest.hexdigest(), response_ns=None, selected_age_ns=None,
                  comparisons=None, fallback_frequency=None, probe_fallback_frequency=None,
                  slot_fallback_frequency=None)
    if joint and not slot_counts["missing"] and not dropped:
        report["slot_fallback_frequency"] = [slot_counts["fallback"], schedule["slot_count"]]
    if failures or missing or dropped or slot_counts["missing"]:
        report["diagnostic"] = "no-response" if failures else "incomplete"
        return report
    for group, ids in zip(coverage, by_phase):
        group["response_ns"] = _summary([delays[i] for i in ids], ids)
    ids = range(len(delays))
    report.update(response_ns=_summary(delays, ids), selected_age_ns=_summary(ages, ids),
                  probe_fallback_frequency=[counts["fallback"], len(delays)], diagnostic="unverified")
    report["fallback_frequency"] = report["probe_fallback_frequency"]
    if balanced:
        checks = _compare(delays, errors, fps, allowance)
        states = {check["comparison"] for check in checks.values()}
        report.update(comparisons=checks,
                      diagnostic=next(s for s in ("outside", "uncertain", "within") if s in states))
    return report


def compare(candidate, control):
    """Match two independent schedule/stream tuples before comparing their diagnostics."""
    a, b = analyze(*candidate), analyze(*control)
    if a["arm"] != "candidate" or b["arm"] not in ("reference", "unlatched"):
        raise ValueError("expected candidate against reference or unlatched")

    def design(capture):
        schedule = json.loads(capture[0])
        return {k: v for k, v in schedule.items() if k not in ("run", "arm", "phase_zero_ns")}

    if not a["cycle_slots"] or design(candidate) != design(control):
        raise ValueError("arms require matching registered schedules")
    delta = None
    if a["comparisons"] and b["comparisons"]:
        delta = {q: a["response_ns"][q] - b["response_ns"][q] for q in ("p50", "p95")}
    return dict(qualification="unverified", candidate=a, control=b, candidate_minus_control_ns=delta)


def example():
    identity = dict(source="synthetic", mode="ML30-60", run="example", arm="candidate",
                    block="demo", phase_zero_ns=0)
    steps = [[1, -1], [3, 1], [2, -1], [0, 1], [3, -1], [1, 1], [0, -1], [2, 1]]
    plan = [[phase, sign, 6 * (i + 1)] for i, (phase, sign) in enumerate(steps)]
    feedback = [[(j * SECOND + 15) // 30, "latched"] for j in range(54)]
    feedback[13][1], feedback[14][1] = "repeat", "fallback"
    rows = [dict(**identity, cycle_slots=1, slot_feedback=feedback)]
    for i, (phase, sign, slot) in enumerate(plan):
        base = slot * SECOND // 30
        onset = base + (2 * phase + 1) * SECOND // 240
        slots = [[base + 33_333_333, 100 * i + 2, "latched"]]
        if i == 1:
            slots[0][2] = "repeat"
            slots.append([base + 66_666_667, 100 * i + 3, "fallback"])
        cutoff = slots[-1][0]
        result = dict(raw_seq=100 * i + 1, published_ns=onset + 250_000, prior=[base, 100 * i],
                      slots=slots, latest_ns=cutoff - 100_000,
                      patch_ns=None if i == 1 else cutoff + 10_000, submit_ns=cutoff + 50_000,
                      scan_ns=cutoff + 500_000, photon_ns=cutoff + 8_833_333, uncertainty_ns=10_000)
        rows.append(dict(id=i, direction=sign, onset_ns=onset, result=result))
    body = "".join(map(_encode, rows))
    end = dict(end=len(plan), dropped=0, sha256=sha256(body.encode("ascii")).hexdigest())
    schedule = dict(**identity, bins=4, plan=plan, cycle_slots=1, slot_count=len(feedback))
    return _encode(schedule), body + _encode(end)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    options = parser.add_mutually_exclusive_group()
    options.add_argument("--smoke", action="store_true", help="reduce the synthetic example")
    options.add_argument("--example", choices=("schedule", "probes"))
    options.add_argument("--against", nargs=2, type=Path, metavar=("SCHEDULE", "PROBES"),
                         help="compare to a matched reference or unlatched control")
    parser.add_argument("schedule", type=Path, nargs="?")
    parser.add_argument("probes", type=Path, nargs="?")
    args = parser.parse_args()
    try:
        if args.smoke or args.example:
            if args.schedule or args.probes:
                parser.error("example and smoke modes take no input paths")
            schedule, probes = example()
            if args.example:
                print(schedule if args.example == "schedule" else probes, end="")
                return
            result = analyze(schedule, probes.splitlines())
        else:
            if not args.schedule or not args.probes:
                parser.error("supply schedule.json and probes.jsonl")
            with args.probes.open(encoding="utf-8") as stream:
                capture = (args.schedule.read_text(encoding="utf-8"), stream)
                if args.against:
                    schedule, probes = args.against
                    with probes.open(encoding="utf-8") as other:
                        result = compare(capture, (schedule.read_text(encoding="utf-8"), other))
                else:
                    result = analyze(*capture)
    except (OSError, ValueError, RecursionError) as exc:
        parser.error(str(exc))
    print(json.dumps(result, sort_keys=True, indent=2))


if __name__ == "__main__":
    main()
