"""Synthetic S108 supplemental records. No human data or release credit."""
from contextlib import redirect_stderr, redirect_stdout
from datetime import datetime, timedelta
from hashlib import sha256
from io import StringIO
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_life as life
    from .test_m7_campaign import fixture
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_life as life
    from test_m7_campaign import fixture


def packets(directory):
    waves = []
    for stage in ("S", "H"):
        campaign = fixture(stage, directory)
        campaign["source"] = "human"  # exercise review checks only inside this disposable test
        form = life.template(stage)
        form.update(source="human", campaign_digest=life.base.form_digest(campaign))
        if stage == "H":
            form["life_rehearsal_digest"] = life.base.form_digest(waves[0][1])
        for i, row in enumerate(form["runs"]):
            for k in row:
                payload = f"simulated.{stage}.{i}.{k}".encode()
                digest = sha256(payload).hexdigest()
                if k.endswith("_id"):
                    row[k] = digest[:16]
                if k.endswith("_sha256"):
                    row[k] = digest
                    (directory / digest).write_bytes(payload)
            row.update(**dict.fromkeys(life.FLAGS, True), mandatory_grind_minutes=0, breaches=0)
            if "years_away" in row:
                row["years_away"] = 10
            if "consecutive_dates" in row:
                row["consecutive_dates"] = 30
            end = datetime(2001, 1 if stage == "S" else 3, 1)
            before = 0
            for interval in row["intervals"]:
                start = end + timedelta(minutes=15 if before else 0)
                delta = interval["hour"] - before
                end += timedelta(hours=delta*2)
                interval.update(start_utc=start.isoformat()+"Z", end_utc=end.isoformat()+"Z",
                                active_seconds=delta*3600, cold_restores=1, fun=4, agency=4)
                before = interval["hour"]
            row["recall_utc"] = (end + timedelta(days=7)).isoformat()+"Z"
        for label, data in ((stage, campaign), ("Life"+stage, form)):
            (directory / (label + ".sha256")).write_text(life.base.form_digest(data))
        waves.append((campaign, form))
    return waves


