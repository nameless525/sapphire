#!/usr/bin/env python3
"""Cross-check S125 against sealed device, review and S108 records. No release credit.

S125.v2 requires --acting-setup and --acting-marks through the requested stage.
Use m7_acting.py --digests to fill components.S120.panels before signing.
Use a shared registry of stable pseudonyms and the candidate manifest SHA-256
as each S/H build ID. S125.v1 records remain readable for diagnostics only.
If an S108 arm keeps cells from earlier candidates, add "prior_seals" to that
stage's record. It maps each earlier candidate manifest SHA-256 to its seal time.
"""
import argparse
from functools import lru_cache
from itertools import product
import json
from pathlib import Path
import re
import sys

if __package__:
    from . import m7_acting as acting, m7_animation_quality as quality, m7_campaign as base, m7_life as life
else:
    if __name__ == "__main__" and sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_acting as acting
    import m7_animation_quality as quality
    import m7_campaign as base
    import m7_life as life


PAIRS = tuple(t + "/" + os for t in ("DH", "DL", "MH", "ML") for os in
              (("Windows", "macOS", "Linux") if t.startswith("D") else ("iOS", "Android")))
CASES = tuple("/".join(parts) for parts in product(
    ("short", "standard", "tall"), ("original", "revised"),
    ("normal", "degraded"), ("first", "third")))
UNITS = ("full",) + tuple(f"beat{i}" for i in range(1, 11))
COMPONENTS = tuple(f"S{i}" for i in range(117, 125))
SCHEMA = "S125.v2"
LEGACY_SCHEMA = "S125.v1"
PANEL_STAGES = {"S": ("Q", "S"), "H": ("H",)}


def plan_template():
    return dict(schema="S125.plan.v1", protocol_sha256=None,
                devices={("deck" if pair == "DL/Linux" else pair.replace("/", "-")): pair
                         for pair in PAIRS},
                dimensions=dict.fromkeys(UNITS, "111111"))


def validate_plan(plan):
    base.fields(plan, plan_template(), "plan")
    devices = plan["devices"]
    if (plan["schema"] != "S125.plan.v1" or type(devices) is not dict
            or devices.get("deck") != "DL/Linux"
            or any(type(key) is not str or not re.fullmatch(r"[a-zA-Z0-9_-]+", key) or pair not in PAIRS
                   for key, pair in devices.items())
            or set(devices.values()) != set(PAIRS)):
        raise ValueError("require all ten physical tier/OS pairs including Linux DL deck")
    masks = plan["dimensions"]
    base.fields(masks, dict.fromkeys(UNITS), "dimensions")
    if masks["full"] != "111111" or any(type(m) is not str or not re.fullmatch("[01]{6}", m)
                                        or "1" not in m for m in masks.values()):
        raise ValueError("invalid review dimensions")


def _primary_keys(plan):
    return (f"{device}/{case}" for device in plan["devices"] for case in CASES)


def _primary(schema=SCHEMA):
    row = dict(trace_sha256=None, beats=None, severe_open=None, ballots=dict.fromkeys(UNITS))
    if schema == SCHEMA:
        row["quality"] = quality.template()
    return row


def _stage(stage, plan_digest, primaries, schema=SCHEMA):
    if stage not in ("S", "H") or schema not in (SCHEMA, LEGACY_SCHEMA):
        raise ValueError("expected an S or H record with S125.v2 or S125.v1 schema")
    components = {sid: dict(stage=stage, candidate_sha256=None, decision_sha256=None, passed=None)
                  for sid in COMPONENTS}
    if schema == SCHEMA:
        components["S120"]["panels"] = {s: dict(setup_sha256=None, marks_sha256=None)
                                        for s in PANEL_STAGES[stage]}
    return dict(schema=schema, stage=stage, plan_digest=plan_digest,
                candidate_sha256=None, campaign_lock_sha256=None, campaign_digest=None,
                life_digest=None, sealed_utc=None, approved_utc=None,
                **(dict(h_start_utc=None, l36_utc=None, rehearsal_digest=None) if stage == "H" else {}),
                components=components,
                supplemental_sha256=None, supplemental_passed=None, primaries=primaries)


