"""Read-only M7 lookup, source locations and evidence boundaries."""
from io import StringIO
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from . import m7, m7_i20, m7_work
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7
    import m7_i20
    import m7_work


class WorkLookupTests(unittest.TestCase):
    def test_audit_rejects_missing_or_ambiguous_package_criteria(self):
        plan = m7.D / "m7-plan.md"
        source = plan.read_text(encoding="utf-8")
        row = next(line for line in source.splitlines() if '<a id="pkg-d0">' in line)
        for criterion, verify in (
            ("Build. Pass.", "Check."),
            ("Build. **Done when** Pass. **Done when** Again.", "Check."),
            ("Build. **Done when** Pass.", "Check. **Done when** Again."),
            ("Build. `**Done when**` Pass.", "Check."),
            ("Build. <!-- **Done when** --> Pass.", "Check."),
            ("   **Done when** Pass.", "Check."),
            ("Build. **Done when**   ", "Check."),
            ("Build. **Done when** Pass.", " <!-- Check. --> "),
        ):
            replacement = f'| **D0** | M7-A | <a id="pkg-d0"></a>{criterion} | 3.0 | Baseline | {verify} |'
            with self.subTest(row=replacement), patch.object(Path, "read_text", return_value=source.replace(row, replacement)):
                with self.assertRaisesRegex(SystemExit, "D0 needs"):
                    m7.parse()

    def test_handoff_requires_signed_evidence_before_h(self):
        for key in ("L32", "L33", "L34", "L35", "L36"):
            self.assertIn(m7.BEFORE_H, self.index.lookup(key)["guidance"])
        self.assertNotIn(m7.BEFORE_H, self.index.lookup("D0")["guidance"])
        for term in ("L32", "S108", "both arms", "63 and 64", "S125", "H.ready"):
            self.assertIn(term, m7.BEFORE_H)

    def test_d0_requires_release_evidence_for_pending_inputs(self):
        plan = self.index.lookup("D0")["package"]
        self.assertIn(f"cargo --locked xtask --locked verify-m6-handoff --tag {m7.M6_TAG}", plan["specification"])
        self.assertIn("m6_0_3_0_contract.lock", plan["specification"])
        for term in (*m7.M6_PENDING_GATES, "tag commit", "lock digest", "qualified fallback"):
            self.assertIn(term, plan["done_when"])

    def test_i20_parent_matches_calculator_and_exit_11(self):
        plan = self.index.lookup("I20.capture")["package"]
        dh, dl = (m7_i20.CAPS_NS[tier] for tier in ("DH", "DL"))
        self.assertIn(f"U ≤ {dh[0] // 1000}/{dl[0] // 1000} µs", plan["done_when"])
        for text in (plan["done_when"], m7.parse()[-1]["11"]["focus"]):
            self.assertIn(f"F_cap = {dh[1] // 1000}/{dl[1] // 1000} µs", text)
            self.assertIn("F ≤ min(F_cap, max(U − 300 µs, 0.65 × U))", text)
        self.assertIn("Uniform", plan["verification_and_fallback"])

    def test_source_index_is_replaced_on_reuse_and_is_not_required_for_validation(self):
        raw = {}
        first = m7.parse(sources=raw)
        self.assertEqual(first, m7.parse())
        keys = set(raw)
        self.assertEqual(len(keys), 46)  # plan, acceptance and 44 design documents
        locations = {path: [n for n, _ in rows] for path, rows in raw.items()}
        raw[Path("obsolete.md")] = []
        raw[m7.D / "m7-plan.md"][0][1].clear()
        self.assertEqual(m7.parse(sources=raw), first)
        self.assertEqual({path: [n for n, _ in rows] for path, rows in raw.items()}, locations)
        self.assertTrue(raw[m7.D / "m7-plan.md"][0][1])

    @classmethod
    def setUpClass(cls):
        read = Path.read_text

        def live(path, *args, **kwargs):
            if path.name in ("m7-schedule.md", "m7-manifest.json"):
                raise AssertionError(f"Lookup read derived file {path}")
            return read(path, *args, **kwargs)

        with patch.object(Path, "read_text", live):
            cls.index = m7_work.WorkIndex()

    def test_all_ids_keep_exact_sources_edges_and_charged_effort(self):
        ids = [*self.index.phase, *m7.SLICES]
        self.assertEqual(len(set(ids)), 411 + 75 + 34)  # packages, interfaces and slices
        files = {}

        def line(path, n):
            if path not in files:
                files[path] = (m7.D / path).read_text(encoding="utf-8").splitlines()
            return files[path][n - 1]

        for name in ids:
            with self.subTest(name=name):
                report = self.index.lookup(name)
                node = m7.SLICES.get(name, name)
                parent = node.split(".")[0]
                plan = report["package"]
                self.assertEqual(plan["id"], parent)
                self.assertEqual(report["phase"], self.index.phase[node])
                self.assertEqual(plan["record"], f"m7-plan.md#pkg-{parent.lower()}")
                raw = line("m7-plan.md", plan["line"])
                cells = [cell.strip() for cell in m7.split_table_cells(raw)]
                self.assertEqual(cells[2], f'<a id="pkg-{parent.lower()}"></a>{plan["specification"]} '
                                           f'**Done when** {plan["done_when"]}')
                self.assertEqual(cells[5], plan["verification_and_fallback"])
                for field in ("specification", "done_when", "verification_and_fallback"):
                    self.assertEqual(plan[field], self.index.packages[parent][field])
                design = plan["design"]
                self.assertIn(f"[{parent}](../../{plan['record']})", line(design["path"], design["line"]))
                projection = report["five_owner_projection"]
                self.assertTrue(projection["historical"])
                self.assertEqual(projection["package"], parent)
                self.assertEqual(projection["end_day"] - projection["start_day"], plan["baseline_days"])
                req = report["requires"]
                internal = {k for k, v in self.index.children.items() if node in v}
                self.assertEqual(internal, {*req["packages"], *req["interfaces"], *req["slices"].values(),
                                            *req["barriers"].get("spike", [])})
                handoffs = report["interface_handoffs"]
                self.assertEqual(set(handoffs), (internal | {node}) & m7.PARTS.keys())
                self.assertEqual(bool(handoffs), bool(report["handoff_model"]))
                self.assertIn("unverified", m7_work.render(report))
                self.assertEqual(json.loads(json.dumps(report))["id"], name)
                if name in m7.PARTS:
                    self.assertEqual(report["provides"], m7.PARTS[name][2])
                    self.assertFalse(report["receipts"] or report["exits"] or report["spike"])
                    self.assertFalse(self.index.receipt_checks(name))
                else:
                    if name in m7.SLICES:
                        self.assertEqual(self.index.receipt_checks(name), self.index.receipt_checks(parent))
                    package = self.index.packages[parent]
                    self.assertLessEqual(set(package["applicable_exits"]), report["exits"].keys())
                    self.assertEqual(set(package["scenarios"]), {s for s, row in report["receipts"].items()
                                                                if "owner" in row["roles"].values()})
                for key, row in {**report["receipts"], **report["exits"]}.items():
                    self.assertEqual(m7.unbold(line(report["register"], row["line"]).split("|")[1].strip()), key)

    def test_cross_track_aliases_share_the_documented_package(self):
        aliases = {
            "D4b": "CR1", "R3b": "CR1", "WL1c": "CR3", "O15b": "CR4",
            "SC6": "ST1", "ED8": "ST2", "ED9": "ST3", "AK11": "ST4",
            "DCC1": "ST5", "ED10": "ST7", "UX13": "ST8", "ED11": "PX6",
        }
        for name, parent in aliases.items():
            with self.subTest(name=name):
                source = self.index.source(parent)
                self.assertEqual(self.index.source(name), dict(source, id=name))
                package = self.index.lookup(parent)
                self.assertRegex(package["package"]["specification"], rf"\b{name}\b")
                brief = self.index.lookup(name)
                self.assertEqual(brief["kind"], "slice")
                self.assertIn(parent, brief["scope"])
                for key in ("focus", "impact"):
                    self.assertEqual(brief[key].split()[-1], name)
                for key in ("node", "package", "requires", "consumers", "receipts", "exits", "five_owner_projection",
                            "delivery", "planned_days", "release_hold"):
                    self.assertEqual(brief[key], package[key], key)

    def test_private_builds_are_not_early_game_acceptance(self):
        for key in ("D0", "D1", "D2", "D3", "ED12", "ED13", "ED14", "I11", "R3.mobile"):
            info = self.index.lookup(key)
            self.assertIn("#first-shipping-build", info["guidance"][-1])
            self.assertIn("ED12, ED13 and ED14", info["guidance"][-1])
        for key in ("D4", "D5"):
            self.assertLessEqual({"ED12", "ED13", "ED14"}, set(self.index.lookup(key)["requires"]["packages"]))
        # A ragdoll falls on D3's props. A response of the body to a touch steps D2's group.
        self.assertIn("D3", self.index.lookup("D4")["requires"]["packages"])
        self.assertIn("D2", self.index.lookup("D5")["requires"]["packages"])
        for key in ("ED12", "ED13", "ED14", "D3", "D1"):
            info = self.index.lookup(key)
            join = info["finish_joins"]["D3"]
            self.assertEqual(join["requires"], ["ED12", "ED13", "ED14"])
            self.assertEqual(join["rerun"], "D1")
            self.assertIn("Rerun D1 on all five integrated game links", m7_work.render(info))
        self.assertFalse(self.index.lookup("D2")["finish_joins"])
        self.assertIn("ST1", self.index.lookup("ST7")["requires"]["packages"])

    def test_handoffs_use_release_graph_and_all_earliest_direct_starts(self):
        index = self.index
        jobs = index.delivery["jobs"]
        for key, (phase, _, _) in m7.PARTS.items():
            with self.subTest(key=key):
                report = index.lookup(key)
                row = report["interface_handoffs"][key]
                parent = key.split(".")[0]
                self.assertEqual(row, index.lookup(parent)["interface_handoffs"][key])
                self.assertEqual((row["phase"], row["parent"]), (phase, parent))
                start, ready = jobs[key]["start"], jobs[key]["end"]
                self.assertEqual((row["start_day"], row["lead"]), (start, jobs[key]["lead"]))
                self.assertEqual(ready - start, {"Q7.first_pair": 1.5}.get(key, 0.5))
                self.assertEqual(row["planned_days"], ready - start)
                for dep in index._edges[key]:
                    self.assertLessEqual(jobs[dep]["end"], start)
                self.assertEqual(row["ready_day"], ready)
                starts = sorted((jobs[k]["start"], k) for k in report["consumers"])
                first = starts[0][0]
                self.assertLessEqual(ready, first)
                self.assertLessEqual(first, jobs[parent]["start"])
                self.assertEqual(row["first_consumer_start_day"], first)
                self.assertEqual(row["first_consumers"], [k for start, k in starts if start == first])
                self.assertIn(f"{key} · M7-{phase} · slot {row['stage']}{row['lead']:02d} · start day {start} · "
                              f"ready day {ready}", m7_work.render(report))

    def test_cross_phase_handoffs_are_separate_from_parent_assignments(self):
        for key in ("I20.capture", "ED3.schema"):
            with self.subTest(key=key):
                report = self.index.lookup(key)
                row = report["interface_handoffs"][key]
                parent = self.index.lookup(row["parent"])["delivery"]
                self.assertLess(row["ready_day"], parent["start"])
                text = m7_work.render(report)
                self.assertIn("Paid interface", text)
                self.assertNotIn("Zero duration", text)
                self.assertIn(f"on day {row['first_consumer_start_day']} · {' '.join(row['first_consumers'])}", text)
                self.assertIn(f"included in {row['parent']}", text)
        capture = self.index.lookup("I20.capture")["interface_handoffs"]
        self.assertIn("I20.capture", capture["R3.mobile"]["first_consumers"])
        self.assertEqual(capture["I20.capture"], self.index.lookup("I11")["interface_handoffs"]["I20.capture"])

    def test_active_assignments_match_the_catalog_and_preserve_direct_effort(self):
        if __package__:
            from . import m7_fieldbook
        else:
            import m7_fieldbook
        catalog = {r["id"]: r for r in m7_fieldbook.work_catalog()}
        jobs = self.index.delivery["jobs"]
        self.assertEqual(catalog.keys(), jobs.keys())
        self.assertEqual(sum(r["days"] or 0 for r in catalog.values()), 3302)
        self.assertEqual(sum(catalog[k]["planned_days"] for k in self.index.packages), 3321.5)
        self.assertEqual(sum(j["effort"] for j in jobs.values()), 3321.5)
        self.assertEqual(sum(j["coordination_days"] for j in jobs.values()), 19.5)
        self.assertEqual(sum(bool(j["split"]) for j in jobs.values()), 28)
        for key, job in jobs.items():
            with self.subTest(key=key):
                brief = self.index.lookup(key)
                text = m7_work.render(brief)
                for row in (brief, catalog[key]):
                    self.assertEqual(row["delivery"], job)
                    self.assertEqual(row["planned_days"], job["planned_days"])
                    self.assertEqual(row["delivery_record"], "m7-delivery.md#job-" + key.lower())
                    self.assertEqual(row["release_hold"], brief["release_hold"])
                self.assertIn("Active 8/30/4", text)
                self.assertIn(brief["release_hold"], text)
                self.assertNotIn("Five-owner", text)
                self.assertIn(f"lead slot {job['stage']}{job['lead']:02d} · days [{job['start']:g}, {job['end']:g})", text)
                if job["split"]:
                    self.assertIn(job["split"]["lead_work"], text)
                    self.assertIn(job["split"]["merge_check"], text)
                    for h in job["helpers"]:
                        self.assertIn(f"Helper slot {job['stage']}{h['slot']:02d} · days [{h['start']:g}, {h['end']:g}) · {h['work']}", text)
        self.assertIn("34 working days", catalog["LC8"]["release_hold"])
        self.assertIn("S108", catalog["LC9"]["release_hold"])
        self.assertEqual(catalog["L32"]["release_hold"], m7.BEFORE_H)

    def test_delivery_stays_lazy_for_source_and_solver_users(self):
        index = m7_work.WorkIndex()
        index.source("D1")
        index.receipt_checks("D1")
        self.assertNotIn("delivery", vars(index))
        self.assertIs(index.delivery, index.delivery)

    def test_interfaces_slices_and_prerequisite_types(self):
        lookup = self.index.lookup
        mobile = lookup("R3.mobile")
        self.assertEqual((mobile["phase"], mobile["package"]["phase"]), ("A", "B1"))
        # A trial behind a flag needs nothing of M6. R3's own springs do.
        self.assertEqual(mobile["requires"]["external_m6"], [])
        self.assertIn("A8", lookup("R3")["requires"]["external_m6"])
        self.assertIn("I11", mobile["consumers"])
        # The early piece asks whether a phone can have one response. Mobile-Low's springs come with R3 itself.
        self.assertIn("Mobile-High", mobile["provides"])
        self.assertIn("The springs follow with R3", mobile["provides"])
        self.assertIn("basic ML/ungated-MH recoil", lookup("R3")["package"]["specification"])
        self.assertIn("m7-d7-", lookup("D1")["package"]["design"]["path"])
        self.assertIn("m7-d11-", lookup("I20.capture")["package"]["design"]["path"])
        self.assertEqual(lookup("WS5")["node"], "WS3")
        self.assertEqual(lookup("UX5a")["receipts"], lookup("UX5")["receipts"])
        self.assertIn("T17a", lookup("UX5a")["requires"]["external_m6"])
        self.assertEqual(lookup("M12.water_query")["m6_support"], ["H1a", "W2"])
        self.assertIn("Y1", lookup("R1")["m6_support"])
        self.assertIn("Y3", lookup("R1")["requires"]["external_m6"])
        self.assertIn("Additional M6 evidence to review · J1 J1c J1d Y1", m7_work.render(lookup("R1")))
        self.assertEqual(lookup("UX6")["requires"]["slices"]["UX5a"], "UX5")
        self.assertIn("D1", lookup("D7")["requires"]["barriers"]["spike"])
        self.assertIn("L37.packet", lookup("O17")["requires"]["barriers"]["landing scene.rs"])
        self.assertEqual(lookup("L32")["requires"]["release"], ["A.receipt", "H.ready"])

    def test_receipt_checks_include_both_fixture_and_required_result_links(self):
        read = Path.read_text
        register = m7.D / m7_work.REGISTER
        original = read(register, encoding="utf-8")
        updated = original.replace("\n| S10 | ", "\n| S10 | [Fixture](tools/test_m7_pose_join.py) ", 1)

        def live(path, *args, **kwargs):
            return updated if path == register else read(path, *args, **kwargs)

        with patch.object(Path, "read_text", live):
            index = m7_work.WorkIndex()
        before = self.index.receipt_checks("I11")["S10"]
        self.assertEqual(index.receipt_checks("I11")["S10"],
                         dict(line=before["line"], modules=["test_m7_pose_join", *before["modules"]]))

    def test_receipt_and_rerun_boundaries(self):
        lookup = self.index.lookup
        # Clothes start at B1. I11's receipt has none, and it repeats its poses for S16 when they arrive.
        self.assertNotIn("A", lookup("I11")["exits"]["4"]["checkpoints"])
        self.assertIn("B1", lookup("L4")["exits"]["9"]["checkpoints"])
        self.assertEqual(lookup("I11")["receipts"]["S16"]["phases"], ["B1", "B2"])
        self.assertIn("S14", lookup("I18")["exits"]["7"]["checkpoints"]["A"])
        self.assertNotIn("7", lookup("I19")["exits"])
        # Phones have no springs before R3 brings them, so Exit 7 comes again with it.
        self.assertEqual(lookup("R3")["exits"]["7"]["checkpoints"], {"B1": ["S12"]})
        self.assertNotIn("59", lookup("CR2")["exits"])
        self.assertEqual(lookup("R15")["receipts"]["S16"]["phases"], ["B2"])
        self.assertEqual(lookup("D10")["receipts"]["S20"]["phases"], ["C", "F"])
        self.assertNotIn("S20", lookup("NW1")["receipts"])
        self.assertEqual(lookup("AK8")["receipts"]["S22"]["fixtures"], {"G": ["S9"]})
        self.assertFalse(lookup("UX5a")["receipts"]["S22"]["fixtures"])
        self.assertEqual(lookup("FD1")["receipts"]["S82"]["role"], "rerun")
        self.assertEqual(lookup("NW4")["exits"]["28"]["checkpoints"], {"final": ["S39", "S47"]})
        self.assertEqual(lookup("NW5")["exits"]["28"]["checkpoints"], {"final": ["S39"]})
        self.assertEqual(lookup("ST8")["receipts"]["S90"]["phases"], ["R", "S"])
        self.assertEqual(lookup("CG7")["receipts"]["S40"]["phases"], ["M", "N", "O", "P"])
        self.assertEqual(lookup("SO6")["receipts"]["S40"]["phases"], ["O", "P"])
        self.assertEqual(lookup("CR2")["receipts"]["S78"]["fixtures"], {"S": ["S91"]})

    def test_living_campaigns_briefs_link_the_spike_and_dated_owners(self):
        lookup = self.index.lookup
        spike = lookup("LC0")["spike"]
        self.assertEqual(spike["disposition_exit"], "11")
        self.assertEqual(set(spike["consumers"]), {f"LC{i}" for i in range(1, 18)})
        for key in ("LC0", *spike["consumers"]):
            with self.subTest(package=key):
                brief = lookup(key)
                self.assertIn("m7-d44-", brief["package"]["design"]["path"])
                if key != "LC0":
                    self.assertIn("LC0", brief["requires"]["barriers"]["spike"])
                    self.assertIn("S107.Q from LC0, ED7 and GK0", m7_work.render(brief))
                    self.assertLessEqual({"ED7", "GK0"}, set(brief["requires"]["release"])
                                         | set(brief["requires"]["packages"]))

        # Check each provider independently. Repeating its fixture at S108 does
        # not make it a direct owner of qualification, or move its start to Q.
        for sid, dates, keys in (
            ("S101", "R S", "LC1 SL7 GP6 PL5 IM6 SO7 WS4 OB6 UX11 PX3"),
            ("S101", "S", "MD2 NW1 NW2"),
            ("S102", "R S", "LC2 FD5 IS4 GP3 PR2 PL4 OB4 IS5 SL3 SL5"),
            ("S102", "S", "MD2 MD3 IS8 SC5 NW1 NW2 WS1"),
            ("S103", "R S", "LC3 BI9 BS1 NV2 AI2 WS2 SO1 OB6 PL3 PX4 IS4"),
            ("S103", "S", "MD3 LC5 NW1 NW2"),
            ("S104", "R S", "LC4 SO7 PR3 SL6 NV1 NV2 SL3 IM4 CG2 NV4"),
            ("S104", "S", "NV5 NW1 NW2"),
            ("S105", "R S", "LC5 BS6 BS1 WS2 BS2 WK0 BI7 OB4 PL1 IM4 FD1 CR0 SL3"),
            ("S105", "S", "CR2 NW1 NW2"),
            ("S106", "R S", "LC6 IM6 NV2 PX4 SL3 SL5 OB5 SO7 PL1 WS4"),
            ("S106", "S", "NV5 NW1 NW2"),
            ("S107", "Q R S", "LC0 ED7 GK0"),
            ("S107", "R S", "LC7 LC8 ST3 NW4"),
            ("S107", "S", "MD2 MD3 MD4 SC4 ST6 PX6 LC1 LC2 LC3 LC4 LC5 LC6 NW1 NW2"),
            ("S108", "S final", "LC9 NW1 NW2 NW4 NW5 SC5 ST7 IS8 NV5 CB6 BS3 PX6 UX3 UX6 UX12 NV3 ST8 WS1 ED5 PX5"),
        ):
            for key in keys.split():
                with self.subTest(package=key, case=sid):
                    brief = lookup(key)
                    roles = brief["receipts"][sid]["roles"]
                    self.assertEqual(roles, dict.fromkeys(dates.split(), "owner"))
                    eid = "62" if sid == "S108" else "61"
                    runs = brief["exits"][eid]["checkpoints"]
                    self.assertEqual([p for p, tests in runs.items() if sid in tests], dates.split())
        cases = [f"S{i}" for i in (*range(101, 108), *range(109, 117))]
        for key, role, sources in (("LC5", "rerun", ["S103", "S105", "S107", "S113", "S114", "S115"]),
                                   ("CR2", "rerun", ["S105", "S113", "S114"]), ("NV5", "owner", ["S104", "S106", "S111"]),
                                   ("SC5", "owner", ["S102", "S109"]), ("NW1", "owner", cases),
                                   ("NW2", "owner", cases), ("WS1", "owner", ["S102"])):
            receipt = lookup(key)["receipts"]["S108"]
            self.assertEqual(receipt["roles"], {"S": role, "final": role})
            self.assertEqual(receipt["via"], {"S": sources, "final": sources})

    def test_locale_owners_and_reruns_stay_distinct(self):
        for key in ("UX3", "UX6", "NV3"):
            brief = self.index.lookup(key)
            self.assertEqual(brief["receipts"]["S108"]["owner_source"], "extension")
            self.assertEqual(brief["exits"]["62"]["checkpoints"], {"S": ["S108"], "final": ["S108"]})
        for key, source in (("UX6", "extension"), ("NV3", "register")):
            receipts = self.index.lookup(key)["receipts"]
            self.assertEqual(receipts["S76"]["owner_source"], source)
            self.assertEqual(receipts["S76"]["roles"], {"Q": "owner"})
            self.assertEqual(receipts["S77"]["via"], {"S": ["S76"]})
        acting = self.index.lookup("NV3")["receipts"]
        self.assertEqual(acting["S120"]["roles"], {"Q": "owner"})
        self.assertEqual(acting["S125"]["roles"], {"S": "rerun", "final": "rerun"})
        self.assertEqual(acting["S125"]["via"], {"S": ["S120"], "final": ["S120"]})

    def test_phase_specific_live_inputs_are_visible_in_their_register(self):
        lookup = self.index.lookup
        for sid, key, begins in (
            ("S9", "I8", "A"), ("S12", "I5", "A"), ("S17", "I2", "A"),
            ("S17", "D5", "A"), ("S17", "I5", "A"), ("S17", "D2", "A"), ("S18", "WL4", "E"),
            ("S22", "O4", "B1"), ("S29", "FM9", "F"), ("S31", "O12", "G"),
            ("S28", "R13", "F"), ("S38", "L3", "L"), ("S70", "CR2", "S"), ("S78", "SC5", "S"),
            ("S35", "WL13", "J"), ("S39", "MD3", "final"), ("S39", "NW5", "final"), ("S48", "M9", "Q"),
            ("S51", "SL2", "R"), ("S56", "WL5", "R"), ("S57", "IM5", "R"),
            ("S65", "PX3", "R"), ("S71", "ED7", "S"), ("S74", "M5", "S"),
            ("S75", "SC2", "Q"), ("S78", "IS3", "S"), ("S82", "WK0", "R"),
            ("S86", "ED6", "S"), ("S91", "NW2", "R"), ("S93", "MD1", "S"),
            ("S84", "IM5", "S"), ("S85", "FD3", "R"), ("S85", "PR2", "R"),
            ("S85", "M9", "R"), ("S85", "IM5", "S"), ("S93", "AI2", "R"),
            ("S94", "UX3", "Q"), ("S96", "OB1", "Q"), ("S71", "GP6", "S"),
            ("S95", "UX5", "Q"), ("S99", "ST7", "S"), ("S100", "NW1", "S"),
            ("S39", "VX4", "L"), ("S39", "HI9", "final"), ("S39", "PX5", "final"),
            ("S98", "VX4", "R"), ("S98", "PX5", "R"), ("S100", "HI9", "S"),
        ):
            with self.subTest(scenario=sid, owner=key):
                row = lookup(key)["receipts"][sid]
                self.assertEqual([p for p in row["phases"] if row["roles"][p] == "owner"][0], begins)
        self.assertEqual(lookup("D2")["exits"]["6"]["checkpoints"]["A"], ["S17"])
        self.assertEqual(lookup("CG5")["receipts"]["S47"]["phases"], ["P"])
        self.assertNotIn("S86", lookup("CG5")["receipts"])
        self.assertEqual(lookup("UX1")["receipts"]["S37"]["phases"], ["L", "Q", "R"])
        self.assertEqual(lookup("AK4")["receipts"]["S31"]["fixtures"]["G"], ["S5", "S13", "S16", "S24"])

    def test_fresh_runs_are_distinct_from_reviewing_earlier_receipts(self):
        work = self.index.lookup
        self.assertEqual(work("D10")["exits"]["14"]["checkpoints"], {"C": ["S20"]})
        self.assertNotIn("14", work("BI1")["exits"])
        self.assertEqual(work("FM9")["exits"]["14"]["checkpoints"], {"H": ["S21"]})
        self.assertEqual(work("D10")["receipts"]["S20"]["via"], {"C": ["S18"], "F": ["S28"]})
        self.assertIn("C rerun via S18 (repeat S18 S19)", m7_work.render(work("D10")))
        self.assertEqual(work("I11")["receipts"]["S16"]["roles"],
                         {"B1": "rerun", "B2": "rerun"})
        self.assertEqual(work("O2")["receipts"]["S15"]["phases"], ["B1", "B2"])
        self.assertEqual(work("O12")["receipts"]["S15"]["owner_source"], "extension")
        self.assertEqual(work("O13")["receipts"]["S15"]["phases"], ["B2"])
        self.assertEqual(work("O5")["receipts"]["S15"]["phases"], ["B2"])
        self.assertEqual(work("CC1")["receipts"]["S80"]["phases"], ["R"])
        self.assertEqual(work("Q21")["exits"]["11"]["checkpoints"], {"B1": ["S22"]})
        self.assertEqual(work("UX5")["exits"]["11"]["reviews"], {"final": {"S22": ["K"]}})
        self.assertIn("S16", work("L30")["exits"]["30"]["reviews"]["N"])
        for key, sid in (("NW2", "S100"), ("ST8", "S100"), ("WS5", "S89"),
                         ("FM8", "S23"), ("FM8", "S28"), ("HI9", "S81")):
            self.assertIn(sid, work(key)["receipts"])

    def test_every_fresh_run_belongs_to_the_package_and_checkpoint(self):
        _, _, scenarios, _, exits = m7.parse()
        for key, receipts in self.index.receipts.items():
            for eid, row in self.index.exits[key].items():
                for p, ids in row["checkpoints"].items():
                    self.assertIn(p, m7.due_phases(eid, exits[eid]["due"]))
                    for sid in ids:
                        self.assertIn(p, m7.due_phases(sid, scenarios[sid]["due"]))
                        self.assertIn(p, receipts[sid]["roles"])
                for p, refs in row["reviews"].items():
                    for sid, prior in refs.items():
                        self.assertEqual((p, sid), {"11": ("final", "S22"), "30": ("N", "S16")}[eid])
                        self.assertTrue(set(prior) <= set(receipts[sid]["phases"]))

    def test_unknown_or_ambiguous_input_is_not_a_package(self):
        for key in ("", "W10", "UX5b", "D01", "S3", "G1", "R3.Mobile", "D0,D1", "D0 ", "A.receipt",
                    "SC06", "ed8", "ED11 v2", "DCC2", "UX13a", ["D0"], {"name": "D0"}, None, False):
            for resolve in (self.index.lookup, self.index.source, self.index.receipt_checks):
                with self.subTest(key=key, method=resolve.__name__):
                    with self.assertRaisesRegex(ValueError, "Unknown M7 work ID"):
                        resolve(key)

    def test_lookup_cannot_modify_the_next_package_or_its_slice(self):
        original = self.index.lookup("UX5a")
        report = self.index.lookup("UX5")
        report["requires"]["release"].clear()
        report["package"]["design"].clear()
        report["receipts"]["S22"]["roles"].clear()
        report["exits"].clear()
        self.assertEqual(self.index.lookup("UX5a"), original)

    def test_lookup_detaches_all_mutable_evidence_and_shared_contracts(self):
        def clear_nested(value):
            if isinstance(value, dict):
                for child in value.values():
                    clear_nested(child)
                value.clear()
            elif isinstance(value, list):
                for child in value:
                    clear_nested(child)
                value.clear()

        for key in ("D3", "I11", "R3.mobile", "D1", "LC0", "ED12", "D10", "M12.water_query"):
            with self.subTest(key=key):
                before = json.dumps(self.index.lookup(key))
                clear_nested(self.index.lookup(key))
                self.assertEqual(json.dumps(self.index.lookup(key)), before)

    def test_invalid_batch_never_schedules_earlier_inputs(self):
        with patch.object(m7_work.m7_staffing, "compare") as compare, \
                patch.object(sys, "stdout", new_callable=StringIO) as out, \
                patch.object(sys, "stderr", new_callable=StringIO):
            with self.assertRaises(SystemExit):
                m7_work.main(["D0", "invalid", "--json"])
            compare.assert_not_called()
            self.assertFalse(out.getvalue())

    def test_batch_preserves_order_duplicates_and_every_brief(self):
        names = ["UX5a", "I20.capture", *self.index.phase, *m7.SLICES]
        reports = [self.index.lookup(name) for name in names]
        for options, expected in (
            ([], "\n\n".join(map(m7_work.render, reports))),
            (["--json"], json.dumps(reports, indent=2, ensure_ascii=False)),
        ):
            with self.subTest(options=options), patch.object(m7_work, "WorkIndex", return_value=self.index) as build:
                with patch.object(sys, "stdout", new_callable=StringIO) as output:
                    m7_work.main([*names, *options])
                build.assert_called_once_with()
                self.assertEqual(output.getvalue(), expected + "\n")

    def test_duplicate_batches_render_exact_ids_once_per_invocation(self):
        names = ["ST4", "AK11", "ED3.schema", "LC9"] * 12
        reports = [self.index.lookup(name) for name in names]
        for options, expected in (([], "\n\n".join(map(m7_work.render, reports))),
                                  (["--json"], json.dumps(reports, indent=2, ensure_ascii=False))):
            with patch.object(m7_work, "WorkIndex", return_value=self.index), \
                    patch.object(self.index, "_brief", wraps=self.index._brief) as build, \
                    patch.object(sys, "stdout", new_callable=StringIO) as output:
                m7_work.main([*names, *options])
                self.assertEqual(build.call_count, len(set(names)))
                self.assertEqual(output.getvalue(), expected + "\n")

    def test_next_batch_uses_edited_sources_and_rejects_invalid_rows(self):
        read = Path.read_text
        plan = m7.D / "m7-plan.md"
        original = read(plan, encoding="utf-8")
        anchor = '<a id="pkg-d0"></a>'
        updated = original.replace(anchor, anchor + "Updated. ")

        def live(path, *args, **kwargs):
            return updated if path == plan else read(path, *args, **kwargs)

        with patch.object(Path, "read_text", live), patch.object(sys, "stdout", new_callable=StringIO) as output:
            m7_work.main(["D0", "--json", "WS5"])
            first, second = json.loads(output.getvalue())
            self.assertEqual(first["package"]["specification"], "Updated. " + self.index.packages["D0"]["specification"])
            self.assertEqual(second["package"]["id"], "WS3")
            updated = original.replace(anchor, anchor + "**Done when** ")
            with self.assertRaisesRegex(SystemExit, "D0 needs"):
                m7_work.main(["WS5", "R3.mobile"])

    def test_cli_outside_repository(self):
        cmd = [sys.executable, "-ISB", str(Path(m7_work.__file__).resolve())]
        with TemporaryDirectory() as temp:
            data = subprocess.check_output([*cmd, "WS5", "--json"], cwd=temp)
            self.assertEqual(json.loads(data)["package"]["id"], "WS3")
            data = subprocess.check_output([*cmd, "ED3.schema", "--json"], cwd=temp)
            self.assertEqual(json.loads(data)["interface_handoffs"],
                             self.index.lookup("ED3.schema")["interface_handoffs"])
            for ids in (["S14"], ["WS5", "S14"]):
                bad = subprocess.run([*cmd, *ids, "--json"], cwd=temp, capture_output=True)
                self.assertEqual(bad.returncode, 2)
                self.assertFalse(bad.stdout)
                self.assertIn(b"Unknown M7 work ID 'S14'", bad.stderr)
            self.assertFalse(list(Path(temp).iterdir()))


if __name__ == "__main__":
    unittest.main()
