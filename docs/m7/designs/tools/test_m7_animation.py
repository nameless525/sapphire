"""Synthetic cross-stage qualification controls. These fixtures have no release standing."""
from contextlib import redirect_stdout, redirect_stderr
from hashlib import sha256
from io import StringIO
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_animation as route
    from .test_m7_animation_quality import sample
    from .test_m7_life import packets
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_animation as route
    from test_m7_animation_quality import sample
    from test_m7_life import packets


def archive(folder, records, marks=None):
    """Create synthetic witnesses independently from the panel digest exporter."""
    for row in records:
        stage = row["stage"]
        if marks is not None:
            row["components"]["S120"]["panels"] = {
                s: dict(setup_sha256=marks[s]["setup_sha256"],
                        marks_sha256=route.base.form_digest({s: marks[s]}))
                for s in ("QS" if stage == "S" else "H")}
        if stage == "H":
            row["rehearsal_digest"] = route.base.form_digest(records[0])
        (folder / f"Animation{stage}.sha256").write_text(route.base.form_digest(row))


def example(folder):
    def blob(label):
        payload = label.encode("ascii")
        digest = sha256(payload).hexdigest()
        (folder / digest).write_bytes(payload)
        return digest

    plan = route.plan_template()
    plan["dimensions"]["beat1"] = "111110"
    plan["protocol_sha256"] = blob("fixture only")
    (folder / "AnimationPlan.sha256").write_text(route.base.form_digest(plan))
    waves = packets(folder)
    records = []
    for campaign, study in waves:
        stage = campaign["stage"]
        row = route.template(stage, plan)
        if stage == "S":
            row.update(sealed_utc="2000-12-31T00:00:00Z", approved_utc="2001-02-15T00:00:00Z")
        else:
            row.update(sealed_utc="2001-02-28T00:00:00Z", approved_utc="2001-06-01T00:00:00Z",
                       h_start_utc="2001-02-16T00:00:00Z",
                       l36_utc="2001-02-26T00:00:00Z")
        row.update(candidate_sha256=campaign["candidate_sha256"],
                   campaign_lock_sha256=campaign["campaign_lock_sha256"],
                   campaign_digest=route.base.form_digest(campaign), life_digest=route.base.form_digest(study),
                   supplemental_sha256=blob(stage+"extra"), supplemental_passed=True)
        for key, component in row["components"].items():
            component.update(candidate_sha256=campaign["candidate_sha256"],
                             decision_sha256=blob(stage+key), passed=True)
        for key, case in row["primaries"].items():
            case.update(beats=10, severe_open=0, trace_sha256=blob(stage+key), quality=sample(key))
            for unit in case["ballots"]:
                case["ballots"][unit] = {f"{i:016x}": "44444" + ("-" if unit == "beat1" else "5")
                                          for i in range(1, 6)}
        records.append(row)
    archive(folder, records, panels(waves)[1])
    return plan, waves, records


def panels(waves):
    setup, marks = route.acting.example()
    for campaign, _ in waves:
        stage = campaign["stage"]
        setup[stage]["build"] = marks[stage]["build"] = campaign["candidate_sha256"]
        # An excluded prior viewer may legitimately review the primary route.
        setup[stage]["prior_viewers"].append("0000000000000001")
    for stage, digest in route.acting.seal(setup).items():
        marks[stage]["setup_sha256"] = digest
    return setup, marks