def template(stage, plan):
    validate_plan(plan)
    return _stage(stage, base.form_digest(plan), {key: _primary() for key in _primary_keys(plan)})


def _seals(checks, record, stage, build):
    """Seal time per candidate. Everything except retained S108 runs uses the latest one."""
    latest = base.timestamp(record["sealed_utc"], stage)
    seals = {build: latest}
    if "prior_seals" in record:
        prior = record["prior_seals"]
        if type(prior) is not dict or not prior or build in prior:
            raise ValueError(f"{stage}.prior_seals requires the earlier candidates only")
        for candidate, value in prior.items():
            path = f"{stage}.prior_seals"
            checks.identity("candidate_sha256", candidate, path)
            seals[candidate] = base.timestamp(value, path)
            if seals[candidate] >= latest:
                raise ValueError(f"{path} must precede the latest seal")
    return seals


@lru_cache(maxsize=64)
def _passing_set(mask):
    """Cache only the exact passing 6-char strings for this mask (at most 64)."""
    return frozenset("".join(p) for p in product(*(("4", "5") if bit == "1" else ("-",) for bit in mask)))


@lru_cache(maxsize=64)
def _passing_marks(mask):
    """Cache only the applicability patterns, never reviewer identities or scores."""
    return re.compile("".join("[45]" if bit == "1" else "-" for bit in mask)).fullmatch


def ballots(checks, units, masks, path, excluded=frozenset()):
    if type(units) is not dict or units.keys() != masks.keys():
        base.fields(units, masks, path)
    overlaps = 0
    valid_viewer = acting.valid_viewer
    has_excluded = bool(excluded)
    for unit, mask in masks.items():
        votes = units[unit]
        if type(votes) is not dict or len(votes) != 5:
            raise ValueError(f"{path}/{unit} requires five reviewers")
        passing = _passing_set(mask)
        misses = None
        for viewer, marks in votes.items():
            if not valid_viewer(viewer) or type(marks) is not str or len(marks) != 6:
                raise ValueError(f"{path}/{unit} invalid ballot")
            if has_excluded and viewer in excluded:
                overlaps += 1
            if marks in passing:
                continue
            if misses is None:
                misses = [0] * 6
            for i, mark in enumerate(marks):
                if mark not in ("12345" if mask[i] == "1" else "-"):
                    raise ValueError(f"{path}/{unit} wrong scale or applicability")
                if mark in "123":
                    misses[i] += 1
        if misses is not None:
            for i, n in enumerate(misses):
                if n > 1:
                    checks.require(False, path, f"{unit} dimension {i+1} below 4/5")
    return overlaps


def _panel(checks, waves, through, setup, marks, load):
    """Score every S120 cell, including Q, before reading either route matrix."""
    if (setup is None) != (marks is None):
        raise ValueError("supply both S120 setup and marks")
    if setup is None:
        return frozenset(), {}
    # Load here so the CLI can release the forms before reading either
    # primary ballot matrix. The in-memory caller retains its own forms.
    setup, marks = load(setup), load(marks)
    _, failed = acting.check(setup, marks, through)
    checks.require(not failed, "S120", "acting panel below target")
    for campaign, _ in waves:
        stage = campaign["stage"]
        if setup[stage]["build"] != campaign["candidate_sha256"]:
            raise ValueError(f"{stage} S120 build differs from candidate")
    # Use actual ballots across every stage. Prior viewers are already
    # excluded by acting.check and can legitimately review the route.
    viewers = frozenset(row["viewer"] for report in marks.values()
                        for group in report["cells"].values() for row in group)
    return viewers, acting.panel_digests(marks)


def _bind_panels(checks, stage, panels, digests):
    if not digests:
        raise ValueError("S125.v2 requires both S120 setup and marks")
    label = f"{stage} S120 panel digests"
    base.fields(panels, dict.fromkeys(PANEL_STAGES[stage]), label)
    for panel in PANEL_STAGES[stage]:
        base.fields(panels[panel], digests[panel], f"{label} for {panel}")
        for field, digest in digests[panel].items():
            if panels[panel][field] != digest:
                raise ValueError(f"{label} mismatch for {panel} {field}")
            # Reject reuse of a canonical panel or its digest receipt as evidence.
            checks.reserve_form(digest)


