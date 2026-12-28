#!/usr/bin/env python3
"""Check the additional S108 life studies and the original campaign as one packet.

Use --template S or H for an unfilled schedule. See m7-life-trials.md for the
witness and custody requirements. Success submits a packet for human review.
Both arms accept the "repairs" object of m7_campaign.py. Name a life cell
study/replicate. The joint check also limits the ratings below 3 in a stage.
"""
import argparse
from datetime import timedelta
from hashlib import sha256
import json
from pathlib import Path
import re
import sys

if __package__:
    from . import m7_campaign as base
else:
    if __name__ == "__main__" and sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_campaign as base


# Freeze device and policy as well as elapsed play. H repeats the same settings.
STUDIES = (
    ("native", 2, "mundane", "ML", "Android"),
    ("month", 15, "selective", "DL", "Linux"),
    ("resident", 6, "widespread", "MH", "iOS"),
    ("neighborhood", 12, "mundane", "DH", "Windows"),
    ("upbringing", 20, "selective", "ML", "iOS"),
    ("absence", 6, "widespread", "DL", "macOS"),
    ("wilderness", 6, "mundane", "MH", "Android"),
    ("town", 100, "selective", "DH", "Linux"),
    ("fantasy", 12, "mundane", "DL", "Windows"),
    ("continuity", 300, "widespread", "ML", "Android"),
)
FLAGS = ("observed", "voluntary_return", "recall_match", "continuity")
FIXED = ("study", "replicate", "magic", "tier", "os")
ASSIGNMENT_AND_FLAGS = frozenset(FIXED + FLAGS)


def template(stage):
    if stage not in ("S", "H"):
        raise ValueError("stage must be S or H")
    out = dict(schema="S108.life.v1", stage=stage, source="pending", campaign_digest=None, runs=[])
    if stage == "H":
        out["life_rehearsal_digest"] = None
    for study, hours, magic, tier, os in STUDIES:
        for rep in range(1, 2 if stage == "S" else 3):
            row = dict(study=study, replicate=rep, magic=magic, tier=tier, os=os,
                       run_id=None, participant_id=None, play_log_sha256=None, comparison_sha256=None,
                       recall_sha256=None, recall_utc=None, connection_sha256=None, incident_sha256=None,
                       breaches=None, mandatory_grind_minutes=None, **dict.fromkeys(FLAGS))
            if study == "month":
                row["consecutive_dates"] = None
            if study == "absence":
                row["years_away"] = None
            row["intervals"] = [dict(hour=h, start_utc=None, end_utc=None, active_seconds=None,
                                     cold_restores=None, fun=None, agency=None)
                                for h in range(min(25, hours), hours + 1, 25)]
            out["runs"].append(row)
    return out


def paired(actual, pattern, path):
    if type(actual) is not list or len(actual) != len(pattern):
        raise ValueError(f"{path} expected {len(pattern)} rows")
    for i, (row, expected) in enumerate(zip(actual, pattern)):
        at = f"{path}[{i}]"
        base.fields(row, expected, at)
        yield row, expected, at


def inspect(checks, form):
    if type(form) is not dict:
        raise ValueError("life form must be an object")
    stage, source = form.get("stage"), form.get("source")
    blank = template(stage)
    label = "Life" + stage
    if "repairs" in form:
        blank["repairs"] = None
    base.fields(form, blank, label)
    if form["schema"] != blank["schema"] or source != "human":
        raise ValueError("expected a complete human S108.life.v1 record")
    for key in ("campaign_digest", "life_rehearsal_digest"):
        if key in form:
            value = form[key]
            if type(value) is not str or not re.fullmatch("[0-9a-f]{64}", value) or not int(value, 16):
                raise ValueError(f"{label}.{key} needs a nonzero SHA-256 digest")
            checks.reserve_form(value)
    checks.record_repairs(form, label, stage, {cell_name(r) for r in blank["runs"]}, source)
    logged = 0
    for row, expected, at in paired(form["runs"], blank["runs"], label):
        for name in FIXED:
            if type(row[name]) is not type(expected[name]) or row[name] != expected[name]:
                raise ValueError(f"{at} incorrect assignment for {name}")
        for key in FLAGS:
            if type(row[key]) is not bool:
                raise ValueError(f"{at}.{key} requires true or false")
            checks.require(row[key], at, key + " failed")
        fields = {k: v for k, v in row.items() if k not in ASSIGNMENT_AND_FLAGS}
        recall = checks.validate(fields, at, source)["recall_utc"]
        for key, minimum in (("consecutive_dates", 30), ("years_away", 10)):
            if key in row:
                checks.require(row[key] >= minimum, at, f"insufficient {key}")
        last = None
        previous = 0
        rows = row["intervals"]
        for period, ref, path in paired(rows, expected["intervals"], at + ".intervals"):
            hour = ref["hour"]
            if type(period["hour"]) is not int or hour != period["hour"]:
                raise ValueError(f"{path} wrong checkpoint")
            last = checks.checkpoint(period, path, source, stage, previous, last)
            logged += period["active_seconds"]
            previous = hour
        if len(rows) > 1:
            mid = len(rows) // 2
            for half, start in ((rows[:mid], 0), (rows[mid:], rows[mid-1]["hour"])):
                checks.require(any(r["cold_restores"] > 0 for r in half), at,
                               f"missing cold restore in hours {start}–{half[-1]['hour']}")
        checks.rate(label, at, rows, lambda good, total: 4 * good >= 3 * total, "below target")
        checks.check_recall(stage, at, last, recall)
    checks.retain_form(label, form)
    return dict(stage=stage, source=source, run_slots=len(form["runs"]), logged_active_seconds=logged,
                low_ratings=checks.ratings[label][0], ratings=checks.ratings[label][1])