class AnimationChecks(unittest.TestCase):
    def test_devices_and_review_units(self):
        plan = route.plan_template()
        row = route.template("S", plan)
        self.assertEqual(row["schema"], "S125.v2")
        self.assertEqual(set(row["components"]["S120"]["panels"]), {"Q", "S"})
        self.assertEqual(set(route.template("H", plan)["components"]["S120"]["panels"]), {"H"})
        primaries = row["primaries"]
        self.assertEqual(len(primaries), 240)
        first, second, *_ = primaries.values()
        self.assertIsNot(first["quality"], second["quality"])
        first["ballots"]["full"] = {}
        self.assertIsNone(second["ballots"]["full"])
        plan["devices"]["desk"] = "DL/Linux"
        self.assertEqual(len(route.template("H", plan)["primaries"]), 264)
        for name in list(plan["devices"]):
            if name != "desk":
                with self.subTest(name=name), self.assertRaises(ValueError):
                    route.validate_plan(dict(plan, devices={k:v for k,v in plan["devices"].items() if k != name}))
        for bad in ("000000", "11111", 111111, None):
            with self.assertRaises(ValueError):
                route.validate_plan(dict(plan, dimensions=dict(plan["dimensions"], beat1=bad)))

    def test_one_miss_allowed_per_dimension_never_pool_units(self):
        voters = {f"{i:016x}": "44444-" for i in range(1, 6)}
        def issues():
            checks = route.base.Review()
            route.ballots(checks, dict(beat1=voters), dict(beat1="111110"), "test")
            return checks.issues
        voters["0000000000000001"] = "34444-"
        self.assertFalse(issues())
        voters["0000000000000002"] = "34445-"
        self.assertEqual(len(issues()), 1)
        voters["0000000000000001"] = "344441"
        with self.assertRaisesRegex(ValueError, "applicability"):
            issues()
        voters.pop("0000000000000001")
        with self.assertRaisesRegex(ValueError, "five reviewers"):
            issues()

    def test_scoring_matches_direct_counts_for_every_applicability_mask(self):
        for bits in range(1, 64):
            mask = f"{bits:06b}"
            for offset in range(6):
                # Rotate zero through five misses independently across the six columns.
                votes = {f"{v+1:016x}": "".join(
                    "-" if bit == "0" else "12312"[v] if v < (i + offset) % 6 else "45454"[v]
                    for i, bit in enumerate(mask)) for v in range(5)}
                expected = [f"test beat1 dimension {i+1} below 4/5"
                            for i, bit in enumerate(mask)
                            if bit == "1" and sum(row[i] in "45" for row in votes.values()) < 4]
                checks = route.base.Review()
                route.ballots(checks, dict(beat1=votes), dict(beat1=mask), "test")
                self.assertEqual(checks.issues, expected, (mask, offset))

    def test_passing_scores_still_require_valid_reviewers_and_applicability(self):
        votes = {f"{i:016x}": "45-54-" for i in range(1, 5)}
        valid = "0123456789abcdef"
        for viewer, marks in (("0"*16, "45-54-"), (valid.upper(), "45-54-"), (valid[:-1], "45-54-"),
                              (valid, "45-54-\n"), (valid, "45--4-"), (valid, "45-545"),
                              (valid, "46-54-"), (valid, "40-54-"), (valid, 445544)):
            with self.subTest(viewer=viewer, marks=marks), self.assertRaises(ValueError):
                route.ballots(route.base.Review(), dict(beat1={**votes, viewer: marks}),
                              dict(beat1="110110"), "test")

    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.folder = self.root / "artifacts"
        self.folder.mkdir()

    def test_last_primary_ballot_cannot_reuse_any_s120_viewer(self):
        plan, waves, records = example(self.folder)
        setup, marks = panels(waves)
        def check():
            archive(self.folder, records, marks)
            return route.review(plan, waves, records, self.folder, acting_setup=setup, acting_marks=marks)

        shared = "abababababababab"
        votes = list(records[1]["primaries"].values())[-1]["ballots"]["beat10"]
        votes[shared] = votes.pop("0000000000000005")
        good = check()
        self.assertEqual((good["status"], good["s120_s125_primary_ids"], good["s120_viewers"]),
                         ("human_review_required", "disjoint", 480))
        for stage in ("Q", "S", "H"):
            ballot = marks[stage]["cells"][route.acting.CELLS[-1]][-1]
            before = ballot["viewer"]
            ballot["viewer"] = shared
            try:
                self.assertFalse(route.acting.check(setup, marks)[1])
                report = check()
                self.assertEqual(report["s120_s125_primary_ids"], "overlap")
                self.assertEqual((report["status"], len(report["issues"])), ("targets_unmet", 1))
                self.assertNotIn(shared, json.dumps(report))
                self.assertNotEqual(good["s120_stage_digests"][stage]["marks_sha256"],
                                    report["s120_stage_digests"][stage]["marks_sha256"])
            finally:
                ballot["viewer"] = before
        # A failed inference remains a failure with disjoint identities.
        marks["H"]["cells"][route.acting.CELLS[-1]][-1]["sample"] = 54001
        report = check()
        self.assertEqual(report["s120_s125_primary_ids"], "disjoint")
        self.assertEqual(report["status"], "targets_unmet")
        self.assertIn("S120", report["issues"][0])

    def test_s120_candidate_order_and_sealed_clocks(self):
        plan, waves, records = example(self.folder)
        setup, marks = panels(waves)
        def check():
            return route.review(plan, waves, records, self.folder, acting_setup=setup, acting_marks=marks)
        with self.assertRaisesRegex(ValueError, "both S120"):
            route.review(plan, waves, records, self.folder, acting_marks=marks)
        setup["H"]["build"] = marks["H"]["build"] = setup["S"]["build"]
        with self.assertRaisesRegex(ValueError, "setup seal"):
            check()
        marks["H"]["setup_sha256"] = route.acting.seal(setup)["H"]
        with self.assertRaisesRegex(ValueError, "differs from candidate"):
            check()
        setup, marks = panels(waves)
        cut = setup["S"]["cells"][route.acting.CELLS[-1]]
        cut["window"] = [48000, 53999]
        with self.assertRaisesRegex(ValueError, "timing"):
            check()
        cut["window"] = [48000, 54000]
        marks["S"]["cells"][route.acting.CELLS[0]][0]["sample"] = 96000
        with self.assertRaisesRegex(ValueError, "invalid sample"):
            check()
        del setup["Q"]
        with self.assertRaisesRegex(ValueError, "setup stages"):
            check()

    def test_s120_passing_substitutions_break_the_witnessed_chain(self):
        plan, waves, records = example(self.folder)
        cell = route.acting.CELLS[-1]
        def check():
            return route.review(plan, waves, records, self.folder, acting_setup=setup, acting_marks=marks)

        for stage in "QSH":
            for field in ("viewer", "sample", "post_ballot", "rubric", "window", "prior_viewers"):
                with self.subTest(stage=stage, field=field):
                    setup, marks = panels(waves)
                    ballot = marks[stage]["cells"][cell][-1]
                    if field == "viewer":
                        ballot[field] = "1234567890abcdef"
                    elif field == "sample":
                        ballot[field] += 1
                    elif field == "post_ballot":
                        ballot[field]["listener"] = False
                    elif field == "rubric":
                        setup[stage]["cells"][cell][field] += "-revised"
                    elif field == "window":
                        for name in route.acting.CELLS[-2:]:
                            setup[stage]["cells"][name][field][1] -= 1
                    else:
                        setup[stage][field].append("1234567890abcdef")
                    marks[stage]["setup_sha256"] = route.acting.seal(setup)[stage]
                    self.assertFalse(route.acting.check(setup, marks)[1])
                    expected = "H" if stage == "H" else "S"
                    part = "marks_sha256" if field in ballot else "setup_sha256"
                    with self.assertRaisesRegex(ValueError, f"{expected} S120 panel digests.*{stage} {part}"):
                        check()

        # Replacing even an independently witnessed rehearsal invalidates the original final.
        setup, marks = panels(waves)
        marks["Q"]["cells"][cell][-1]["sample"] += 1
        archive(self.folder, records[:1], marks)
        with self.assertRaisesRegex(ValueError, "H mismatched rehearsal_digest"):
            check()

    def test_s120_panels_require_exact_fields_and_matching_receipts(self):
        plan, waves, records = example(self.folder)
        setup, marks = panels(waves)
        def check():
            return route.review(plan, waves, records, self.folder, acting_setup=setup, acting_marks=marks)
        component = records[0]["components"]["S120"]
        bound = component.pop("panels")
        with self.assertRaisesRegex(ValueError, "missing fields panels"):
            check()
        for invalid in (None, {"S": bound["S"]}, dict(bound, H=bound["S"]),
                        dict(bound, Q=dict(bound["Q"], extra=0)), dict(bound, S=bound["Q"]),
                        dict(bound, S={"marks_sha256": bound["S"]["marks_sha256"]})):
            component["panels"] = invalid
            with self.assertRaisesRegex(ValueError, "S120 panel digests"):
                check()
        component["panels"] = bound
        marks["H"]["cells"][route.acting.CELLS[-1]][-1]["sample"] += 1
        records[1]["components"]["S120"]["panels"]["H"] = route.acting.panel_digests(marks)["H"]
        with self.assertRaisesRegex(ValueError, "AnimationH.sha256 form digest mismatch"):
            check()

    def test_legacy_records_remain_unbound_even_with_matching_panel_files(self):
        plan, waves, records = example(self.folder)
        setup, marks = panels(waves)
        for row in records:
            row["schema"] = "S125.v1"
            del row["components"]["S120"]["panels"]
            for primary in row["primaries"].values():
                del primary["quality"]
        archive(self.folder, records)
        for options, ids in (({}, "not_checked"), (dict(acting_setup=setup, acting_marks=marks), "disjoint")):
            report = route.review(plan, waves, records, self.folder, **options)
            self.assertEqual((report["qualification"], report["status"], report["s120_binding"]),
                             ("unverified", "diagnostic_only", "unbound"))
            self.assertEqual(report["s120_s125_primary_ids"], ids)
        records[1]["schema"] = "S125.v2"
        with self.assertRaisesRegex(ValueError, "H mismatched schema"):
            route.review(plan, waves, records, self.folder)

    def test_witnessed_quality_claims_still_need_both_arms_and_device_policy(self):
        plan, waves, records = example(self.folder)
        setup, marks = panels(waves)
        for row in records:
            key = "ML-Android/tall/revised/degraded/third"
            window = row["primaries"][key]["quality"]["windows"]["mounted"]
            for field, bad, message in (("selected", window["preferred"], "resident"),
                                        ("policy", "Focal", "policy")):
                with self.subTest(stage=row["stage"], field=field):
                    before = window[field]
                    window[field] = bad
                    archive(self.folder, records)
                    with self.assertRaisesRegex(ValueError, row["stage"] + "/" + key + ".*" + message):
                        route.review(plan, waves, records, self.folder, acting_setup=setup, acting_marks=marks)
                    window[field] = before

    def test_shared_inputs_cannot_reuse_complete_evidence_or_witnesses(self):
        plan, waves, records = example(self.folder)
        setup, marks = panels(waves)
        s, h = records
        keys = [f"deck/standard/revised/{arm}/first" for arm in ("normal", "degraded")]
        trace = h["primaries"][keys[0]]["trace_sha256"]
        witness = sha256((marks["S"]["setup_sha256"] + "\r\n").encode()).hexdigest()
        for row, digest in ((h, trace), (s, trace), (h, plan["protocol_sha256"]),
                            (h, s["components"]["S120"]["decision_sha256"]),
                            (h, route.base.form_digest(s)), (h, witness)):
            with self.subTest(stage=row["stage"], digest=digest):
                old = row["primaries"][keys[0]]["quality"]["inputs_sha256"]
                for key in keys:
                    row["primaries"][key]["quality"]["inputs_sha256"] = digest
                archive(self.folder, records, marks)
                with self.assertRaisesRegex(ValueError, row["stage"] + "/deck/.*as shared inputs"):
                    route.review(plan, waves, records, self.folder, acting_setup=setup, acting_marks=marks)
                for key in keys:
                    row["primaries"][key]["quality"]["inputs_sha256"] = old

    def test_same_input_bytes_bind_axes_and_menus_across_stages(self):
        plan, waves, records = example(self.folder)
        setup, marks = panels(waves)
        final = records[1]["primaries"]

        def check():
            archive(self.folder, records, marks)
            return route.review(plan, waves, records, self.folder, acting_setup=setup, acting_marks=marks)

        def pair(camera):
            return [final[f"deck/standard/revised/{arm}/{camera}"]["quality"]
                    for arm in ("normal", "degraded")]

        first, third = pair("first"), pair("third")
        first[0]["windows"]["recovery"].update(end=425, presented=65)
        self.assertEqual(check()["issues"], [])  # Different display counts are legal.
        for a, b in zip(first, third):
            a["inputs_sha256"], b["inputs_sha256"] = b["inputs_sha256"], a["inputs_sha256"]
        with self.assertRaisesRegex(ValueError, "pairing axes"):
            check()
        for a, b in zip(first, third):
            a["inputs_sha256"], b["inputs_sha256"] = b["inputs_sha256"], a["inputs_sha256"]
            a["windows"]["between"]["resident"] = "other"
        with self.assertRaisesRegex(ValueError, "alternative menus"):
            check()
        for a in first:
            a["inputs_sha256"] = sha256(b"new input fixture").hexdigest()
        self.assertEqual(check()["issues"], [])

    def test_chronology_bindings_components_and_unique_evidence(self):
        plan, waves, records = example(self.folder)
        setup, marks = panels(waves)
        s, h = records
        def run():
            return route.review(plan, waves, records, self.folder, acting_setup=setup, acting_marks=marks)
        with self.assertRaisesRegex(ValueError, "complete"):
            route.review(plan, waves[:1], records[:1], self.folder)
        for w, r in ((None, records), (waves, None), (waves, [s, None])):
            with self.assertRaises(ValueError):
                route.review(plan, w, r, self.folder)
        with self.assertRaisesRegex(ValueError, "artifacts"):
            route.review(plan, waves, records, None)
        primary = next(iter(s["primaries"].values()))
        second = list(s["primaries"].values())[1]
        for obj, key, bad, reason in (
                (s, "schema", "S125.v3", "schema"),
                (h, "schema", "S125.v1", "schema"),
                (s["components"]["S120"], "decision_sha256", marks["Q"]["setup_sha256"], "completed form"),
                (s, "approved_utc", "2001-01-10T00:00:00Z", "approval order"),
                (s, "sealed_utc", "2001-01-01T00:00:00Z", "seal"),
                (h, "h_start_utc", s["approved_utc"], "H must start"),
                (h, "h_start_utc", h["sealed_utc"], "H must start"),
                (h, "l36_utc", h["sealed_utc"], "H must start"),
                (h, "rehearsal_digest", h["life_digest"], "rehearsal_digest"),
                (h, "campaign_digest", s["campaign_digest"], "campaign_digest"),
                (s, "life_digest", h["life_digest"], "life_digest"),
                (s, "candidate_sha256", h["candidate_sha256"], "candidate_sha256"),
                (s, "plan_digest", h["life_digest"], "plan_digest"),
                (s, "components", dict(list(s["components"].items())[1:]), "missing fields"),
                (s, "primaries", dict(list(s["primaries"].items())[1:]), "missing fields"),
                (primary, "trace_sha256", second["trace_sha256"], "duplicates"),
                (primary, "beats", True, "invalid beats"),
                (s, "supplemental_passed", 1, "boolean"),
                (s["components"]["S120"], "passed", None, "boolean"),
                (h["components"]["S123"], "passed", "false", "boolean"),
                (h["components"]["S118"], "stage", "Q", "stage"),
                (h["components"]["S120"], "decision_sha256", s["components"]["S120"]["decision_sha256"], "duplicates")):
            with self.subTest(key=key, reason=reason):
                old = obj[key]
                obj[key] = bad
                try:
                    with self.assertRaisesRegex(ValueError, reason):
                        run()
                finally:
                    obj[key] = old
        (self.folder / primary["trace_sha256"]).write_bytes(b"wrong bytes")
        with self.assertRaisesRegex(ValueError, "artifact SHA-256 mismatch"):
            run()

    def test_retained_cell_follows_the_seal_of_its_own_candidate(self):
        plan, waves, records = example(self.folder)
        setup, marks = panels(waves)
        (rehearsal, study), (final, final_study) = waves
        s, h = records

        def blob(data):
            digest = sha256(data).hexdigest()
            (self.folder / digest).write_bytes(data)
            return digest

        def run():
            # Renew the digests that bind the changed forms, as the witness would.
            study["campaign_digest"] = final["rehearsal_digest"] = route.base.form_digest(rehearsal)
            final_study.update(campaign_digest=route.base.form_digest(final),
                               life_rehearsal_digest=route.base.form_digest(study))
            for row, (campaign, life) in zip(records, waves):
                row.update(campaign_digest=route.base.form_digest(campaign), life_digest=route.base.form_digest(life))
                for label, form in ((row["stage"], campaign), ("Life" + row["stage"], life)):
                    (self.folder / (label + ".sha256")).write_text(route.base.form_digest(form))
            archive(self.folder, records, marks)
            return route.review(plan, waves, records, self.folder, acting_setup=setup, acting_marks=marks)

        self.assertEqual(run()["status"], "human_review_required")
        # The first H cell starts on 1 March. Seal the latest candidate only after that start.
        earlier = blob(b"first H candidate")
        cell = final["runs"][0]
        self.assertEqual(cell["intervals"][0]["start_utc"], "2001-03-01T00:00:00Z")
        early = [r for r in final["runs"] + final_study["runs"]
                 if r["intervals"][0]["start_utc"] <= "2001-03-01T12:00:00Z"]
        kept = dict(candidate_sha256=earlier, impact_sha256=blob(b"H impact report"), reruns=0)
        sample = blob(b"H rerun sample")
        for form in (final, final_study):
            cells = {route.life.cell_name(r): dict(kept) for r in form["runs"] if r in early}
            form["repairs"] = dict(sample_sha256=sample, cells=cells)
        h.update(sealed_utc="2001-03-01T12:00:00Z", prior_seals={earlier: "2001-02-28T00:00:00Z"})
        self.assertEqual(run()["status"], "human_review_required")
        # Without the prior seal, or without the retained entry, the same play is refused.
        prior = h.pop("prior_seals")
        with self.assertRaisesRegex(ValueError, "misses the candidate"):
            run()
        h["prior_seals"] = prior
        repairs = final.pop("repairs")
        with self.assertRaisesRegex(ValueError, "seal"):
            run()
        final["repairs"] = repairs
        entry = repairs["cells"]["adventurer/mundane"]
        entry["impact_sha256"] = None
        self.assertIn("without an impact report", " ".join(run()["issues"]))
        entry["impact_sha256"] = kept["impact_sha256"]
        for value, reason in (({}, "earlier candidates only"), ([], "earlier candidates only"),
                              ({**prior, h["candidate_sha256"]: prior[earlier]}, "earlier candidates only"),
                              ({earlier: h["sealed_utc"]}, "precede"),
                              ({earlier: "2001-03-01T00:00:00Z"}, "approval order"),
                              ({earlier: h["l36_utc"]}, "H must start")):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, reason):
                h["prior_seals"] = value
                run()
        h["prior_seals"] = prior
        # S125 evidence stays on the latest candidate.
        h["components"]["S123"]["candidate_sha256"] = earlier
        with self.assertRaisesRegex(ValueError, "wrong receiving build"):
            run()

    def test_cli_joint_success_and_failure(self):
        plan, waves, records = example(self.folder)
        forms = {"AnimationPlan": plan}
        for stage, (campaign, study), row in zip("SH", waves, records):
            forms.update({stage:campaign, "Life"+stage:study, "Animation"+stage:row})
        for label, data in forms.items():
            (self.root / (label+".json")).write_text(json.dumps(data))
        def cli(*args):
            out = StringIO()
            with redirect_stdout(out), redirect_stderr(StringIO()):
                rc = route.main(["--check", str(self.root), *args])
            return rc, json.loads(out.getvalue())
        with self.assertRaises(SystemExit) as error:
            cli("--plan", "unused.json")
        self.assertEqual(error.exception.code, 2)

        # Never prefetch the second ballot matrix or reread the first for H chronology.
        read, retain = route.base.read, route.base.Review.retain_form
        def observe_read(path):
            if path.stem in ("AnimationS", "AnimationH"):
                events.append(("read", path.stem))
            return read(path)

        def observe_retain(checks, label, record):
            retain(checks, label, record)
            if label in ("AnimationS", "AnimationH"):
                events.append(("digest", label))

        setup, marks = panels(waves)
        options = ("--acting-setup", str(self.root / "setup.json"),
                   "--acting-marks", str(self.root / "marks.json"))
        for incomplete in ((), options[:2]):
            with self.assertRaises(SystemExit) as error:
                cli(*incomplete)
            self.assertEqual(error.exception.code, 2)
        for stages, args in (("QS", ("--through", "S")), ("QSH", ())):
            for path, source in ((options[1], setup), (options[3], marks)):
                Path(path).write_text(json.dumps({s: source[s] for s in stages}))
            events = []
            with patch.object(route, "_primary", wraps=route._primary) as blank, \
                    patch.object(route.base, "read", observe_read), \
                    patch.object(route.base.Review, "retain_form", observe_retain):
                code, data = cli(*options, *args)
                self.assertEqual(blank.call_count, 1)
            self.assertEqual(events, [(action, "Animation"+s) for s in stages[1:]
                                      for action in ("read", "digest")])
            n = 240 if args else 480
            self.assertEqual((code, data["issues"]), (0, []))
            self.assertEqual((data["primaries"], data["ballots"]), (n, n * 55))
            # In addition to the joint S108 archive, require one protocol,
            # all primary traces and nine distinct decisions per stage.
            count = len(stages) - 1
            shared = route.life.review(waves[:count], self.folder)["checked_artifacts"]
            self.assertEqual(data["checked_artifacts"], shared + 1 + n + 9 * count)
            self.assertEqual((data["qualification"], data["status"], data["s120_binding"]),
                             ("unverified", "human_review_required", "bound"))
            self.assertEqual((code, data["s120_s125_primary_ids"], data["s120_viewers"]),
                             (0, "disjoint", 160 * len(stages)))
            self.assertEqual(set(data["s120_stage_digests"]), set(stages))
            self.assertEqual(data["s120_stage_digests"]["S"]["setup_sha256"], marks["S"]["setup_sha256"])
        marks["H"]["cells"][route.acting.CELLS[0]][-1]["viewer"] = "0000000000000002"
        Path(options[3]).write_text(json.dumps(marks))
        with self.assertRaises(SystemExit) as error:
            cli(*options)
        self.assertEqual(error.exception.code, 2)  # Changed acting ballots under the old witness.
        archive(self.folder, records, marks)
        final = records[-1]
        (self.root / "AnimationH.json").write_text(json.dumps(final))
        code, data = cli(*options)
        self.assertEqual((code, data["s120_s125_primary_ids"]), (1, "overlap"))
        final["components"]["S123"]["passed"] = False
        first = next(iter(final["primaries"].values()))
        first.update(severe_open=1, beats=9)
        (self.root / "AnimationH.json").write_text(json.dumps(final))
        with self.assertRaises(SystemExit) as error:
            cli(*options)
        self.assertEqual(error.exception.code, 2)  # Stale archived digest.
        (self.folder / "AnimationH.sha256").write_text(route.base.form_digest(final))
        code, data = cli(*options)
        self.assertEqual((code, len(data["issues"])), (1, 4))


if __name__ == "__main__":
    unittest.main()