def review(plan, waves, records, artifacts, through="H", *, acting_setup=None, acting_marks=None):
    return _review(plan, waves, records, artifacts, through, lambda record: record,
                   acting_setup, acting_marks)


def _review(plan, waves, records, artifacts, through, load_record, acting_setup=None, acting_marks=None,
            load_panel=lambda value: value):
    validate_plan(plan)
    stages = ("S",) if through == "S" else ("S", "H")
    if (through not in stages or not isinstance(waves, (list, tuple))
            or not isinstance(records, (list, tuple))
            or len(waves) != len(stages) or len(records) != len(stages)):
        raise ValueError("supply the complete requested stages in order")
    if artifacts is None:
        raise ValueError("animation review requires an artifacts directory")
    checks = base.Review()
    life.inspect_waves(checks, waves)
    excluded, panel_digests = _panel(checks, waves, through, acting_setup, acting_marks, load_panel)
    checks.retain_form("AnimationPlan", plan)
    checks.identity("protocol_sha256", plan["protocol_sha256"], "plan.protocol")
    # Both stages have the same keys and row schema. Only exports need independent blank ballots.
    primaries = dict.fromkeys(_primary_keys(plan))
    count = overlaps = 0
    stage_inputs = {}
    rehearsal_approval = None
    schema = None
    for stage, pair, source in zip(stages, waves, records):
        record = load_record(source)
        campaign, study = pair
        # Both stages must use the rehearsal schema. H inherits the exact
        # witnessed Q and S panels through the digest of AnimationS.
        if stage == "S":
            schema = record.get("schema") if type(record) is dict else None
            primary = _primary(schema)
        expected = _stage(stage, checks.forms["AnimationPlan"], primaries, schema)
        if schema == SCHEMA and "prior_seals" in record:
            expected["prior_seals"] = None
        base.fields(record, expected, stage)
        build = campaign["candidate_sha256"]
        bindings = dict(schema=schema, stage=stage, candidate_sha256=build,
                        campaign_lock_sha256=campaign["campaign_lock_sha256"],
                        plan_digest=checks.forms["AnimationPlan"], campaign_digest=checks.forms[stage],
                        life_digest=checks.forms["Life" + stage])
        if stage == "H":
            bindings["rehearsal_digest"] = checks.forms["AnimationS"]
        for key, value in bindings.items():
            if record[key] != value:
                raise ValueError(f"{stage} mismatched {key}")
        runs = life.run_candidates(checks, campaign, study)
        seals = _seals(checks, record, stage, build)
        approved = base.timestamp(record["approved_utc"], stage)
        if any(candidate not in seals for _, candidate in runs):
            raise ValueError(f"{stage}.prior_seals misses the candidate of a retained cell")
        # Each run follows the seal of the candidate it was played on.
        after_seal = all(seals[candidate] < base.timestamp(r["intervals"][0]["start_utc"], stage)
                         for r, candidate in runs)
        last = max(base.timestamp(r["recall_utc"], stage) for r, _ in runs)
        if not after_seal or not max(seals[build], last) < approved <= checks.now:
            raise ValueError(f"{stage} invalid seal, play, recall or approval order")
        if stage == "S":
            rehearsal_approval = approved
        else:
            start = base.timestamp(record["h_start_utc"], stage)
            completed = base.timestamp(record["l36_utc"], stage)
            if not rehearsal_approval < start < completed < min(seals.values()):
                raise ValueError("H must start after signed S approval and finish L36 before sealing")
        base.fields(record["components"], expected["components"], stage + " components")
        for sid, row in record["components"].items():
            base.fields(row, expected["components"][sid], sid)
            if sid == "S120" and schema == SCHEMA:
                _bind_panels(checks, stage, row["panels"], panel_digests)
            if row["stage"] != stage or row["candidate_sha256"] != build:
                raise ValueError(f"{sid} wrong receiving build or stage")
            checks.identity("decision_sha256", row["decision_sha256"], stage + "." + sid)
            if type(row["passed"]) is not bool:
                raise ValueError(f"{stage} {sid} decision requires a boolean")
            checks.require(row["passed"], stage, f"{sid} decision missing or failed")
        checks.identity("supplemental_sha256", record["supplemental_sha256"], stage + ".supplemental")
        if type(record["supplemental_passed"]) is not bool:
            raise ValueError(f"{stage} supplemental decision requires a boolean")
        checks.require(record["supplemental_passed"], stage, "supplemental review failed")
        base.fields(record["primaries"], expected["primaries"], stage + " primaries")
        for key, row in record["primaries"].items():
            path = stage + "/" + key
            base.fields(row, primary, path)
            checks.identity("trace_sha256", row["trace_sha256"], path)
            for field, target in (("beats", 10), ("severe_open", 0)):
                if type(row[field]) is not int or row[field] < 0:
                    raise ValueError(f"{path} invalid {field}")
                checks.require(row[field] == target, path, field + " target missed")
            overlaps += ballots(checks, row["ballots"], plan["dimensions"], path, excluded)
        if schema == SCHEMA:
            stage_inputs[stage] = quality.validate(record["primaries"], stage, plan["devices"])
        checks.retain_form("Animation" + stage, record)
        count += len(record["primaries"])
        # Release the CLI's ballot matrix before decoding the next stage or rehashing evidence.
        del row, record
    quality.check_inputs(stage_inputs, checks)
    del stage_inputs
    checks.rehash(artifacts)
    checks.require(not overlaps, "S120", "first-exposure viewers reused in S125 primary ballots")
    separation = "not_checked" if not excluded else "overlap" if overlaps else "disjoint"
    status = "human_review_required" if schema == SCHEMA else "diagnostic_only"
    return dict(qualification="unverified", status="targets_unmet" if checks.issues else status,
                issues=checks.issues, stages=stages, primaries=count, ballots=count * len(UNITS) * 5,
                s120_binding="bound" if schema == SCHEMA else "unbound",
                s120_s125_primary_ids=separation, s120_viewers=len(excluded),
                s120_stage_digests=panel_digests,
                checked_artifacts=len(checks.blobs))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    actions = parser.add_mutually_exclusive_group(required=True)
    actions.add_argument("--template", choices=("plan", "S", "H"))
    actions.add_argument("--check", type=Path, metavar="PACKET")
    actions.add_argument("--digest", type=Path)
    parser.add_argument("--plan", type=Path, help="locked device plan for stage templates")
    parser.add_argument("--through", choices=("S", "H"), default="H")
    parser.add_argument("--acting-setup", type=Path, help="S120 stage setup through the same stage")
    parser.add_argument("--acting-marks", type=Path, help="matching S120 judgments")
    args = parser.parse_args(argv)
    if args.plan and args.template not in ("S", "H"):
        parser.error("--plan requires --template S or H")
    if args.through == "S" and not args.check:
        parser.error("--through S requires --check")
    if args.acting_setup or args.acting_marks:
        if not (args.check and args.acting_setup and args.acting_marks):
            parser.error("--acting-setup and --acting-marks require one another and --check")
    try:
        if args.digest:
            print(base.form_digest(base.read(args.digest)))
        elif args.template:
            plan = base.read(args.plan) if args.plan else plan_template()
            print(json.dumps(plan if args.template == "plan" else template(args.template, plan), indent=2))
        else:
            def read(label):
                return base.read(args.check / (label + ".json"))

            stages = ("S",) if args.through == "S" else ("S", "H")
            result = _review(read("AnimationPlan"), [(read(s), read("Life"+s)) for s in stages],
                             ["Animation"+s for s in stages], args.check / "artifacts", args.through, read,
                             args.acting_setup, args.acting_marks, base.read)
            print(json.dumps(result, indent=2))
            return int(bool(result["issues"]))
    except (ValueError, OSError, RecursionError, OverflowError) as exc:
        parser.error(str(exc))
    return 0


if __name__ == "__main__":
    sys.exit(main())
