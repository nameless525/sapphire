"""Synthetic S108 boundary tests. No campaign observations are stored here."""
from collections import Counter
from contextlib import redirect_stderr, redirect_stdout
from datetime import datetime, timedelta
from hashlib import sha256
from io import BytesIO, StringIO
from itertools import cycle
import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_campaign as campaign
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_campaign as campaign


def fixture(stage="S", directory=None):
    """Generate disposable data at the thresholds, explicitly labelled sample."""
    data = campaign.template(stage)
    data["source"] = "sample"

    def blob(key):
        payload = (stage + key).encode()
        digest = sha256(payload).hexdigest()
        if directory is not None:
            (directory / digest).write_bytes(payload)
        return digest

    data["candidate_sha256"] = blob("manifest")
    content = b"same frozen campaign release for both stages"
    data["campaign_lock_sha256"] = sha256(content).hexdigest()
    if directory is not None:
        (directory / data["campaign_lock_sha256"]).write_bytes(content)
    if stage == "H":
        s = fixture("S")
        s["source"] = "human"
        data["rehearsal_digest"] = campaign.form_digest(s)
    for i, row in enumerate(data["scripted"]):
        row.update(trace_sha256=blob(f"trace{i}"), breaches=0,
                   reference_seconds=360000, choices=[1]*20, missing_encounters=0, excluded_beats=1,
                   ambient_beats=25, ambient_stale_indices=[1, 2, 3, 4, 21],
                   consequential_beats=20, stale_consequential=0,
                   ending_a_sha256=blob(f"a{i}"), ending_b_sha256=blob(f"b{i}"))
    for i, run in enumerate(data["runs"]):
        run.update(run_id=sha256(f"{stage}r{i}".encode()).hexdigest()[:16],
                   participant_id=sha256(f"{stage}p{i}".encode()).hexdigest()[:16],
                   play_log_sha256=blob(f"play{i}"), recall_sha256=blob(f"recall{i}"),
                   recall_incidents=[blob(f"incident{i}-{j}") for j in range(3)],
                   ecology_change_sha256=blob(f"change{i}"), ecology_consequence_sha256=blob(f"consequence{i}"),
                   ecology_revisit_ok=True, ecology_livelihood_ok=True, ecology_cause_ok=True,
                   calendar_skips=1, npc_callbacks=3, longest_callback_delay_seconds=90000,
                   companion_arcs=1, generational_changes=1, capital_consequences=1,
                   unaided_navigation=3, blind_cultures=3, integrity_ok=True, ending_ok=True,
                   history_ok=True, quiet_interval_ok=True, career_change_ok=True, opportunity_loss_ok=True,
                   changed_return_ok=True, recalled_companion=True, recalled_world_change=True,
                   recalled_decision_cost=True)
        end = datetime(2001, 1 if stage == "S" else 3, 1) + timedelta(days=i)
        for j, (row, hours) in enumerate(zip(run["intervals"], (10, 15, 25, 25, 25))):
            start = end + timedelta(minutes=15 if j else 0)
            end += timedelta(hours=hours*3)
            row.update(start_utc=start.isoformat()+"Z", end_utc=end.isoformat()+"Z",
                       active_seconds=hours*3600, choices=[1]*(hours//5), fresh_activities=1, player_goals=1, pursuit_choices=1,
                       mandatory_grind_minutes=0, breaches=0, cold_restores=int(j in (0, 3)),
                       fun=3 if j == 1 else 4, agency=3 if j == 2 else 4)
        run["recall_utc"] = (end + timedelta(days=7 if i % 2 else 14)).isoformat()+"Z"
    return data


def decision_rows(*forms):
    # A consequence can follow the five-hour boundary. The last decision
    # still needs a later observable effect by active second 360,000.
    rows = []
    for form in forms:
        for run in form["scripted"] + form["runs"]:
            scripted = "trace_sha256" in run
            source = run["trace_sha256" if scripted else "play_log_sha256"]
            for block in range(20):
                t = (block+1) * 18000 * 10**6 - (block == 19)
                rows.append([source, f"{block+1:016x}", t, t+1,
                             None if scripted else block in (0, 2, 5, 10, 15)])
    return sorted(rows)


def lines(rows):
    return b"".join(json.dumps(row).encode() + b"\n" for row in rows)


class CampaignTests(unittest.TestCase):
    def setUp(self):
        self.data = fixture()
        # Exercise the human branch in memory. No result can grant qualification.
        self.data["source"] = "human"
        self.run0 = self.data["runs"][0]
        self.first = self.run0["intervals"][0]

    def unmet(self, text):
        report = campaign.review(self.data)
        self.assertEqual(report["status"], "targets_unmet")
        self.assertIn(text, " ".join(report["issues"]))
        self.assertEqual(report["qualification"], "unverified")

    def test_schedule_is_exact_balanced_and_unfilled(self):
        final = campaign.template("H")
        runs = final["runs"]
        self.assertEqual(len(runs), 24)
        self.assertEqual({(r["route"], r["magic"]) for r in runs}, {
            (r, m) for r in ("adventurer", "merchant", "scholar", "noble", "farmer", "monster", "explorer", "founder")
            for m in ("mundane", "selective", "widespread")})
        for tier in ("DH", "DL", "MH", "ML"):
            systems = Counter(r["os"] for r in runs if r["tier"] == tier)
            self.assertEqual(systems, {"Windows": 2, "macOS": 2, "Linux": 2} if tier[0] == "D"
                             else {"Android": 3, "iOS": 3})
        self.assertEqual(campaign.template("S")["runs"], [runs[i] for i in (0, 4, 7, 23)])
        self.assertEqual(campaign.template("S")["scripted"], final["scripted"])
        doc = (Path(__file__).resolve().parents[1] / "m7-campaign.md").read_text(encoding="utf-8")

        def labels(header):
            table = doc.split(header, 1)[1].split("\n\n", 1)[0]
            return [line.split("|")[1].strip(" `").lower() for line in table.splitlines()[2:]]

        platforms = {"DH": cycle(("Windows", "macOS", "Linux")),
                     "DL": cycle(("Windows", "macOS", "Linux")),
                     "MH": cycle(("iOS", "Android")), "ML": cycle(("Android", "iOS"))}
        schedule = []
        for i, route in enumerate(labels("| Path | Get started |")):
            for j, policy in enumerate(labels("| Policy | What the player encounters |")):
                tier = ("DH", "DL", "MH", "ML")[(i+j) % 4]
                schedule.append((route, policy, tier, next(platforms[tier])))
        for matrix in (runs, final["scripted"]):
            self.assertEqual([(r["route"], r["magic"], r["tier"], r["os"]) for r in matrix], schedule)
        report = campaign.review(final)
        self.assertGreater(len(report["missing"]), 1000)
        self.assertEqual(report["stages"][0]["logged_active_seconds"], 0)
        self.assertEqual(report["status"], "no_human_review_packet")

    def test_sample_and_human_are_never_qualification(self):
        final = fixture("H")
        report = campaign.review(final, self.data)
        self.assertEqual(report["status"], "no_human_review_packet")
        self.assertEqual(report["issues"], [])
        final["source"] = "human"
        final["runs"].reverse()
        report = campaign.review(final, self.data)
        self.assertEqual(report["status"], "artifacts_required")
        self.assertEqual(report["qualification"], "unverified")
        self.assertEqual([s["logged_active_seconds"] for s in report["stages"]], [400*3600, 2400*3600])
        self.assertNotIn("participant_id", json.dumps(report))
        self.assertTrue(report["compared_rehearsal"])
        self.assertIsNone(report["checked_artifacts"])
        self.assertIsNone(report["decision_audit"])

    def test_route_and_production_totals_derive_from_the_matrix(self):
        doc = (Path(__file__).resolve().parents[1] / "m7-campaign.md").read_text(encoding="utf-8")
        table = doc.split("| Path | Get started |", 1)[1].split("\n\n", 1)[0]
        entries = [line.split("|")[1:-1] for line in table.splitlines()[2:]]
        self.assertTrue(all(len(row) == 6 and all(v.strip() for v in row)
                            and row[-1].count("**or**") == 1 for row in entries))
        situations = sum(len(row)-1 for row in entries)
        closures = 2 * len(entries)
        self.assertEqual((situations, closures), (40, 16))
        self.assertIn(f"{situations*3} route and policy checks per stage", doc)
        self.assertIn(f"{closures*3} outcome checks per stage", doc)
        forms = [campaign.template(stage) for stage in ("S", "H")]
        self.assertEqual(len(forms[0]["runs"]), 4)
        scripts = [s for form in forms for s in form["scripted"]]
        runs = [r for form in forms for r in form["runs"]]
        periods = [p for r in runs for p in r["intervals"]]
        scripted = sum(len(s["choices"]) for s in scripts)
        human = sum(len(p["choices"]) for p in periods)
        self.assertEqual((len(scripts), len(runs), len(scripts) + len(runs)), (48, 28, 76))
        self.assertEqual((scripted, human, len(periods)), (960, 560, 140))
        self.assertIn(f"{scripted + human:,} decision observations", doc)
        self.assertIn(f"{len(periods)} of the human decisions", doc)
        hours = sum(r["intervals"][-1]["hour"] for r in runs)
        interviews = len(periods) / 4 + len(runs) / 2
        total = 2 * (hours + interviews) + len(runs) * 2 * 11 + len(scripts) * 4
        self.assertEqual((hours, interviews, total), (2800, 49.0, 6506.0))
        self.assertIn(f"{total:,} person-hours", doc)
        content8 = 4*situations + closures + 12*8 + 8*4 + 3*4 + 72000*7//1500 + 8*8
        content9 = content8 + 72000//1500 + 8
        self.assertEqual((content8, content9), (716, 772))
        self.assertIn(f"{content8:,} production person-days", doc)
        self.assertIn(f"{content9:,} production person-days", doc)
        controls = campaign.HOURS[-1]*3600*60
        segments = (controls+864000-1)//864000
        payload = 43*controls + (148+8+32)*segments + 12
        self.assertEqual((controls, segments), (21600000, 25))
        self.assertIn(f"{payload:,} B", doc)
        self.assertIn(f"{len(scripts)*payload:,} B", doc)

    def test_decision_extract_covers_both_stages_and_uses_the_original_blocks(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            s, h = fixture("S", root), fixture("H", root)
            for stage, form in (("S", s), ("H", h)):
                form["source"] = "human"
                (root / (stage+".json")).write_text(json.dumps(form))
                (root / (stage+".sha256")).write_text(campaign.form_digest(form))
            path = root / "choices.jsonl"
            raw = lines(decision_rows(s, h))
            path.write_bytes(raw)
            args = ["--check", str(root/"H.json"), "--rehearsal", str(root/"S.json"),
                    "--artifacts", folder, "--decisions", str(path), "--json"]
            out = StringIO()
            with redirect_stdout(out):
                self.assertEqual(campaign.main(args), 0)
            report = json.loads(out.getvalue())
            self.assertEqual(report["decision_audit"], dict(
                extract_sha256=sha256(raw).hexdigest(), expected_logs=76, rows=1520,
                invalid_consequences=0, timely_pursuit_choices=140))
            self.assertEqual(report["qualification"], "unverified")
            self.assertNotIn(s["runs"][0]["play_log_sha256"], out.getvalue())
            # A final-only export cannot silently credit S.
            path.write_bytes(lines(decision_rows(h)))
            report = campaign.review(h, s, root, path)
            self.assertEqual(report["status"], "targets_unmet")
            self.assertTrue(all(issue.startswith("S.") for issue in report["issues"]))

    def test_decision_timing_missing_credit_and_wrong_pursuit(self):
        rows = decision_rows(self.data)
        run = self.run0["play_log_sha256"]
        first = next(i for i, row in enumerate(rows) if row[0] == run)
        def audit():
            checks = campaign.Review()
            result = campaign.audit_decisions(checks, [self.data], BytesIO(lines(rows)))
            return checks.issues, result
        self.assertEqual(audit()[0], [])
        row = rows[first]
        t = row[2]
        for when in (None, t, t-1, 360000*10**6+1):
            row[3] = when
            issues, result = audit()
            self.assertEqual(result["invalid_consequences"], 1)
            self.assertIn("block 1", " ".join(issues))
            self.assertIn("at 10h", " ".join(issues))
        row[2:4] = [t+1, t+2]
        issues, _ = audit()
        self.assertEqual(len(issues), 2)
        self.assertIn("block 1", issues[0])
        self.assertIn("block 2", issues[1])
        row[2:] = [t, t+1, False]
        # A second pursuit decision in hours 10–25 cannot supply the first interval.
        rows[first+3][-1] = True
        issues, _ = audit()
        self.assertEqual(len(issues), 2)
        self.assertIn("at 10h", issues[0])
        self.assertIn("at 25h", issues[1])

    def test_decision_extract_bad_identity_order_and_types(self):
        rows = decision_rows(self.data)
        first = rows[0]
        def check(data):
            with self.assertRaises(ValueError):
                campaign.audit_decisions(campaign.Review(), [self.data], BytesIO(data))
        for row in ([], first + [0], first[:-1]):
            check(lines([row]))
        check(lines([first, first]))
        check(lines(reversed(rows[:2])))
        check(b" " * 512 + lines([first]))
        for index, bad in ((0, "f"*64), (1, "0"*16), (1, "F"*16), (2, False), (2, 0),
                           (2, 360000*10**6+1), (3, -1), (3, 1.0), (4, 0)):
            changed = first[:]
            changed[index] = bad
            check(lines([changed]))
        for row in (next(r for r in rows if r[-1] is None), next(r for r in rows if r[-1] is True)):
            check(lines([row[:-1] + [True if row[-1] is None else None]]))

    def test_review_requires_files_for_both_stages(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            s, h = fixture("S", root), fixture("H", root)
            s["source"] = h["source"] = "human"
            paths = [root / name for name in ("S.json", "H.json")]
            for data, path in zip((s, h), paths):
                with self.assertRaisesRegex(ValueError, path.stem + r"\.sha256"):
                    campaign.review(h, s, root)
                path.write_text(json.dumps(data, indent=2), encoding="utf-8")
                with redirect_stdout(StringIO()) as output:
                    self.assertEqual(campaign.main(["--digest", str(path)]), 0)
                digest = sha256(json.dumps(data, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
                self.assertEqual(output.getvalue(), digest + "\n")
                witness = path.with_suffix(".sha256")
                self.assertFalse(witness.exists())
                witness.write_text(output.getvalue(), encoding="ascii")
                path.write_text(json.dumps(data, sort_keys=True), encoding="utf-8")
            report = campaign.review(h, s, root)
            self.assertEqual(report["status"], "human_review_required")
            self.assertEqual(report["matched_form_digests"], ["S", "H"])
            self.assertNotIn(digest, json.dumps(report))
            args = ["--check", str(paths[1]), "--rehearsal", str(paths[0])]
            with redirect_stdout(StringIO()):
                self.assertEqual(campaign.main(args), 1)
                self.assertEqual(campaign.main(args + ["--artifacts", str(root)]), 0)
            (root / s["runs"][1]["play_log_sha256"]).unlink()
            with self.assertRaisesRegex(ValueError, "missing"):
                campaign.review(h, s, root)

    def test_witness_digest_binds_candidate_assignments_and_claims_per_stage(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            s, h = fixture("S", root), fixture("H", root)
            for form, ending in ((s, b""), (h, b"\r\n")):
                form["source"] = "human"
                path = root / (form["stage"] + ".sha256")
                path.write_bytes(campaign.form_digest(form).encode() + ending)
            self.assertEqual(campaign.review(s, artifacts=root)["matched_form_digests"], ["S"])
            self.assertEqual(campaign.review(h, s, root)["status"], "human_review_required")
            # All files still exist, all hashes revalidate and every target still passes.
            for data, other in ((s, h), (h, s)):
                for row, key, replacement in (
                        (data, "candidate_sha256", other["candidate_sha256"]),
                        (data["runs"][0]["intervals"][0], "fun", 5),
                        (data["scripted"][0], "ending_a_sha256", data["scripted"][1]["ending_a_sha256"])):
                    initial = row[key]
                    row[key] = replacement
                    with self.subTest(stage=data["stage"], field=key), self.assertRaisesRegex(
                            ValueError, data["stage"] + r"\.sha256 form digest mismatch"):
                        campaign.review(h, s, root)
                    row[key] = initial

    def test_h_binds_both_content_and_actual_rehearsal(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            s, h = fixture("S", root), fixture("H", root)
            s["source"] = h["source"] = "human"
            def check():
                # Even individually well-formed and witnessed forms can be incompatible.
                for form in (s, h):
                    (root / (form["stage"] + ".sha256")).write_text(campaign.form_digest(form))
                return campaign.review(h, s, root)
            self.assertEqual(check()["status"], "human_review_required")
            s["runs"][1]["intervals"][0]["fun"] = 5
            self.assertIn("different witnessed rehearsal", " ".join(check()["issues"]))
            h["rehearsal_digest"] = campaign.form_digest(s)
            changed = b"different content"
            h["campaign_lock_sha256"] = sha256(changed).hexdigest()
            (root / h["campaign_lock_sha256"]).write_bytes(changed)
            self.assertIn("campaign lock changed", " ".join(check()["issues"]))
            h["campaign_lock_sha256"] = s["campaign_lock_sha256"]
            self.assertEqual(check()["status"], "human_review_required")
            (root / s["campaign_lock_sha256"]).unlink()
            with self.assertRaisesRegex(ValueError, "campaign_lock_sha256"):
                check()

    def test_reject_unbound_packets_and_missing_handoff(self):
        h = fixture("H")
        h["source"] = "human"
        for invalid in (None, 0, "0"*64, "abc"):
            h["rehearsal_digest"] = invalid
            with self.assertRaisesRegex(ValueError, "rehearsal_digest"):
                campaign.review(h, self.data)
        with self.assertRaisesRegex(ValueError, "S108.v2"):
            campaign.review(dict(self.data, schema="S108.v1"))
        with self.assertRaisesRegex(ValueError, "campaign_lock_sha256"):
            campaign.review(dict(self.data, campaign_lock_sha256=None))

    def test_witness_file_format_and_source(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            record = fixture("S", root)
            witness = root / "S.sha256"
            sample_digest = campaign.form_digest(record)
            record["source"] = "human"
            digest = campaign.form_digest(record)
            for invalid in (sample_digest, "", digest.upper(), digest + "\n\n", digest + "\r\nextra"):
                witness.write_text(invalid, encoding="ascii")
                with self.assertRaisesRegex(ValueError, "form digest mismatch"):
                    campaign.review(record, artifacts=root)
            witness.unlink()
            target = root / "other"
            target.write_text(digest, encoding="ascii")
            witness.symlink_to(target)
            with self.assertRaisesRegex(ValueError, "independently retained"):
                campaign.review(record, artifacts=root)

    def test_digest_retains_failed_human_observations_without_granting_review(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            path = root / "S.json"
            record = fixture("S", root)
            path.write_text(json.dumps(record), encoding="utf-8")
            with redirect_stderr(StringIO()), self.assertRaises(SystemExit) as failure:
                campaign.main(["--digest", str(path)])
            self.assertEqual(failure.exception.code, 2)
            record["source"] = "human"
            record["runs"][0]["integrity_ok"] = False
            path.write_text(json.dumps(record), encoding="utf-8")
            with redirect_stdout(StringIO()) as output:
                self.assertEqual(campaign.main(["--digest", str(path)]), 0)
            (root / "S.sha256").write_text(output.getvalue(), encoding="ascii")
            self.assertEqual(campaign.review(record, artifacts=root)["status"], "targets_unmet")

    def test_pursuit_counts_are_a_nonempty_subset_per_interval(self):
        for row in self.run0["intervals"]:
            row["pursuit_choices"] = 0
            self.unmet("assigned pursuit")
            row["pursuit_choices"] = sum(row["choices"]) + 1
            with self.assertRaisesRegex(ValueError, "pursuit_choices"):
                campaign.review(self.data)
            row["pursuit_choices"] = 1

    def test_reject_recycled_records_within_or_across_stages(self):
        for field in ("participant_id", "run_id", "play_log_sha256", "recall_sha256"):
            for stage in ("S", "H"):
                with self.subTest(field=field, stage=stage), self.assertRaisesRegex(ValueError, "duplicates"):
                    other = fixture(stage)
                    other["runs"][1][field] = self.run0[field]
                    campaign.review(other, self.data if stage == "H" else None)
        with self.assertRaisesRegex(ValueError, "requires an S record"):
            campaign.review(self.data, fixture("H"))

    def test_rehearsal_form_cannot_double_as_final_play_log(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            s, h = fixture("S", root), fixture("H", root)
            s["source"] = h["source"] = "human"
            h["runs"][0]["play_log_sha256"] = h["rehearsal_digest"]
            (root / h["rehearsal_digest"]).write_text(json.dumps(s, sort_keys=True, separators=(",", ":")))
            for form in (s, h):
                (root / (form["stage"] + ".sha256")).write_text(campaign.form_digest(form))
            with self.assertRaisesRegex(ValueError, "play_log_sha256 reuses a completed form"):
                campaign.review(h, s, root)

    def test_standalone_digest_disallows_rehearsal_or_receipt_as_evidence(self):
        with TemporaryDirectory() as directory:
            path = Path(directory) / "H.json"
            h = fixture("H")
            h["source"] = "human"
            prior = h["rehearsal_digest"]
            for obj, key in ((h, "candidate_sha256"), (h["runs"][0], "recall_sha256")):
                original = obj[key]
                for value in (prior, sha256((prior + "\r\n").encode()).hexdigest()):
                    obj[key] = value
                    path.write_text(json.dumps(h), encoding="utf-8")
                    with redirect_stderr(StringIO()) as error, self.assertRaises(SystemExit) as failure:
                        campaign.main(["--digest", str(path)])
                    self.assertEqual(failure.exception.code, 2)
                    self.assertIn(key + " reuses", error.getvalue())
                obj[key] = original

    def test_reformatted_forms_and_witness_receipts_are_reserved(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            s, h = fixture("S", root), fixture("H", root)
            s["source"] = h["source"] = "human"
            witness = campaign.form_digest(s).encode()
            (root / "S.sha256").write_bytes(witness)
            pretty = json.dumps(s, indent=2).encode()
            # Include a form with whitespace across the streaming boundary
            # and a different key encoding. No evidence size cap is implied.
            spaced = pretty.replace(b"{", b"{" + b" " * (1 << 20), 1).replace(
                b'"source"', b'"sour\\u0063e"')
            for payload in (pretty, spaced, witness, witness+b"\n", witness+b"\r\n"):
                digest = sha256(payload).hexdigest()
                h["runs"][0]["play_log_sha256"] = digest
                (root / digest).write_bytes(payload)
                (root / "H.sha256").write_text(campaign.form_digest(h))
                with self.assertRaisesRegex(ValueError, "play_log_sha256 reuses"):
                    campaign.review(h, s, root)
            for payload in (b"{\xff", b'{"actual":"log"}', b"{" + b"x" * (1 << 20)):
                digest = sha256(payload).hexdigest()
                h["runs"][0]["play_log_sha256"] = digest
                (root / digest).write_bytes(payload)
                (root / "H.sha256").write_text(campaign.form_digest(h))
                self.assertEqual(campaign.review(h, s, root)["status"], "human_review_required")

    def test_worksheet_encoding_never_changes_custody_or_raw_hash(self):
        checks = campaign.Review()
        checks.inspect(self.data)
        body = json.dumps(self.data, indent=1)
        for encoding in ("utf-8-sig", "utf-16", "utf-16-le", "utf-16-be",
                         "utf-32", "utf-32-le", "utf-32-be"):
            data = (" \n" + body).encode(encoding)
            with self.subTest(encoding=encoding), self.assertRaisesRegex(ValueError, "completed form"):
                checks.check_blob(BytesIO(data), sha256(data).hexdigest(), "log")
            with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                checks.check_blob(BytesIO(data), campaign.form_digest(self.data), "log")
        # Ordinary logs, including binary data or a truncated code unit, remain opaque.
        for data in (b"\xff\xfe\x01", b"\xfe\xff\xff\xff", body.encode("utf-16") + b"\x00",
                     '{"log":"é"}'.encode("utf-32")):
            checks.check_blob(BytesIO(data), sha256(data).hexdigest(), "log")
        # Leading padding fills a whole read. The second gap straddles another.
        gap = " " * ((1 << 18) + 1)
        data = (gap + body.replace("{", "{" + gap, 1)).encode("utf-32-be")
        with self.assertRaisesRegex(ValueError, "completed form"):
            checks.check_blob(BytesIO(data), sha256(data).hexdigest(), "log")

    def test_unknown_log_keys_skip_compaction_but_still_hash_the_last_byte(self):
        checks = campaign.Review()
        checks.inspect(self.data)
        for prefix in (b'{"events":[', b'{"schema":"S108.v2", "events":['):
            data = prefix + b'{"tick": 12345, "status": "ok"}, ' * 65536 + b'{}]}'
            digest = sha256(data).hexdigest()
            with patch.object(campaign.re, "sub", side_effect=AssertionError("compacted log")), \
                    patch.object(campaign.json, "loads", side_effect=AssertionError("parsed log")):
                checks.check_blob(BytesIO(data), digest, "log")
                with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                    checks.check_blob(BytesIO(data[:-1] + b" "), digest, "log")
        # A prefix with only known keys can be ordinary evidence too.
        data = b'{"schema":"S108.v2","stage":"S"}'
        checks.check_blob(BytesIO(data), sha256(data).hexdigest(), "log")

    def test_all_leading_keys_and_fragmented_encoding_prefixes_still_identify_forms(self):
        class Fragmented(BytesIO):
            def read(self, size):
                return super().read(min(size, 1 if self.tell() < 7 else 1023))

        checks = campaign.Review()
        checks.inspect(self.data)
        for key in self.data:
            body = json.dumps({key: self.data[key], **self.data}, indent=2)
            for encoding in ("utf-8-sig", "utf-16-be", "utf-32", "utf-32-le"):
                data = body.encode(encoding)
                with self.subTest(key=key, encoding=encoding), self.assertRaisesRegex(ValueError, "completed form"):
                    checks.check_blob(Fragmented(data), sha256(data).hexdigest(), "log")
        # Whitespace split after the opening brace and escaped keys, including
        # an escaped second key, are inconclusive until the full parse.
        body = json.dumps(self.data).encode()
        for data in (b" " * (campaign.READ_SIZE - 1) + body,
                     body.replace(b'"schema"', b'"sch\\u0065ma"'),
                     body.replace(b'"stage"', b'"sta\\u0067e"')):
            with self.assertRaisesRegex(ValueError, "completed form"):
                checks.check_blob(BytesIO(data), sha256(data).hexdigest(), "log")

    def test_final_requires_complete_prior_wave_even_when_every_final_cell_is_present(self):
        final = fixture("H")
        final["source"] = "human"
        self.assertEqual(campaign.review(final)["status"], "targets_unmet")
        self.assertEqual(campaign.review(final, fixture())["status"], "no_human_review_packet")
        self.first["breaches"] = 1
        self.assertEqual(campaign.review(final, self.data)["status"], "targets_unmet")
        self.first["breaches"] = 0
        last = max(run["recall_utc"] for run in self.data["runs"])
        start = final["runs"][-1]["intervals"][0]
        for delta, status in ((-1, "targets_unmet"), (0, "targets_unmet"), (1, "artifacts_required")):
            start["start_utc"] = (datetime.fromisoformat(last[:-1])+timedelta(seconds=delta)).isoformat()+"Z"
            with self.subTest(delta=delta):
                report = campaign.review(final, self.data)
                self.assertEqual(report["status"], status)
                if delta <= 0:
                    self.assertIn("after all S recalls", report["issues"][0])

    def test_distinct_incident_and_ecology_evidence(self):
        incidents = self.run0["recall_incidents"]
        for invalid in ([incidents[0]]*3, incidents[:2], [*incidents[:2], None],
                        [*incidents[:2], self.run0["recall_sha256"]]):
            self.run0["recall_incidents"] = invalid
            with self.assertRaisesRegex(ValueError, "recall_incidents"):
                campaign.review(self.data)
        self.run0["recall_incidents"] = incidents
        self.run0["ecology_change_sha256"] = self.run0["ecology_consequence_sha256"]
        with self.assertRaisesRegex(ValueError, "duplicates"):
            campaign.review(self.data)

    def test_scripted_branches_and_breaches(self):
        scripted = self.data["scripted"]
        scripted[1]["ending_b_sha256"] = scripted[1]["ending_a_sha256"]
        self.unmet("identical paired endings")
        scripted[0]["breaches"] = 1
        self.unmet("scripted.adventurer/mundane.breaches")
        scripted[1]["trace_sha256"] = scripted[0]["trace_sha256"]
        with self.assertRaisesRegex(ValueError, "duplicates"):
            campaign.review(self.data)

    def test_scripted_alternatives_cannot_pad_a_missing_five_hour_block(self):
        trace = self.data["scripted"][-1]
        trace["choices"][-2:] = [2, 0]
        self.unmet("founder/widespread.choices[19]")
        for values in ([1]*19, [1]*21, [True]*20, [1]*19+[None]):
            trace["choices"] = values
            with self.assertRaisesRegex(ValueError, "choices"):
                campaign.review(self.data)

    def test_consequential_sample_covers_every_counted_decision_in_its_own_cell(self):
        trace = self.data["scripted"][0]
        self.data["scripted"][1]["consequential_beats"] += 100
        trace["choices"][-1] += 1
        self.unmet("adventurer/mundane consequential_beats must include all counted choices")
        trace["consequential_beats"] += 1
        self.assertEqual(campaign.review(self.data)["issues"], [])

    def test_scripted_duration_coverage_and_semantic_denominators_per_cell(self):
        row = self.data["scripted"][2]
        scores = campaign.review(self.data)["stages"][0]["scripted_results"]
        self.assertEqual(len(scores), 24)
        self.assertEqual((scores[2]["stale_ambient"], scores[2]["worst_window_stale"]), (5, 4))
        row["ambient_stale_indices"] = []
        for key, value in (("reference_seconds", 359999), ("missing_encounters", 1),
                           ("consequential_beats", 0), ("stale_consequential", 1), ("ambient_beats", 0)):
            initial = row[key]
            row[key] = value
            with self.subTest(key=key):
                self.unmet(key)
            row[key] = initial
        row.update(ambient_beats=19, ambient_stale_indices=[1, 2, 3, 4])
        self.unmet("more than 20%")
        row.update(ambient_beats=100, ambient_stale_indices=[14, 15, 16, 17, 33])
        self.unmet("window of 20")
        row.update(ambient_beats=5, ambient_stale_indices=[4])
        report = campaign.review(self.data)
        self.assertEqual(report["issues"], [])
        self.assertIsNone(report["stages"][0]["scripted_results"][2]["worst_window_stale"])
        for invalid in ([0], [1, 1], [2, 1], [5], [False], [-1], None):
            row["ambient_stale_indices"] = invalid
            with self.assertRaisesRegex(ValueError, "stale"):
                campaign.review(self.data)

    def test_final_scripted_results_cannot_borrow_from_rehearsal(self):
        final = fixture("H")
        final["source"] = "human"
        final["scripted"][-1]["stale_consequential"] = 1
        report = campaign.review(final, self.data)
        self.assertEqual(report["status"], "targets_unmet")
        self.assertIn("H.scripted.founder/widespread", report["issues"][0])

    def test_stale_maximum_matches_every_contiguous_window_at_boundaries(self):
        # Cover gaps of 19 and 20, ties, multiple clusters and both endpoints.
        trace = self.data["scripted"][0]
        points = (1, 2, 3, 4, 19, 20, 21, 39, 40, 59)
        for mask in range(1 << len(points)):
            indices = [p for i, p in enumerate(points) if mask & (1 << i)]
            trace.update(ambient_beats=60, ambient_stale_indices=indices)
            direct = max(sum(start <= i < start + 20 for i in indices) for start in range(41))
            checks = campaign.Review()
            report = checks.script(trace, "sample", "human")
            self.assertEqual(report["worst_window_stale"], direct, indices)
            self.assertEqual(bool(checks.issues), direct > 4, indices)
        trace.update(ambient_beats=100, ambient_stale_indices=list(range(80, 100)))
        report = campaign.Review().script(trace, "sample", "human")
        self.assertEqual(report["worst_window_stale"], 20)

    def test_saturated_window_still_validates_and_counts_the_entire_tail(self):
        trace = self.data["scripted"][0]
        indices = list(range(1, 100_001))
        trace.update(ambient_beats=500_000, ambient_stale_indices=indices)
        checks = campaign.Review()
        result = checks.script(trace, "dense", "human")
        self.assertEqual((result["stale_ambient"], result["worst_window_stale"]), (100_000, 20))
        self.assertEqual(len(checks.issues), 1)
        self.assertIn("window of 20", checks.issues[0])
        indices.append(499_999)
        checks = campaign.Review()
        checks.script(trace, "dense", "human")
        self.assertEqual(len(checks.issues), 2)
        for bad in (True, 100_000, 500_000):
            indices[-1] = bad
            with self.assertRaisesRegex(ValueError, "stale"):
                campaign.Review().script(trace, "dense", "human")

    def test_reject_missing_or_duplicate_cells_and_wrong_devices(self):
        for field in ("scripted", "runs"):
            for mutate, reason in ((lambda rows: rows.pop(), "missing"),
                                   (lambda rows: rows.append(rows[0]), "duplicate"),
                                   (lambda rows: rows[0].update(os="iOS"), "requires DH")):
                data = fixture()
                mutate(data[field])
                with self.subTest(field=field, reason=reason), self.assertRaisesRegex(ValueError, reason):
                    campaign.review(data)

    def test_all_required_outcomes_are_conjunctive(self):
        for field in (*campaign.MINIMUM, *campaign.RUN_FLAGS):
            with self.subTest(field=field):
                initial = self.run0[field]
                self.run0[field] = False if type(initial) is bool else initial-1
                self.unmet(field)
                self.run0[field] = initial

    def test_each_checkpoint_has_its_own_targets(self):
        for row in self.run0["intervals"]:
            row["choices"][:2] = [2, 0]
            self.unmet("in this five-hour block")
            row["choices"][:2] = [1, 1]
            for field in ("active_seconds", "fresh_activities", "player_goals",
                          "mandatory_grind_minutes", "breaches"):
                with self.subTest(hour=row["hour"], field=field):
                    initial = row[field]
                    row[field] = initial-1 if initial else 1
                    self.unmet(f"{row['hour']}h")
                    row[field] = initial
        self.run0["intervals"][3]["cold_restores"] = 0
        self.first["cold_restores"] = 2
        self.unmet("after 50h")
        for invalid in (2, [2], [1, True], [1, -1], [None, 1]):
            self.first["choices"] = invalid
            with self.assertRaisesRegex(ValueError, "choices"):
                campaign.review(self.data)

    def test_no_averaging_or_late_drop(self):
        for name in ("fun", "agency"):
            for scores in ([3, 3, 4, 5, 5], [2, 3, 5, 5, 5], [5, 5, 5, 5, 3], [5, 5, 5, 5, 2]):
                with self.subTest(name=name, scores=scores):
                    for row, score in zip(self.run0["intervals"], scores):
                        row[name] = score
                    self.unmet(name)
            for row in self.run0["intervals"]:
                row[name] = 4

    def test_one_low_rating_per_run_before_the_last_checkpoint(self):
        rows = self.run0["intervals"]
        for row in rows:
            row.update(fun=5, agency=5)
        rows[0]["fun"] = 2
        report = campaign.review(self.data)
        self.assertEqual((report["status"], report["issues"]), ("artifacts_required", []))
        # Four rehearsal runs with five checkpoints and two questions.
        self.assertEqual([report["stages"][0][k] for k in ("low_ratings", "ratings")], [1, 4 * 5 * 2])
        # Two low ratings in one run fail, even on different questions or at the same checkpoint.
        for row in (rows[0], rows[3]):
            row["agency"] = 1
            self.unmet("more than one rating below 3 in one run")
            row["agency"] = 5
        rows[0]["fun"] = 5
        rows[-1]["fun"] = 2
        self.unmet("rating below 3 at hour 100")

    def test_retained_and_repeated_cells_name_their_candidate(self):
        report, sample = sha256(b"impact").hexdigest(), sha256(b"sample").hexdigest()
        earlier, latest = sha256(b"earlier").hexdigest(), self.data["candidate_sha256"]
        kept = dict(candidate_sha256=earlier, impact_sha256=report, reruns=0)
        cells = {"adventurer/mundane": kept,
                 "founder/widespread": dict(candidate_sha256=latest, impact_sha256=None, reruns=2)}
        self.data["repairs"] = dict(sample_sha256=sample, cells=cells)
        self.assertEqual(campaign.review(self.data)["issues"], [])
        # One report can clear several cells of the same stage.
        cells["merchant/selective"] = dict(kept)
        self.assertEqual(campaign.review(self.data)["issues"], [])
        kept["impact_sha256"] = None
        self.unmet("without an impact report")
        kept["impact_sha256"] = report
        kept["reruns"] = 3
        self.unmet("more than 2 reruns")
        kept["reruns"] = 0
        for key, bad, reason in (("reruns", True, "integer"), ("reruns", -1, "integer"), ("reruns", None, "integer"),
                                 ("candidate_sha256", latest, "not repeated"),
                                 ("candidate_sha256", None, "requires 64"),
                                 ("impact_sha256", sample, "duplicates"),
                                 ("impact_sha256", self.run0["play_log_sha256"], "duplicates")):
            with self.subTest(key=key, bad=bad), patch.dict(kept, {key: bad}), \
                    self.assertRaisesRegex(ValueError, reason):
                campaign.review(self.data)
        for bad, reason in (({}, "at least one"), ([], "at least one"), ({"noble/mundane": kept}, "not a cell"),
                            ({"adventurer/mundane": dict(kept, note="x")}, "unexpected"),
                            ({"adventurer/mundane": dict(reruns=1)}, "missing")):
            with self.subTest(cells=bad), patch.dict(self.data["repairs"], cells=bad), \
                    self.assertRaisesRegex(ValueError, reason):
                campaign.review(self.data)
        # A later stage cannot borrow an earlier stage's report.
        final = fixture("H")
        final.update(source="human", rehearsal_digest=campaign.form_digest(self.data))
        final["repairs"] = dict(sample_sha256=sha256(b"H sample").hexdigest(), cells={"noble/mundane": dict(kept)})
        with self.assertRaisesRegex(ValueError, "duplicates"):
            campaign.review(final, self.data)
        final["repairs"]["cells"]["noble/mundane"]["impact_sha256"] = sha256(b"H impact").hexdigest()
        self.assertEqual(campaign.review(final, self.data)["issues"], [])

    def test_time_order_and_delay(self):
        for key, value, reason in (("end_utc", "2001-01-01T09:59:59Z", "elapsed"),
                                   ("end_utc", "2001-01-02T06:15:01Z", "overlaps"),
                                   ("start_utc", "2001-02-29T12:34:56Z", "calendar"),
                                   ("start_utc", "2001-01-01", "UTC"),
                                   ("end_utc", "9999-12-31T00:00:00Z", "future"),
                                   ("hour", 25, "ordered")):
            initial = self.first[key]
            self.first[key] = value
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, reason):
                campaign.review(self.data)
            self.first[key] = initial
        for delay in (7*86400-1, 14*86400+1):
            end = datetime.fromisoformat(self.run0["intervals"][-1]["end_utc"][:-1])
            self.run0["recall_utc"] = (end+timedelta(seconds=delay)).isoformat()+"Z"
            self.unmet("recall outside")

    def test_interviews_need_excluded_time_between_intervals(self):
        second = self.run0["intervals"][1]
        second["start_utc"] = self.first["end_utc"]
        self.unmet("no pause")
        # Verify only that some time was excluded. The reviewer checks what happened.
        second["start_utc"] = "2001-01-02T06:00:01Z"
        self.assertEqual(campaign.review(self.data)["issues"], [])

    def test_clock_probe_can_omit_restore_count_but_a_worksheet_cannot(self):
        clock = {key: self.first[key] for key in ("start_utc", "end_utc", "active_seconds", "hour")}
        review = campaign.Review()
        end = review.checkpoint(clock, "clock", "pending", "S", 0, None)
        self.assertEqual(end, campaign.timestamp(clock["end_utc"], "end"))
        self.assertEqual(review.issues, [])
        del self.first["cold_restores"]
        with self.assertRaisesRegex(ValueError, "missing fields cold_restores"):
            campaign.review(self.data)

    def test_restores_cannot_borrow_excluded_time_from_other_checkpoints(self):
        # A single return could precede the first active instant. No time
        # remains for another full exit and return inside this interval.
        self.first["start_utc"] = "2001-01-01T20:00:00Z"
        self.assertEqual(campaign.review(self.data)["issues"], [])
        for count in (2, 10**11):
            self.first["cold_restores"] = count
            self.unmet("10h multiple cold restores without excluded time")
            checks = campaign.Review()
            checks.inspect(self.data)
            self.assertEqual(checks.forms["S"], campaign.form_digest(self.data))
        # Only a positive exclusion is decidable from this worksheet.
        self.first.update(start_utc="2001-01-01T19:59:59Z", cold_restores=2)
        self.assertEqual(campaign.review(self.data)["issues"], [])

    def test_matched_totals_and_artifacts_do_not_validate_individual_clocks(self):
        with TemporaryDirectory() as path:
            root = Path(path)
            s, h = fixture("S", root), fixture("H", root)
            s["source"] = h["source"] = "human"
            for form in (s, h):
                for run, delta in zip(form["runs"], (-1, 1)):
                    run["intervals"][0]["active_seconds"] += delta
                    run["intervals"][0]["cold_restores"] = 2
                for script, delta in zip(form["scripted"], (1, -1)):
                    script["reference_seconds"] += delta
                if form is h:
                    h["rehearsal_digest"] = campaign.form_digest(s)
                (root / (form["stage"] + ".sha256")).write_text(campaign.form_digest(form))
            report = campaign.review(h, s, root)
            self.assertEqual(report["status"], "targets_unmet")
            self.assertEqual(report["qualification"], "unverified")
            self.assertEqual(report["matched_form_digests"], ["S", "H"])
            self.assertEqual([q["logged_active_seconds"] for q in report["stages"]],
                             [400*3600, 2400*3600])
            for stage in ("S", "H"):
                problems = [issue for issue in report["issues"] if issue.startswith(stage + ".")]
                self.assertEqual(sum("expected 36000 active seconds" in issue for issue in problems), 2)
                self.assertEqual(sum("requires 100 scripted hours" in issue for issue in problems), 2)

    def test_hash_matching_leaves_log_semantics_for_human_review(self):
        with TemporaryDirectory() as path:
            root = Path(path)
            s = fixture("S", root)
            s["source"] = "human"
            # The artifact format is not a worksheet schema. A fresh hash
            # cannot tell whether the original supports a claim.
            raw = b'{"sessions":[{"elapsed":120,"active":0}]}'
            digest = sha256(raw).hexdigest()
            (root / digest).write_bytes(raw)
            s["runs"][0]["play_log_sha256"] = digest
            (root / "S.sha256").write_text(campaign.form_digest(s))
            report = campaign.review(s, artifacts=root)
            self.assertEqual(report["status"], "human_review_required")
            self.assertEqual(report["qualification"], "unverified")
            self.assertIn("File hashes do not verify", report["limits"])

    def test_strict_types_ranges_and_privacy(self):
        for row, key, value in ((self.first, "breaches", False), (self.first, "fun", 0),
                                (self.first, "choices", -1), (self.first, "hour", 10.0),
                                (self.run0, "run_id", "name"), (self.run0, "recall_sha256", "0"*64),
                                (self.run0, "ending_ok", 1), (self.run0, "blind_cultures", 4),
                                (self.run0, "participant_id", None), (self.data, "source", "passed")):
            initial = row[key]
            row[key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                campaign.review(self.data)
            row[key] = initial
        self.run0["contact"] = "private"
        with self.assertRaisesRegex(ValueError, "unexpected fields"):
            campaign.review(self.data)

    def test_rehash_artifacts_and_refuse_modified_or_absent_blob(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            data = fixture(directory=root)
            report = campaign.review(data, artifacts=root)
            self.assertEqual(report["checked_artifacts"], 2 + 24*3 + 4*7)
            file = root / data["candidate_sha256"]
            file.write_bytes(b"different")
            with self.assertRaisesRegex(ValueError, "mismatch"):
                campaign.review(data, artifacts=root)
            file.unlink()
            with self.assertRaisesRegex(ValueError, "missing"):
                campaign.review(data, artifacts=root)

    def test_missing_last_artifact_prevents_all_trace_reads(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            record = fixture("S", root)
            record["source"] = "human"
            checks = campaign.Review()
            checks.inspect(record)
            (root / "S.sha256").write_text(checks.forms["S"])
            last = root / next(reversed(checks.blobs))
            last.unlink()
            checks.check_blob = lambda *args: self.fail("streamed before inventory was complete")
            for kind in ("missing", "empty", "symlink"):
                if kind == "empty":
                    last.touch()
                if kind == "symlink":
                    last.unlink()
                    last.symlink_to(root / record["candidate_sha256"])
                with self.subTest(kind=kind), self.assertRaisesRegex(ValueError, "missing or empty"):
                    checks.rehash(root)

    def test_review_detects_changes_before_and_after_reading_a_log(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            for target in (0, -1):
                checks = campaign.Review()
                checks.inspect(fixture(directory=root))
                hashes = list(checks.blobs)
                verify = checks.check_blob

                def edit_during_review(stream, digest, field):
                    verify(stream, digest, field)
                    if digest == hashes[1]:
                        (root / hashes[target]).write_bytes(b"changed during review")

                checks.check_blob = edit_during_review
                with self.subTest(target=target), self.assertRaisesRegex(ValueError, "changed during review"):
                    checks.rehash(root)

    def test_archive_edit_restoring_size_and_mtime_still_invalidates_review(self):
        if os.name != "posix":
            self.skipTest("requires a POSIX change timestamp")
        with TemporaryDirectory() as directory:
            root = Path(directory)
            checks = campaign.Review()
            checks.inspect(fixture(directory=root))
            first, last = next(iter(checks.blobs)), next(reversed(checks.blobs))
            file = root / first
            # Give the original validator a reproducible mtime independent of ctime.
            os.utime(file, (1, 1))
            info = file.stat()
            verify = checks.check_blob

            def edit(stream, digest, field):
                verify(stream, digest, field)
                if digest == last:
                    file.write_bytes(b"x" * info.st_size)
                    os.utime(file, (1, 1))
                    if file.stat().st_ctime_ns == info.st_ctime_ns:
                        self.skipTest("filesystem change timestamp too coarse")

            checks.check_blob = edit
            with self.assertRaisesRegex(ValueError, "changed during review"):
                checks.rehash(root)

    def test_cli_blank_sample_and_malformed(self):
        with TemporaryDirectory() as directory:
            path = Path(directory) / "test.json"
            with redirect_stdout(StringIO()) as template:
                self.assertEqual(campaign.main(["--template", "H"]), 0)
            for value in (template.getvalue(), json.dumps(fixture())):
                path.write_text(value, encoding="utf-8")
                with redirect_stdout(StringIO()) as output:
                    self.assertEqual(campaign.main(["--check", str(path), "--json"]), 1)
                self.assertEqual(json.loads(output.getvalue())["qualification"], "unverified")
            for value in ('{"a":1,"a":2}', '{"a":NaN}', 'null', 'not JSON'):
                path.write_text(value, encoding="utf-8")
                with redirect_stderr(StringIO()), self.assertRaises(SystemExit) as failure:
                    campaign.main(["--check", str(path)])
                self.assertEqual(failure.exception.code, 2)

    def test_form_reuse_rejects_duplicate_key_padding_and_utf16_nonascii(self):
        checks = campaign.Review()
        checks.inspect(self.data)
        body_str = json.dumps(self.data, sort_keys=True, separators=(",", ":"))
        body = body_str.encode("utf-8")
        # Pad with >8x max_form_bytes of duplicate keys to attempt bypassing reuse detection.
        dup_pad = b'"stage":"S",' * ((9 * checks.max_form_bytes) // 12 + 1)
        padded_dup = b"{" + dup_pad + body[1:]
        self.assertGreater(len(padded_dup), 8 * checks.max_form_bytes)
        with self.assertRaisesRegex(ValueError, "duplicate JSON key"):
            checks.check_blob(BytesIO(padded_dup), sha256(padded_dup).hexdigest(), "log")
        # (1a) UTF-16/UTF-32 BOM reused form with non-ASCII value in overridden duplicate key.
        for enc in ("utf-16", "utf-32", "utf-8-sig"):
            nonascii_dup = ('{"stage":"\u00e9",' + body_str[1:]).encode(enc)
            with self.subTest(encoding=enc), self.assertRaisesRegex(ValueError, "duplicate JSON key"):
                checks.check_blob(BytesIO(nonascii_dup), sha256(nonascii_dup).hexdigest(), "log")
        # Duplicate key attack mixing NaN with a full form key set is still rejected.
        nan_dup = ('{"stage":NaN,' + body_str[1:]).encode("utf-8")
        with self.assertRaisesRegex(ValueError, "duplicate JSON key"):
            checks.check_blob(BytesIO(nan_dup), sha256(nan_dup).hexdigest(), "log")
        # (1b) Artifact SHA-256 mismatch takes precedence over duplicate-key errors.
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            checks.check_blob(BytesIO(padded_dup), "0" * 64, "log")
        # (1c) Valid non-form JSON evidence (including nested duplicate keys before an
        # unknown top-level key, partial key subsets, spaced strings, and NaN) passes cleanly.
        for non_form in (
            b'{"schema":"a   b","stage":"S"}',
            b'{"runs":[{"k":1,"k":2}],"log_type":"telemetry"}',
            b'{"runs":[{"k":1,"k":2}]}',
            b'{"runs":[NaN]}',
            b'{"schema":"S108.v2","stage":NaN}',
        ):
            with self.subTest(non_form=non_form):
                checks.check_blob(BytesIO(non_form), sha256(non_form).hexdigest(), "log")

    def test_parallel_rehash_large_artifacts(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            s = fixture("S", root)
            s["source"] = "human"
            # Populate several 128 KiB blobs to exercise parallel ThreadPoolExecutor rehash.
            for idx in range(4):
                payload = bytes([idx + 1]) * (128 * 1024)
                digest = sha256(payload).hexdigest()
                (root / digest).write_bytes(payload)
                s["scripted"][idx]["trace_sha256"] = digest
            (root / "S.sha256").write_text(campaign.form_digest(s), encoding="ascii")
            report = campaign.review(s, artifacts=root)
            self.assertEqual(report["status"], "human_review_required")
            # Corrupting one large artifact is still detected under parallel rehash.
            bad = root / s["scripted"][2]["trace_sha256"]
            bad.write_bytes(b"\x00" * (128 * 1024))
            with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                campaign.review(s, artifacts=root)

    def test_candidate_scanner_never_joins_primitives(self):
        def scan(text, size):
            scanner = campaign._CandidateScanner({b"a"}, 4096, "test")
            for i in range(0, len(text), size):
                scanner.feed(text[i:i+size])
            return scanner
        for size in (1, 2, 5, 64):
            for bad in (b'{"a":[1 2, true false]}', b'{"a":[1 2]}', b'{"a":[[1] 2]}', b'{"a":[1,2\n3]}',
                        b'{"a":[1,[2,3 4]]}', b'{"a":1 2}'):
                with self.subTest(text=bad, size=size):
                    self.assertTrue(scan(bad, size).aborted)
            for good in (b'{"a": [ 12 , true, [ ], [ 3 , { "b" : 4 } , 5 ] , null ] }', b'{"a":[-1.5e3]}'):
                with self.subTest(text=good, size=size):
                    scanner = scan(good, size)
                    self.assertEqual((scanner.aborted, scanner.done), (False, True))
                    self.assertEqual(bytes(scanner.buf), good.replace(b" ", b""))

    def test_candidate_scanner_caps_key_buf_and_decisions_reject_nonfinite(self):
        # An unterminated multi-megabyte JSON key must abort without unbounded key_buf growth.
        scanner = campaign._CandidateScanner({b"schema", b"stage"}, 4096, "test")
        scanner.feed(b'{"' + b"k" * 10000)
        self.assertTrue(scanner.aborted)
        self.assertLessEqual(len(scanner.key_buf), 256)
        # Same cap across chunked escape sequences.
        scanner2 = campaign._CandidateScanner({b"schema", b"stage"}, 4096, "test")
        scanner2.feed(b'{"')
        for _ in range(40):
            scanner2.feed(b"\\u0061" * 2)
        self.assertTrue(scanner2.aborted)
        self.assertLessEqual(len(scanner2.key_buf), 256)
        # audit_decisions rejects non-finite JSON constants (NaN / Infinity) explicitly.
        checks = campaign.Review()
        human = fixture("S")
        human["source"] = "human"
        checks.inspect(human)
        src = human["runs"][0]["play_log_sha256"]
        bad_row = f'["{src}", "0000000000000001", NaN, 2, false]\n'.encode("utf-8")
        with self.assertRaisesRegex(ValueError, "non-finite JSON number"):
            campaign.audit_decisions(checks, [human], BytesIO(bad_row))


if __name__ == "__main__":
    unittest.main()
