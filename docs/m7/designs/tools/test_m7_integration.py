"""Research inputs must stay attached to real work and owned exit evidence."""
import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from . import m7, m7_fieldbook, m7_focus, m7_integration as bridge, m7_work
else:
    import m7, m7_fieldbook, m7_focus, m7_integration as bridge, m7_work


class IntegrationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.index = m7_work.WorkIndex()
        cls.rows = cls.index.integration
        cls.packages, _, cls.scenarios, _, cls.exits = m7.parse()

    def build(self, **overrides):
        args = dict(packages=self.packages, scenarios=self.scenarios, exits=self.exits)
        return bridge.build(m7, **{**args, **overrides})

    def test_original_research_inventory(self):
        records = bridge._table(bridge.DATA / "sources.tsv", "type path briefs support")
        research = sorted(path for kind, path, _, _ in records if kind == "research")
        self.assertEqual(len(research), 613)
        # Identify the historical file set independently of the mutable owner assignments.
        self.assertEqual(hashlib.sha256("\n".join(research).encode()).hexdigest(),
                         "8a58a92c396cb84ed80fac9b6c6816821d44ead02f3cc0433e30c4f1fe8a8d12")
        # No package of D2 is in the register. Its rows were priced anew and add no requirements from the research.
        self.assertEqual(len({r["design"] for r in self.rows.values()}), 43)
        self.assertEqual(len(self.rows), 294)
        self.assertEqual(sum(bool(row["passages"]) for row in self.rows.values()), 264)
        self.assertEqual(len((bridge.DATA / "passages.tsv").read_text().splitlines()) - 1, 600)
        self.assertEqual(sum(len(r["scenarios"]) for r in self.rows.values()), 349)
        self.assertEqual(len({s for r in self.rows.values() for s in r["scenarios"]}), 109)
        self.assertEqual(sum(len(r["groups"]) for r in self.rows.values()), 19)
        self.assertEqual(len({s for r in self.rows.values() for s in r["timings"]}), 108)

    def test_all_publications_match_the_live_obligations(self):
        manifest = json.loads((m7.D / "m7-manifest.json").read_text())
        self.assertEqual(self.rows, manifest["integration"])
        register = (m7.D / "m7-integration.md").read_text()
        self.assertEqual(register, bridge.render(manifest))
        self.assertEqual(register.count('<a id="work-'), len(self.rows))
        catalog = {r["id"]: r["implementation"] for r in m7_fieldbook.work_catalog() if "implementation" in r}
        self.assertEqual(catalog.keys(), self.rows.keys())
        for key, row in self.rows.items():
            self.assertEqual(row["design"], self.index.designs[key]["path"])
            self.assertEqual(row["modules"], catalog[key]["tests"])
            self.assertEqual(row["passages"], catalog[key]["passages"])
            self.assertEqual(row["design"], catalog[key]["design"])
            self.assertEqual(row["scenarios"], catalog[key]["scenarios"])
            self.assertEqual(row["timings"], catalog[key]["timings"])
            self.assertEqual(row["groups"], catalog[key]["groups"])
            self.assertEqual(set(catalog[key]["tasks"]), {"Integration", "Regression", "Recovery"})

    def test_all_estimates_reconcile_with_package_briefs_and_original_inventory(self):
        manifest = json.loads((m7.D / "m7-manifest.json").read_text())
        prior = {k: v["original_days"] for k, v in sorted(self.packages.items())}
        self.assertEqual(hashlib.sha256(json.dumps(prior).encode()).hexdigest(),
                         "0a39fef2ab3919a821b9ebb7cd06b205571fe9efe9c21725c5c958064d414ad9")
        rev = manifest["estimate_revision"]
        self.assertEqual([rev[k] for k in ("affected_packages", "original_owner_days", "build_days",
                                          "verification_days", "revised_owner_days")],
                         [294, 2008.0, 720.0, 586.0, 3314.0])
        prices = (m7.D / "m7-estimates.md").read_text()
        self.assertEqual(prices, bridge.render_estimates(manifest))
        self.assertEqual(prices.count('<a id="estimate-'), 411)
        catalog = {r["id"]: r for r in m7_fieldbook.work_catalog()}
        for key, pkg in self.packages.items():
            self.assertEqual(pkg["baseline_days"], catalog[key]["days"])
            self.assertEqual(pkg["baseline_days"], pkg["original_days"] + pkg["build_days"] + pkg["verification_days"])
            self.assertEqual(key in self.rows, pkg["baseline_days"] > prior[key])
            brief = self.index.lookup(key)["package"]
            for name in ("baseline_days", "original_days", "build_days", "verification_days", "estimate_basis"):
                self.assertEqual(pkg[name], manifest["packages"][key][name])
                self.assertEqual(pkg[name], brief[name])
            if key in self.rows:
                info = catalog[key]["implementation"]
                self.assertEqual([info[k] for k in ("prior", "build", "verify", "basis")],
                                 [prior[key], pkg["build_days"], pkg["verification_days"], pkg["estimate_basis"]])

    def test_estimates_reject_missing_duplicate_off_grid_and_unexplained_costs(self):
        rows = (bridge.DATA / "estimates.tsv").read_text().splitlines()
        key, old, build, verify, basis = rows[1].split("\t")
        with TemporaryDirectory() as folder:
            path = Path(folder) / "estimates.tsv"
            for bad, message in [
                ([], "Missing M7 estimates"), ([rows[1]] * 2, "duplicate"),
                (["\t".join((key, old, "0.25", verify, basis))], "half-days"),
                (["\t".join((key, old, build, "0", basis))], "plan days"),
                (["\t".join((key, old, build, verify, "-"))], "scope"),
            ]:
                path.write_text("\n".join([rows[0], *bad, *rows[2:]]))
                with self.subTest(message=message), self.assertRaisesRegex(SystemExit, message):
                    m7.load_estimates({k: v.copy() for k, v in self.packages.items()}, path)

    def test_active_prices_assignments_and_phase_transfers(self):
        manifest = json.loads((m7.D / "m7-manifest.json").read_text())
        prices = bridge.render_estimates(manifest)
        register = bridge.render(manifest)
        jobs = manifest["delivery"]["jobs"]
        self.assertEqual(jobs.keys(), self.packages.keys() | manifest["parts"].keys())
        self.assertEqual(prices.count("(m7-delivery.md#job-"), len(jobs))
        self.assertEqual(register.count("(m7-delivery.md#job-"), len(self.rows))
        for key, job in jobs.items():
            href = f"(m7-delivery.md#job-{key.lower()})"
            slots = [job["lead"], *(h["slot"] for h in job["helpers"])]
            crew = " + ".join(f"{job['stage']}{n:02d}" for n in slots)
            expected = f"[{job['planned_days']:.1f}]{href} | {crew} | {job['total_float']:.1f} |"
            if key in self.packages:
                expected = f"| {job['coordination_days']:.1f} | " + expected
            self.assertIn(expected, prices)
            if key in self.rows:
                expected = f"[{job['planned_days']:g} d]{href} · {crew}"
                if job["helpers"]:
                    expected += f" · {job['coordination_days']:g} d coordination"
                self.assertIn(expected, register)
        # The early parts of R3, I20 and Q7 shift 5 days into A at no new cost.
        rows = [line.split(" | ") for line in prices.splitlines() if line.startswith("| M7-")]
        self.assertEqual(len(rows), len(m7.PHASES))
        self.assertEqual(rows[0][6:10], ["5.0", "5.5", "165.0", "38"])
        self.assertEqual(rows[-1][6:10], ["0.0", "2.5", "44.5", "206"])
        totals = [sum(float(row[i].replace(",", "")) for row in rows) for i in range(5, 9)]
        self.assertEqual(totals, [3314, 0, 20.5, 3334.5])
        self.assertIn("4,001.4 owner-days", prices)

    def test_float_includes_parallel_ties_and_only_charges_finish_join_tail(self):
        edges, phase = self.index._edges, self.index.phase
        manifest = json.loads((m7.D / "m7-manifest.json").read_text())
        rev = manifest["estimate_revision"]
        self.assertEqual([rev[k]["days"] for k in ("original_critical_path", "original_priced_critical_path",
                                                  "priced_critical_path")], [136, 137.5, 239.5])
        windows = m7.precedence_windows(edges, phase, self.packages)
        self.assertEqual(windows, rev["precedence_windows"])
        zero = {k for k, row in windows.items() if row["total_float"] == 0}
        self.assertEqual(zero, set(manifest["baseline_critical_path"]["chain"]) |
                         {"D6", "O10", "Q8", "FM1", "FM6", "AK1", "ST3", "NV2", "PR2", "I20.capture"})
        self.assertEqual(len(zero & self.packages.keys()), 36)
        for key, preds in m7.release_barriers(edges, phase).items():
            self.assertGreaterEqual(windows[key]["total_float"], 0)
            for pred in preds:
                self.assertLessEqual(windows[pred]["earliest_finish"], windows[key]["earliest_start"])
        # Delay just ED12, to the day D3's own work ends. That work can overlap, with only the last half-day gated.
        late = {k: v.copy() for k, v in self.packages.items()}
        late["ED12"]["baseline_days"] += windows["D3"]["earliest_finish"] - windows["ED12"]["earliest_finish"]
        after = m7.precedence_windows(edges, phase, late)
        self.assertEqual(after["D3"]["earliest_finish"], after["ED12"]["earliest_finish"] + 0.5)
        self.assertEqual(after["D3"]["earliest_finish"], windows["D3"]["earliest_finish"] + 0.5)
        self.assertEqual(after["L36"]["earliest_finish"], 243)

    def test_campaign_has_an_owner_for_each_offline_comparison(self):
        campaign = (m7.D / "m7-campaign.md").read_text().split('id="research-visits"')[1].split('id="qualification"')[0]
        for study in m7_fieldbook.studies():
            match, = [line for line in campaign.splitlines() if "](" + study["href"] + ")" in line]
            self.assertIn("m7-integration.md#work-", match)

    def test_owned_checkpoint_does_not_inherit_an_earlier_subset(self):
        self.assertEqual(self.rows["LC9"]["scenarios"]["S108"], ["S · 62", "final · 62"])
        self.assertNotIn("B1 · 7", self.rows["I19"]["scenarios"]["S14"])
        self.assertEqual(self.rows["LC7"]["scenarios"]["S116"], ["S · 61"])
        self.assertIsNone(self.index.lookup("R3.mobile")["integration"])
        self.assertEqual(self.index.lookup("UX5a")["integration"], self.index.lookup("UX5")["integration"])
        self.assertIn("physics_core_v2/P4", self.rows["D3"]["timings"])
        self.assertNotIn("procgen_core_v2/P4", self.rows["D3"]["timings"])

    def test_focused_suites_and_detached_briefs(self):
        report = m7_focus.select(["LC9", "LC9", "R3.mobile"])
        self.assertEqual(report["designs"]["D44"]["implementation"], {"LC9": self.rows["LC9"]["modules"]})
        self.assertFalse(report["designs"]["D3"]["implementation"])
        self.assertLessEqual(set(self.rows["LC9"]["modules"]), set(report["modules"]))
        brief = self.index.lookup("LC9")
        brief["integration"]["scenarios"]["S108"].clear()
        self.assertTrue(self.index.lookup("LC9")["integration"]["scenarios"]["S108"])

    def test_reject_removed_clause_and_foreign_checkpoint(self):
        key = "LC9"
        for field, before, after, reason in (
                ("specification", "**Integration**", "", "Integration"),
                ("done_when", "**Regression**", "", "Regression"),
                ("verification_and_fallback", "**Recovery**", "", "Recovery"),
                ("verification_and_fallback", "#work-lc9", "#work-lc8", "misdirected"),
                ("verification_and_fallback", "[S108,", "[S1,", "no owned")):
            edited = dict(self.packages[key])
            edited[field] = edited[field].replace(before, after)
            with self.subTest(field=field, after=after), self.assertRaisesRegex(ValueError, reason):
                self.build(packages={**self.packages, key: edited})

    def test_reject_missing_reverse_link(self):
        changed = dict(self.scenarios["S108"])
        changed["checks"] = changed["checks"].replace("#work-lc9", "#work-lc8")
        with self.assertRaisesRegex(ValueError, "S108 inconsistent"):
            self.build(scenarios={**self.scenarios, "S108": changed})

    def test_reject_unowned_sources_and_ambiguous_measurements(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp)
            for file in ("sources.tsv", "timings.tsv", "passages.tsv"):
                (path / file).write_bytes((bridge.DATA / file).read_bytes())
            for name, edit, reason in [
                    ("sources.tsv", lambda s: s.replace("\tREADME.md\tED7\t-", "\tREADME.md\t-\t-"), "unowned"),
                    ("sources.tsv", lambda s: s.replace("\tREADME.md\t", "\t../README.md\t"), "invalid"),
                    ("passages.tsv", lambda s: s.replace("Velocity through a switch", "Unassigned change"), "missing or ambiguous"),
                    ("timings.tsv", lambda s: s + s.splitlines()[1] + "\n", "duplicate"),
                    ("timings.tsv", lambda s: s.rsplit("\n", 2)[0] + "\n", "missing timing")]:
                file = path / name
                original = file.read_text()
                file.write_text(edit(original))
                with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                    self.build(data=path)
                file.write_text(original)