def cell_name(row):
    """Name a run the way a repairs object does."""
    return f"{row['route']}/{row['magic']}" if "route" in row else f"{row['study']}/{row['replicate']}"


def run_candidates(checks, campaign, life):
    """Pair every run of both arms with the candidate it was played on."""
    latest, stage = campaign["candidate_sha256"], campaign["stage"]
    return [(row, checks.candidate(form, cell_name(row), latest))
            for form, rows in ((stage, campaign["runs"]), ("Life" + stage, life["runs"])) for row in rows]


def joint_rules(checks, stage, campaign, life):
    """Rules that need both arms: one latest candidate, one sample, one limit on low ratings."""
    latest = campaign["candidate_sha256"]
    checks.match_candidates("Life" + stage, latest)
    samples = {form["repairs"]["sample_sha256"] for form in (campaign, life) if "repairs" in form}
    if len(samples) > 1:
        raise ValueError(f"{stage} arms name different rerun samples")
    checks.require(any(played == latest for _, played in run_candidates(checks, campaign, life)),
                   stage, "no run on the latest candidate")
    low, total = map(sum, zip(checks.ratings[stage], checks.ratings["Life" + stage]))
    checks.require(100 * low <= base.LOW_PERCENT * total, stage,
                   f"{low} of {total} ratings below 3 exceed {base.LOW_PERCENT}%")


def inspect_waves(checks, waves):
    """Register both arms before rehashing their shared evidence archive once."""
    if (not isinstance(waves, (list, tuple)) or len(waves) not in (1, 2)
            or any(not isinstance(pair, (list, tuple)) or len(pair) != 2
                   or any(type(form) is not dict for form in pair) for pair in waves)):
        raise ValueError("supply S, or S followed by H")
    lock = None
    campaigns, studies = [], []
    for stage, (campaign, life) in zip(("S", "H"), waves):
        if (campaign.get("stage"), life.get("stage"), campaign.get("source")) != (stage, stage, "human"):
            raise ValueError(f"requires both human forms for {stage} in order")
        campaigns.append(checks.inspect(campaign))
        studies.append(inspect(checks, life))
        checks.require(life["campaign_digest"] == checks.forms[stage], stage, "campaign digest mismatch")
        joint_rules(checks, stage, campaign, life)
        if stage == "S":
            lock = campaign["campaign_lock_sha256"]
        else:
            checks.require(campaign["campaign_lock_sha256"] == lock, stage, "campaign lock changed")
            checks.require(campaign["rehearsal_digest"] == checks.forms["S"], stage, "different S rehearsal")
            checks.require(life["life_rehearsal_digest"] == checks.forms["LifeS"], stage, "different LifeS")
    return campaigns, studies


def review(waves, artifacts):
    if artifacts is None:
        raise ValueError("joint review requires an artifacts directory")
    checks = base.Review()
    campaigns, studies = inspect_waves(checks, waves)
    checks.rehash(artifacts)
    return dict(status="targets_unmet" if checks.issues else "human_review_required",
                qualification="unverified", issues=checks.issues, matched_forms=list(checks.forms),
                campaign_stages=campaigns, life_stages=studies,
                checked_artifacts=len(checks.blobs), limits=base.LIMITS)


# Optional offline S123 control. Keep the seed, activity logs and expected
# fragments out of the two S108 worksheets and the qualification decision.
BLOCK = 5 * 3600
DRAW = 300
MICROS = 10**6
UNIT = timedelta(microseconds=1)


def assignment(row):
    if "route" in row:
        return "campaign", row["route"], row["magic"], row["tier"], row["os"], 1
    return "life", row["study"], row["magic"], row["tier"], row["os"], row["replicate"]