class LifeStudies(unittest.TestCase):
    def test_frozen_cells_and_costs(self):
        for stage, count in (("S", 1), ("H", 2)):
            form = life.template(stage)
            rows = form["runs"]
            self.assertEqual(len(rows), 10*count)
            self.assertEqual(len({r["study"] for r in rows}), 10)
            self.assertEqual(sum(r["intervals"][-1]["hour"] for r in rows), 479*count)
            self.assertEqual(sum(len(r["intervals"]) for r in rows), 24*count)
            self.assertEqual(sum(r["intervals"][-1]["hour"] == 300 for r in rows), count)
            with self.assertRaises(ValueError):
                life.inspect(life.base.Review(), form)
        plan = Path(__file__).resolve().parents[1]
        doc = (plan / "m7-life-trials.md").read_text(encoding="utf-8")
        table = doc.split("| Study | Active hours |", 1)[1].split("\n\n", 1)[0]
        cells = [line.split("|")[1:4] for line in table.splitlines()[2:]]
        studies = {"Native resident": "native", "Quiet month": "month", "Ordinary resident": "resident",
                   "Neighborhood": "neighborhood", "Growing up": "upbringing", "A decade away": "absence",
                   "Wilderness": "wilderness", "One town": "town", "Fantasy without magic": "fantasy",
                   "Continuity": "continuity"}
        for stage, count in (("S", 1), ("H", 2)):
            observed = [(r["study"], r["replicate"], r["intervals"][-1]["hour"],
                         f'{r["magic"]} · {r["tier"]} {r["os"]}') for r in life.template(stage)["runs"]]
            self.assertEqual(observed, [(studies[name.strip()], rep, int(h), policy.strip())
                                        for name, h, policy in cells for rep in range(1, count+1)])

        # Each run contributes its final cumulative hour and one delayed recall.
        # Scripted contrasts contribute review time only.
        active = []
        participants = checkpoints = reviews = 0
        for stage in ("S", "H"):
            campaign = life.base.template(stage)
            extra = life.template(stage)["runs"]
            runs = campaign["runs"] + extra
            active.append(sum(r["intervals"][-1]["hour"] for r in runs))
            participants += len(runs)
            checkpoints += sum(len(r["intervals"]) for r in runs)
            reviews += 4 * len(campaign["scripted"]) + 2 * 11 * len(campaign["runs"])
            reviews += 2 * sum(len(r["intervals"]) + 1 for r in extra)
        self.assertEqual(len(life.base.template("S")["runs"]), 4)
        self.assertEqual((participants, active), (58, [879, 3358]))
        interviews = checkpoints / 4 + participants / 2
        total = 2 * (sum(active) + interviews) + reviews
        self.assertEqual(total, 9650.0)
        self.assertIn(f"{participants} participants, {sum(active):,} active human play hours", doc)
        self.assertIn(f"{total:,} total person-hours", doc)
        turnaround = sum(active) / 4
        self.assertEqual((turnaround, total + turnaround), (1059.25, 10709.25))
        self.assertIn(f"{turnaround:,} observer hours", doc)
        self.assertIn(f"{total + turnaround:,} person-hours of reserved availability", doc)

    def test_witness_custody_across_both_arms(self):
        with tempfile.TemporaryDirectory() as path:
            files = Path(path)
            waves = packets(files)
            for n, campaigns, studies in ((1, 4, 10), (2, 28, 30)):
                report = life.review(waves[:n], files)
                self.assertEqual(report["status"], "human_review_required", report["issues"])
                self.assertEqual(report["qualification"], "unverified")
                self.assertEqual(report["matched_forms"], ["S", "LifeS", "H", "LifeH"][:2*n])
                # One shared lock. Each stage adds a candidate, 24 scripted
                # triples, seven files per campaign and five per life study.
                self.assertEqual(report["checked_artifacts"], 1 + n * (1 + 24*3) + campaigns*7 + studies*5)
            with self.assertRaises(ValueError):
                life.review(waves[1:], files)
            row = waves[1][1]["runs"][-1]
            file = files / row["comparison_sha256"]
            old = file.read_bytes()
            file.write_bytes(b"altered")
            with self.assertRaisesRegex(ValueError, "artifact SHA"):
                life.review(waves, files)
            file.write_bytes(old)
            row["observed"] = False
            with self.assertRaisesRegex(ValueError, "form digest"):
                life.review(waves, files)
            (files/"LifeH.sha256").write_text(life.base.form_digest(waves[1][1]))
            self.assertEqual(life.review(waves, files)["status"], "targets_unmet")

    def test_every_witness_copy_must_survive_the_last_artifact_read(self):
        with tempfile.TemporaryDirectory() as path:
            files = Path(path)
            waves = packets(files)
            original = life.base.Review.check_blob

            def replace_receipt(checks, stream, digest, field):
                original(checks, stream, digest, field)
                if digest == next(reversed(checks.blobs)):
                    # Even an otherwise valid receipt must stay pinned.
                    replacement = files / "replacement"
                    replacement.write_bytes(receipt.read_bytes())
                    replacement.replace(receipt)

            with patch.object(life.base.Review, "check_blob", replace_receipt):
                for stage in ("S", "LifeS", "H", "LifeH"):
                    receipt = files / (stage + ".sha256")
                    with self.subTest(stage=stage), self.assertRaisesRegex(ValueError, stage + r"\.sha256 .*changed"):
                        life.review(waves, files)

    def test_joint_report_replaces_redundant_campaign_read_per_stage(self):
        with tempfile.TemporaryDirectory() as path:
            files = Path(path)
            waves = packets(files)
            original = life.base.Review.check_blob
            reads = []

            def count(checks, stream, digest, field):
                reads.append(digest)
                return original(checks, stream, digest, field)

            prior = set()
            with patch.object(life.base.Review, "check_blob", count):
                for n, expected in ((1, 152), (2, 493)):
                    reads.clear()
                    report = life.review(waves[:n], files)
                    self.assertEqual((len(reads), len(set(reads))), (expected, expected))
                    # H still reads every S artifact again, even on the same device.
                    self.assertLess(prior, set(reads))
                    prior = set(reads)
                    reads.clear()
                    rehearsal = waves[0][0] if n == 2 else None
                    separate = life.base.review(waves[n-1][0], rehearsal, files)
                    self.assertEqual(report["campaign_stages"], separate["stages"])
                    self.assertEqual(len(reads), 102 if n == 1 else 343)
                    self.assertLess(set(reads), prior)
                    combined = [a["logged_active_seconds"] + b["logged_active_seconds"]
                                for a, b in zip(report["campaign_stages"], report["life_stages"])]
                    self.assertEqual(combined, [879*3600, 3358*3600][:n])
                    self.assertNotIn("participant_id", json.dumps(report))
            waves[1][1]["runs"][0]["intervals"][0]["active_seconds"] -= 1
            (files / "LifeH.sha256").write_text(life.base.form_digest(waves[1][1]))
            report = life.review(waves, files)
            self.assertEqual(report["status"], "targets_unmet")
            self.assertEqual(report["life_stages"][-1]["logged_active_seconds"], 958*3600 - 1)

    def test_cross_arm_duplicates_and_rehearsal_binding(self):
        with tempfile.TemporaryDirectory() as path:
            files = Path(path)
            waves = packets(files)
            studies = waves[1][1]
            row, replicate = studies["runs"][:2]
            for k in ("run_id", "participant_id", "play_log_sha256", "recall_sha256"):
                old = row[k]
                row[k] = waves[0][0]["runs"][0][k]
                with self.assertRaisesRegex(ValueError, "duplicates"):
                    life.review(waves, files)
                row[k] = old
            for k in ("connection_sha256", "incident_sha256"):
                old = replicate[k]
                for reused in (waves[0][0]["runs"][0]["recall_incidents"][2],
                               row["connection_sha256"]):
                    replicate[k] = reused
                    with self.assertRaisesRegex(ValueError, k + " duplicates"):
                        life.review(waves, files)
                replicate[k] = old
            for key in ("campaign_digest", "life_rehearsal_digest"):
                old = studies[key]
                studies[key] = "a"*64
                (files/"LifeH.sha256").write_text(life.base.form_digest(studies))
                self.assertEqual(life.review(waves, files)["status"], "targets_unmet")
                studies[key] = old

    def test_joint_cli_requires_both_rehearsals_and_reserves_form_digests(self):
        with tempfile.TemporaryDirectory() as path:
            files = Path(path)
            waves = packets(files)
            for stage, pair in zip(("S", "H"), waves):
                for name, form in zip((stage, "Life"+stage), pair):
                    (files / (name + ".json")).write_text(json.dumps(form))
            args = ["--check", str(files/"LifeH.json"), "--campaign", str(files/"H.json"),
                    "--artifacts", path, "--rehearsal", str(files/"S.json")]
            with redirect_stderr(StringIO()), self.assertRaises(SystemExit) as missing:
                life.main(args)
            self.assertEqual(missing.exception.code, 2)
            args.extend(["--life-rehearsal", str(files/"LifeS.json")])
            with redirect_stdout(StringIO()) as output:
                self.assertEqual(life.main(args), 0)
            self.assertEqual(json.loads(output.getvalue())["status"], "human_review_required")
            studies = waves[1][1]
            with redirect_stdout(StringIO()) as digest:
                self.assertEqual(life.main(["--digest", str(files/"LifeH.json")]), 0)
            self.assertEqual(digest.getvalue().strip(), life.base.form_digest(studies))
            studies["runs"][0]["comparison_sha256"] = studies["campaign_digest"]
            with self.assertRaisesRegex(ValueError, "comparison_sha256 reuses a completed form"):
                life.review(waves, files)

    def test_standalone_digest_reserves_referenced_forms_even_without_companion_files(self):
        with tempfile.TemporaryDirectory() as path:
            files = Path(path)
            form = packets(files)[1][1]
            record = files / "LifeH.json"
            row = form["runs"][0]
            row["observed"] = False
            record.write_text(json.dumps(form))
            with redirect_stdout(StringIO()) as output:
                self.assertEqual(life.main(["--digest", str(record)]), 0)
            self.assertEqual(output.getvalue().strip(), life.base.form_digest(form))
            for key in ("campaign_digest", "life_rehearsal_digest"):
                row["comparison_sha256"] = form[key]
                record.write_text(json.dumps(form))
                with redirect_stderr(StringIO()) as error, self.assertRaises(SystemExit) as invalid:
                    life.main(["--digest", str(record)])
                self.assertEqual(invalid.exception.code, 2)
                self.assertIn("comparison_sha256 reuses a completed form", error.getvalue())

    def test_both_long_histories_need_time_for_interviews(self):
        with tempfile.TemporaryDirectory() as path:
            form = packets(Path(path))[0][1]
            for run in form["runs"]:
                intervals = run["intervals"]
                if len(intervals) > 1:
                    intervals[-1]["start_utc"] = intervals[-2]["end_utc"]
            checks = life.base.Review()
            life.inspect(checks, form)
            self.assertEqual(sum("no pause" in issue for issue in checks.issues), 2)

    def test_joint_review_checks_repeated_returns_even_in_a_short_study(self):
        with tempfile.TemporaryDirectory() as path:
            root = Path(path)
            waves = packets(root)[:1]
            life_s = waves[0][1]
            first = life_s["runs"][0]["intervals"][0]
            first["cold_restores"] = 2
            for end, status in (("02:00:00", "targets_unmet"), ("04:00:00", "human_review_required")):
                first["end_utc"] = "2001-01-01T" + end + "Z"
                (root / "LifeS.sha256").write_text(life.base.form_digest(life_s))
                report = life.review(waves, root)
                self.assertEqual(report["status"], status)
                self.assertEqual(report["qualification"], "unverified")
                self.assertEqual(report["life_stages"][0]["logged_active_seconds"], 479*3600)

    def test_each_long_replicate_names_the_missing_restore_half(self):
        with tempfile.TemporaryDirectory() as path:
            form = packets(Path(path))[1][1]
            rows = [r for r in form["runs"] if r["study"] in ("town", "continuity")]
            self.assertEqual(len(rows), 4)
            for row in rows:
                intervals = row["intervals"]
                for period in intervals:
                    period["cold_restores"] = 0
                middle = len(intervals) // 2
                # Duplicates on the opposite side cannot cover the missing half.
                for end, keep in ((0, middle), (middle, middle - 1)):
                    intervals[keep]["cold_restores"] = 2
                    checks = life.base.Review()
                    life.inspect(checks, form)
                    self.assertEqual(len(checks.issues), 1)
                    self.assertIn(f"hours {25*end}–{25*(end+middle)}", checks.issues[0])
                    intervals[keep]["cold_restores"] = 0
                for i in (middle - 1, middle):
                    intervals[i]["cold_restores"] = 1
                checks = life.base.Review()
                life.inspect(checks, form)
                self.assertEqual(checks.issues, [])

    def test_custody_records_cannot_cross_arms_as_evidence(self):
        with tempfile.TemporaryDirectory() as path:
            files = Path(path)
            waves = packets(files)
            campaign, studies = waves[1]
            for target, prior, field in ((campaign, waves[0][1], "recall_sha256"),
                                         (studies, waves[0][0], "comparison_sha256")):
                row = target["runs"][0]
                original = row[field]
                for payload in (json.dumps(prior, indent=2).encode(), life.base.form_digest(prior).encode()):
                    row[field] = sha256(payload).hexdigest()
                    (files / row[field]).write_bytes(payload)
                    studies["campaign_digest"] = life.base.form_digest(campaign)
                    (files / "H.sha256").write_text(studies["campaign_digest"])
                    (files / "LifeH.sha256").write_text(life.base.form_digest(studies))
                    with self.assertRaisesRegex(ValueError, field + " reuses"):
                        life.review(waves, files)
                row[field] = original

    def test_last_supplemental_recall_controls_start_of_both_arms(self):
        with tempfile.TemporaryDirectory() as path:
            waves = packets(Path(path))
            checks = life.base.Review()
            checks.inspect(waves[0][0])
            life.inspect(checks, waves[0][1])
            self.assertEqual(checks.last_rehearsal_recall.isoformat(), "2001-02-02T00:00:00+00:00")
            for form in waves[1]:
                form["runs"][0]["intervals"][0]["start_utc"] = "2001-02-02T00:00:00Z"
            checks.inspect(waves[1][0])
            life.inspect(checks, waves[1][1])
            self.assertEqual(len(checks.issues), 2, checks.issues)

    def test_coverage_duration_and_outcomes(self):
        with tempfile.TemporaryDirectory() as path:
            form = packets(Path(path))[0][1]
            runs = form["runs"]
            long = runs[-1]
            for row, k, value in ((runs[1], "consecutive_dates", 29), (runs[5], "years_away", 9),
                                  (long["intervals"][-1], "active_seconds", 89999),
                                  (long["intervals"][-1], "agency", 3),
                                  (long["intervals"][3], "fun", 2),
                                  (long, "mandatory_grind_minutes", 1),
                                  (long, "recall_utc", "2001-02-01T23:59:59Z"),
                                  (long, "continuity", False)):
                old = row[k]
                row[k] = value
                checks = life.base.Review()
                life.inspect(checks, form)
                self.assertTrue(checks.issues, k)
                row[k] = old
            for interval in long["intervals"][6:]:
                interval["cold_restores"] = 0
            for interval in long["intervals"][:4]:
                interval["agency"] = 3
            checks = life.base.Review()
            life.inspect(checks, form)
            self.assertEqual(len(checks.issues), 2)

    def test_low_ratings_are_limited_per_run_and_per_stage(self):
        def issues(waves):
            checks = life.base.Review()
            life.inspect_waves(checks, waves)
            return checks.issues, checks.ratings

        def low(wave, campaign_runs, life_runs):
            """Lower the first rating of whole runs, then renew the digests that bind them."""
            for form, count in zip(wave, (campaign_runs, life_runs)):
                rows = [r for r in form["runs"] if len(r["intervals"]) > 3][:count]
                self.assertEqual(len(rows), count)
                for row in rows:
                    for period in row["intervals"]:
                        period.update(fun=5, agency=5)
                    row["intervals"][0]["fun"] = 2

        with tempfile.TemporaryDirectory() as path:
            def fresh(s, h=(0, 0)):
                waves = packets(Path(path))
                low(waves[0], *s)
                low(waves[1], *h)
                rehearsal, studies = waves[0]
                studies["campaign_digest"] = life.base.form_digest(rehearsal)
                waves[1][0]["rehearsal_digest"] = studies["campaign_digest"]
                waves[1][1].update(campaign_digest=life.base.form_digest(waves[1][0]),
                                   life_rehearsal_digest=life.base.form_digest(studies))
                return waves

            found, ratings = issues(fresh((0, 0)))
            self.assertEqual(found, [])
            totals = [ratings[s][1] + ratings["Life" + s][1] for s in "SH"]
            self.assertEqual(totals, [88, 336])
            # The largest passing counts, 2% of 88 and of 336, and one more in each stage.
            self.assertEqual([2 * n // 100 for n in totals], [1, 6])
            for s, h, failed in (((1, 0), (0, 0), []), ((0, 1), (4, 2), []),
                                 ((1, 1), (0, 0), ["S 2 of 88"]), ((0, 0), (5, 2), ["H 7 of 336"])):
                with self.subTest(s=s, h=h):
                    found, _ = issues(fresh(s, h))
                    self.assertEqual([x.split(" ratings")[0] for x in found], failed)
            # Hour 100 is inside the 300-hour run, so its final score does not cover it.
            form = fresh((0, 0))[0][1]
            row = form["runs"][-1]
            self.assertEqual([p["hour"] for p in row["intervals"]].index(100), 3)
            for at, expected in ((2, 0), (3, 1)):
                row["intervals"][at]["agency"] = 2
                checks = life.base.Review()
                life.inspect(checks, form)
                self.assertEqual(len(checks.issues), expected, checks.issues)
                row["intervals"][at]["agency"] = 4

    def test_retained_cells_need_one_latest_candidate_and_sample(self):
        with tempfile.TemporaryDirectory() as path:
            files = Path(path)

            def blob(data):
                digest = sha256(data).hexdigest()
                (files / digest).write_bytes(data)
                return digest

            earlier, impact, sample = map(blob, (b"earlier candidate", b"impact report", b"rerun sample"))
            kept = dict(candidate_sha256=earlier, impact_sha256=impact, reruns=0)

            def check(rehearsal, studies):
                studies["campaign_digest"] = life.base.form_digest(rehearsal)
                for label, form in (("S", rehearsal), ("LifeS", studies)):
                    (files / (label + ".sha256")).write_text(life.base.form_digest(form))
                return life.review([(rehearsal, studies)], files)

            rehearsal, studies = packets(files)[0]
            rehearsal["repairs"] = dict(sample_sha256=sample, cells={"adventurer/mundane": dict(kept)})
            studies["repairs"] = dict(sample_sha256=sample, cells={"month/1": dict(kept)})
            self.assertEqual(check(rehearsal, studies)["status"], "human_review_required")
            # The earlier manifest, the report and the sample are retained evidence.
            for digest in (earlier, impact, sample):
                body = (files / digest).read_bytes()
                (files / digest).unlink()
                with self.assertRaisesRegex(ValueError, "missing or empty"):
                    check(rehearsal, studies)
                (files / digest).write_bytes(body)
            row = studies["repairs"]["cells"]["month/1"]
            row["impact_sha256"] = None
            self.assertIn("without an impact report", " ".join(check(rehearsal, studies)["issues"]))
            row.update(impact_sha256=impact, reruns=3)
            self.assertIn("more than 2 reruns", " ".join(check(rehearsal, studies)["issues"]))
            row.update(candidate_sha256=rehearsal["candidate_sha256"], reruns=1)
            with self.assertRaisesRegex(ValueError, "not repeated"):
                check(rehearsal, studies)
            row["impact_sha256"] = None
            self.assertEqual(check(rehearsal, studies)["issues"], [])
            studies["repairs"]["sample_sha256"] = blob(b"another sample")
            with self.assertRaisesRegex(ValueError, "different rerun samples"):
                check(rehearsal, studies)
            studies["repairs"] = dict(sample_sha256=sample, cells={"month/2": dict(kept)})
            with self.assertRaisesRegex(ValueError, "not a cell"):
                check(rehearsal, studies)
            for form in (rehearsal, studies):
                form["repairs"]["cells"] = {life.cell_name(r): dict(kept) for r in form["runs"]}
            self.assertIn("no run on the latest candidate", " ".join(check(rehearsal, studies)["issues"]))

    def test_no_changed_or_malformed_assignment(self):
        with tempfile.TemporaryDirectory() as path:
            form = packets(Path(path))[0][1]
            for waves in (None, [], [(form, None)], [None], [(form,)]):
                with self.assertRaises(ValueError):
                    life.review(waves, Path(path))
            with self.assertRaisesRegex(ValueError, "artifacts"):
                life.review([(form, form)], None)
            row = form["runs"][0]
            for obj, key, value in ((form, "source", "sample"), (form, "runs", form["runs"][:-1]),
                                    (row, "study", "month"), (row, "replicate", True),
                                    (row, "os", "Linux"), (row, "observed", 1),
                                    (row["intervals"][0], "hour", 2.0),
                                    (row["intervals"][0], "start_utc", row["intervals"][0]["end_utc"])):
                old = obj[key]
                obj[key] = value
                with self.assertRaises(ValueError, msg=key):
                    life.inspect(life.base.Review(), form)
                obj[key] = old


class MotionDraws(unittest.TestCase):
    seed = bytes(range(32))

    @staticmethod
    def spans(run, step=18000):
        origin = datetime.fromisoformat(run["intervals"][0]["start_utc"][:-1])
        rows = []
        for interval in run["intervals"]:
            start = datetime.fromisoformat(interval["start_utc"][:-1])
            end = datetime.fromisoformat(interval["end_utc"][:-1])
            wall = (start - origin) // timedelta(microseconds=1)
            duration = interval["active_seconds"]
            for tick in range(0, duration, step):
                length = min(duration - tick, step) * 10**6
                if tick + step >= duration:
                    wall = (end - origin) // timedelta(microseconds=1) - length
                rows.append((wall, wall + length))
                wall += length + 5_012_345
        return rows

    def test_frozen_draws_both_waves(self):
        s, h = [life.motion_plan(stage, self.seed) for stage in ("S", "H")]
        key = ("campaign", "adventurer", "mundane", "DH", "Windows", 1)
        self.assertEqual(s[key][:3], (13554, 7296, 954))
        self.assertEqual(h[key][:3], (4519, 4850, 11388))
        self.assertNotEqual(life.motion_plan("H", bytes(32))[key], h[key])
        # Force a rejected draw (too rare to cover by enumerating seeds).
        with patch.object(life, "sha256") as digest:
            digest.return_value.digest.return_value = b"\xff" * 32
            digest.side_effect = lambda data: digest.return_value if digest.call_count == 1 else sha256(data)
            retried = life.motion_plan("S", self.seed)
            self.assertEqual(digest.call_count, 161)
            self.assertEqual(json.loads(digest.call_args_list[1][0][0][32:]),
                             ["S123.v1", "S", *key, 1, 1])
            self.assertEqual(retried[key][1:], s[key][1:])
        plans = list(s.values()) + list(h.values())
        self.assertEqual(len(set(plans)), 34)
        self.assertTrue(all(0 <= offset <= 17700 for plan in plans for offset in plan))
        self.assertEqual([sum(map(len, plan.values())) for plan in (s, h)], [160, 640])
        windows = sum(2 + (len(plan) == 60) for plan in plans)
        self.assertEqual((windows, windows * 2 * 5), (71, 710))
        for bad in (True, self.seed[:31], bytearray(self.seed)):
            with self.assertRaises(ValueError):
                life.motion_plan("S", bad)
        with tempfile.TemporaryDirectory() as path:
            waves = packets(Path(path))
            long = [row for pair in waves for form in pair for row in form["runs"]
                    if row["intervals"][-1]["hour"] >= 100]
            timelines = {row["run_id"]: self.spans(row) for row in long}
            expected = life.motion_fragments(waves, self.seed, timelines)
            self.assertEqual(len(expected), 34)
            self.assertEqual(sum(map(len, expected.values())), 800)
            self.assertEqual(sum(b-a for rows in expected.values() for _, a, b in rows), 800*300*10**6)
            old = long[-1]["run_id"]
            long[-1]["run_id"] = "11" * 8
            with self.assertRaisesRegex(ValueError, "long run"):
                life.motion_fragments(waves, self.seed, timelines)
            timelines[long[-1]["run_id"]] = timelines.pop(old)
            actual = life.motion_fragments(waves, self.seed, timelines)
            self.assertEqual(actual[long[-1]["run_id"]], expected[old])
            long[-1]["observed"] = False
            with self.assertRaisesRegex(ValueError, "targets unmet"):
                life.motion_fragments(waves, self.seed, timelines)

    def test_restore_opportunities_follow_active_spans_per_checkpoint(self):
        with tempfile.TemporaryDirectory() as path:
            campaign, studies = packets(Path(path))[0]
        for run in (campaign["runs"][0], studies["runs"][7], studies["runs"][-1]):
            periods = run["intervals"]
            offsets = (0,) * (periods[-1]["hour"] // 5)
            spans = self.spans(run)
            # The second interval has one maximal span per five hours,
            # and all of its pauses fall outside sampled footage.
            row = periods[1]
            count = (row["hour"] - periods[0]["hour"]) // 5
            row["cold_restores"] = count
            expected = life._fragments(periods, offsets, spans)
            self.assertEqual(len(expected), len(offsets))
            row["cold_restores"] += 1
            with self.assertRaisesRegex(ValueError, "cold restores"):
                life._fragments(periods, offsets, iter(spans))
            # An additional real interruption between draws is sufficient
            # for consistency. It still cannot establish a verified return.
            index = periods[0]["hour"] // 5
            start, end = spans[index]
            cut = start + 600*10**6
            more = spans[:index] + [(start, cut), (cut + 1, end + 1)] + spans[index+1:]
            self.assertEqual(life._fragments(periods, offsets, more), expected)

    def test_split_draws_and_boundaries_against_full_scan(self):
        with tempfile.TemporaryDirectory() as path:
            run = packets(Path(path))[0][1]["runs"][-1]
        offsets = (17700, 0) * 30
        spans = self.spans(run, 100)
        periods = run["intervals"]
        expected = []
        for block, offset in enumerate(offsets):
            active = 0
            start = (block*18000 + offset) * 10**6
            stop = start + 300 * 10**6
            for a, b in spans:
                after = active + b-a
                lo, hi = max(active, start), min(after, stop)
                if lo < hi:
                    expected.append((block+1, a + lo-active, a + hi-active))
                active = after
        self.assertEqual(len(expected), 180)
        self.assertEqual(life._fragments(periods, offsets, iter(spans)), tuple(expected))
        # A single span can include the end of one draw and the start of the next.
        full = self.spans(run, 36000)
        draw = life._fragments(periods, offsets, full)
        self.assertEqual(draw[0][2], draw[1][1])
        self.assertEqual(len(draw), 60)
        for invalid in ([], full[:-1], full + [full[-1]], [(False, full[0][1])],
                        [(0, 1.0)], [(0, 0)], [(0, 1), *full], [(-1, 0)],
                        [(0, full[0][1]+1)], [(0, full[0][1]-1), *full[1:]],
                        [(1, full[0][1]+1), *full[1:]],
                        [*full[:-1], (full[-1][0]-1, full[-1][1]-1)],
                        [full[0], (full[0][1], full[0][1]+1), *full[1:]]):
            with self.assertRaises(ValueError):
                life._fragments(periods, offsets, invalid)

    def test_guest_at_the_quay_during_recovery(self):
        """Scripted control only. Exercise the actual subsystem oracles together."""
        if __package__:
            from . import m7_recovery as recovery, test_m7_culture_discovery as culture
            from . import test_m7_services as services, test_m7_guest_quest as quest
        else:
            import m7_recovery as recovery, test_m7_culture_discovery as culture
            import test_m7_services as services, test_m7_guest_quest as quest
        with tempfile.TemporaryDirectory() as path:
            run = packets(Path(path))[0][0]["runs"][-1]
        self.assertEqual(run["magic"], "widespread")
        offsets = life.motion_plan("S", self.seed)[life.assignment(run)]
        wall = self.spans(run)
        cut = offsets[0] * 10**6 + 83_334
        pause = 3_700_001
        split = [(0, cut), (cut + pause, wall[0][1] + pause), *wall[1:]]
        actual = life._fragments(run["intervals"], offsets, split)
        self.assertEqual(actual[:2], ((1, cut-83_334, cut),
                                      (1, cut+pause, cut-83_334+pause+300_000_000)))

        # The pause follows dispatch during hitstop. No local ticks elapse
        # while restoring. Use the first subsequent eligible direction.
        actor = recovery.State()
        for tick, delta in enumerate(recovery.STEPS[:5]):
            actor = recovery.advance(actor, tick, delta, tick == 3, 0)
        self.assertEqual((actor.phase, actor.expires, actor.credit), (3, 5, 1))
        clinic = services.Clinic.stocked(services.ALL).set_permits(services.ALL, services.ALL)
        visit = clinic.quote("Ada", 1, 0, services.VISIT)
        events = [(1, "Ada", "adopt", "first_bowl", "offer_guest"),
                  (2, "Ada", "grant", "lodging", "inn"),
                  (3, "Ada", "reject", "first_bowl", None)]
        # First-bowl choices alone never secure a room.
        self.assertFalse(culture.replay(events[:1])[1])
        patrol = quest.Machine(high=1, opened=True, occupied=True)
        rows = tuple(quest.Row(i, "completed" if i % 2 else "start", i//2+1)
                     for i in range(1, 15))
        quest.check_cut(patrol, rows, 8)
        for replayed in range(len(events)+1):
            choices, grants = culture.replay(events + events[:replayed])
            self.assertIsNone(culture.suggestion(choices, "Ada", "river"))
            self.assertEqual(grants, {("Ada", "inn")})
            routes, remaining = culture.pilgrimage(services.ALL, road=True, waystone=False,
                                                   lodging=("Ada", "inn") in grants,
                                                   lanterns=1, chosen="road")
            self.assertEqual((routes, remaining), ({"road"}, 0))
            # A revoked pack loses all pending writes. The native terminal
            # still retires its one old claim, even on hidden occurrences.
            for visible in (0, 1, 0x1555, 0x2aaa, 0x3fff):
                expired, _, _ = quest.guest(patrol, rows, visible, revoked=True)
                self.assertEqual(expired, quest.Machine(high=8, opened=True, releases=1))
            # Both border permissions again look identical after restore.
            # The stale quote must still fail, without consuming stock.
            reopened = clinic.set_permits(services.ALL, ()).set_permits(services.ALL, services.ALL)
            self.assertEqual(reopened.fill(visit), (reopened, None))
            resumed = actor
            for tick, delta in enumerate(recovery.STEPS[5:], 5):
                resumed = recovery.advance(resumed, tick, delta, False, 4)
            self.assertEqual((resumed.accepted, resumed.credit), ((5, 3, 4), 0))
            approved = reopened.quote("Ada", 2, 0, "ordinary care")
            settled, receipt = reopened.fill(approved)
            self.assertEqual((settled.dressings, settled.earnings), (0, 4))
            self.assertEqual(settled.fill(approved), (settled, receipt))


if __name__ == "__main__":
    unittest.main()