def motion_plan(stage, seed):
    """Pre-enrollment reference draw, keyed by assignment so replacements inherit it."""
    if type(seed) is not bytes or len(seed) != 32:
        raise ValueError("expected a 32-byte sealed seed")
    choices = BLOCK - DRAW + 1
    limit = (1 << 64) // choices * choices
    result = {}
    for row in base.template(stage)["runs"] + template(stage)["runs"]:
        hours = row["intervals"][-1]["hour"]
        if hours < 100:
            continue
        key = assignment(row)
        offsets = []
        for block in range(1, hours // 5 + 1):
            attempt = 0
            while True:
                body = base.canonical_form(["S123.v1", stage, *key, block, attempt])
                value = int.from_bytes(sha256(seed + body).digest()[:8], "big")
                if value < limit:
                    offsets.append(value % choices)
                    break
                attempt += 1
        result[key] = tuple(offsets)
    return result


def _fragments(intervals, offsets, spans):
    """Intersect ordered active spans with draws once. Intervals already checked by S108."""
    origin = base.timestamp(intervals[0]["start_utc"], "run start")
    periods = iter(intervals)
    draws = ((block * BLOCK + offset) * MICROS for block, offset in enumerate(offsets))
    start = next(draws)
    block = 1
    active = previous = target = 0
    fragments = []
    for span in spans:
        if (type(span) not in (list, tuple) or len(span) != 2
                or any(type(value) is not int for value in span)):
            raise ValueError("expected a pair of integer microseconds")
        left, right = span
        if active == target:
            period = next(periods, None)
            if period is None:
                raise ValueError("extra activity after final checkpoint")
            if left != (base.timestamp(period["start_utc"], "start") - origin) // UNIT:
                raise ValueError("first active span must start at checkpoint start")
            end = (base.timestamp(period["end_utc"], "end") - origin) // UNIT
            target += period["active_seconds"] * MICROS
            active_spans = 0
        elif left == previous:
            raise ValueError("use maximal uninterrupted active spans")
        after = active + right - left
        if not previous <= left < right <= end or after > target:
            raise ValueError("overlap, invalid span or activity outside checkpoint")
        if after == target and right != end:
            raise ValueError("last active span must end at checkpoint end")
        # A credited return needs resumed play. Allow a return at the
        # opening and another after each break, including unsampled ones.
        # A break by itself establishes neither a save nor a restore.
        active_spans += 1
        if after == target and period["cold_restores"] > active_spans:
            raise ValueError("more verified cold restores than active spans in checkpoint")
        while start is not None and start < after:
            stop = start + DRAW * MICROS
            # Keep both sides of every break, even inside a single draw.
            fragments.append((block, left + max(0, start - active), left + min(after, stop) - active))
            if stop > after:
                break
            start = next(draws, None)
            block += 1
        active, previous = after, right
    if active != intervals[-1]["hour"] * 3600 * MICROS or start is not None:
        raise ValueError("incomplete active timeline")
    return tuple(fragments)


def motion_fragments(waves, seed, timelines):
    """Expected private S123 fragments per run. This does not check witnesses or footage.

    Supply the completed S pair, optionally followed by H. Key timelines by the
    long runs' opaque IDs. Each ordered pair is one maximal half-open span
    of active play in wall microseconds since that run's first start_utc. Output
    triples are (one-based block, wall start, wall end) using that same clock.
    """
    checks = base.Review()
    inspect_waves(checks, waves)
    if checks.issues:
        raise ValueError("S108 targets unmet")
    runs = {}
    for campaign, life in waves:
        plan = motion_plan(campaign["stage"], seed)
        for row in campaign["runs"] + life["runs"]:
            key = assignment(row)
            if key in plan:
                runs[row["run_id"]] = row["intervals"], plan[key]
    if type(timelines) is not dict or timelines.keys() != runs.keys():
        raise ValueError("expected exactly one timeline per long run")
    if any(type(rows) not in (list, tuple) for rows in timelines.values()):
        raise ValueError("expected ordered active spans")
    return {key: _fragments(intervals, offsets, timelines[key])
            for key, (intervals, offsets) in runs.items()}


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    actions = p.add_mutually_exclusive_group(required=True)
    actions.add_argument("--template", choices=("S", "H"))
    actions.add_argument("--digest", type=Path)
    actions.add_argument("--check", type=Path)
    for name in ("campaign", "artifacts", "rehearsal", "life-rehearsal"):
        p.add_argument("--" + name, type=Path)
    a = p.parse_args(argv)
    if not a.check and any((a.campaign, a.artifacts, a.rehearsal, a.life_rehearsal)):
        p.error("evidence options require --check")
    if a.template:
        print(json.dumps(template(a.template), indent=2))
        return 0
    try:
        if a.digest:
            form = base.read(a.digest)
            checks = base.Review()
            inspect(checks, form)
            print(checks.forms["Life" + form["stage"]])
            return 0
        if not a.campaign or not a.artifacts or bool(a.rehearsal) != bool(a.life_rehearsal):
            p.error("require campaign and artifacts, plus both rehearsal forms for H")
        waves = [(base.read(a.campaign), base.read(a.check))]
        if a.rehearsal:
            waves.insert(0, (base.read(a.rehearsal), base.read(a.life_rehearsal)))
        report = review(waves, a.artifacts)
        print(json.dumps(report, indent=2))
        return int(bool(report["issues"]))
    except (ValueError, RecursionError, OSError) as exc:
        p.error(str(exc))


if __name__ == "__main__":
    sys.exit(main())
