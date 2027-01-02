"""Automated tests for Sapphire M7 contracts, DAG, schedule, budgets, and links.

Run with: python3 -B designs/tools/test_m7.py -v
"""
from contextlib import redirect_stdout
from decimal import Decimal as D
from io import StringIO
import json
import math
import os
from pathlib import Path
import re
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import check_links, m7
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import check_links
    import m7


class M6PreflightTests(unittest.TestCase):
    def test_status_requires_exact_subpart_evidence(self):
        plan = """
| G1 | G1a, G1b | L (G1a, G1b) | W0 | **As built (M6 G1a):** only the first half. |
| W12 | W12a, W12b | L (W12a, W12b) | W0 | **As built (M6 W12a):** A | B **As built (M6 W12b):** landed. |
| A5 | Split | L (A5a, A5b, A5c) | A1 | **As built (M6 A5a):** one. **As built (M6 A5b):** two. |
| K3 | Removed | S | K1 | **As built (M6 P5): killed with P5, not landed.** |
| P1 | Timing | M | B6 | **As built (M6 P1):** code. **Not done by this row yet:** probes. |
| A7 | Motion | M | A5 | **As built (M6 A7):** not killed. |
| A8 | Motion | M | A5 | **As built (M6 A8):** partially implemented. |
| W10 | Screen reflections | L | W9 | |
| W10 | Other table | |
"""
        expected = {
            "G1b": "partial", "W12b": "as-built marker", "A5": "partial", "K3": "killed",
            "P1": "review", "A7": "as-built marker", "A8": "partial", "W10": "pending",
        }
        self.assertEqual(m7.m6_input_statuses(plan, set(expected)), expected)
        with self.assertRaisesRegex(SystemExit, "Missing M6 input N14"):
            m7.m6_input_statuses(plan, {"N14"})
        with self.assertRaisesRegex(SystemExit, "Duplicate M6 input"):
            m7.m6_input_statuses(plan + plan, {"G1b"})

    def test_missing_pin_never_reads_head_as_evidence(self):
        head = "a" * 40
        missing = m7.subprocess.CalledProcessError(1, "git", stderr="missing")
        with patch.object(m7.subprocess, "check_output", side_effect=[head, missing]) as run:
            with self.assertRaisesRegex(SystemExit, f"{m7.M6} unavailable.*{head}"):
                m7.verify_engine("engine", m7.M6_IDS)
            self.assertEqual(run.call_count, 2)
            self.assertIn("--no-lazy-fetch", run.call_args.args[0])

    def test_preflight_is_distinct_from_release_handoff(self):
        plan = ("| A1 | Clip | S | B6 | **As built (M6 A1):** implemented. |\n"
                "| N14 | Spike | M | Y1 | |\n| W10 | Reflections | L | W9 | |")
        blobs = {"docs/m6-plan.md": plan}
        for rel, line in m7.M6_SOURCE_PINS:
            blobs[rel] = blobs.get(rel, "") + line + "\n"

        def read_git(cmd, **kwargs):
            if cmd[-1] == "HEAD":
                return "a" * 40
            if cmd[-1] == m7.M6 + "^{commit}":
                return m7.M6
            self.assertTrue(cmd[-1].startswith(m7.M6 + ":"))
            return blobs[cmd[-1].split(":", 1)[1]]

        ids = {"A1", "W10", "N14"}
        with patch.object(m7.subprocess, "check_output", side_effect=read_git), redirect_stdout(StringIO()) as out:
            m7.verify_engine("engine", ids)
            self.assertIn("Release handoff unverified", out.getvalue())
            self.assertIn("pending gates ['N14', 'W10']", out.getvalue())
            for old, new, error in (
                ("implemented.", "killed.", "killed"),
                ("implemented.", "partial.", "partial"),
                ("Y1 | |", "Y1 | **As built (M6 N14):** landed. |", "pending gate mismatch"),
            ):
                blobs["docs/m6-plan.md"] = plan.replace(old, new)
                with self.assertRaisesRegex(SystemExit, error):
                    m7.verify_engine("engine", ids)
            blobs["docs/m6-plan.md"] = plan
            rel, line = m7.M6_SOURCE_PINS[0]
            blobs[rel] = "// " + line
            with self.assertRaisesRegex(SystemExit, "source pin drift"):
                m7.verify_engine("engine", ids)


class M7SpecificationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.packages, cls.gates, cls.scenarios, cls.invariants, cls.exits = m7.parse()
        cls.edges, cls.phase, cls.typed, cls.external = m7.graph(cls.packages, cls.gates, cls.scenarios)

    def test_reference_lists_are_lossless(self):
        self.assertEqual(m7.expand("O2 to O5, O8"), ["O2", "O3", "O4", "O5", "O8"])
        self.assertEqual(m7.expand("T17a T17b AN4a SC3.idl"), ["T17a", "T17b", "AN4a", "SC3.idl"])
        for text in ("", "D1,", "D1, typo", "D1–D5, D4", "D1–I3", "D4–D2", "D1–D999999999",
                     "D1-D3", "D1a", "D01", "D1.bad.part", "D1, Baseline"):
            with self.subTest(text=text), self.assertRaises(SystemExit):
                m7.expand(text)

    def test_register_errors_are_not_masked_by_aggregate_coverage(self):
        tables = {name: list(m7.lines(name)) for name in ("m7-plan.md", "m7-acceptance.md")}
        for key, column, value, error in (
            ("D0", 3, "0.001", "Invalid days"),
            ("D0", 4, "Baseline, A1", "Baseline"),
            ("D4", 4, "A10–A12, A11", "Duplicate ID"),
            ("D1", 1, "D2–D10, M0-M12", "consumers of D1"),
            ("D1", 3, "", "Empty acceptance"),
            ("S1", 3, "I4, malformed", "owners of S1"),
            ("S6", 3, "I10 + L36", "before owner L36"),
            ("S6", 3, "I10 + D0 + I1", "extension owners"),
            ("S6", 3, "I10 + I10", "Duplicate owner"),
            ("S6", 3, "I10 + D0@L", "owner delay"),
            ("S6", 3, "I10 + I9–I11", "Duplicate owner"),
            ("S1", 3, "I4 + D5@A", "owner delay"),
            ("S1", 3, "I4 + D5@B2@A", "owner delay"),
            ("S1", 3, "I4 + D5@", "owner delay"),
            ("S1", 3, "I4 + D5, D7@A", "owner delay"),
            ("S1", 3, "I4 + D5, I500", "Unknown owner"),
            ("S1", 4, "A, B later", "Invalid due phase"),
            ("S1", 4, "A, B, B2", "Invalid due phase"),
            ("S17", 1, "A, Z", "Invalid due phase"),
            ("S17", 1, "A, H, R", "Invalid due phase"),
            ("S21", 1, "S", "before owner"),
            ("G1", 2, "", "Empty acceptance"),
            ("1", 2, "S1–S11, S8", "Duplicate ID"),
            ("2", 2, "S1, S2x", "tests of exit 2"),
            ("5", 1, "final", "Exit 5 must apply on every change"),
            # S94 still has an early receipt at Exit 59, but loses its S retest.
            ("60", 2, "S95–S100, G1–G10", "No linked exit covers S94"),
            ("61", 1, "R, S", "No linked exit covers S107 at Q"),
            ("62", 1, "S", "No linked exit covers S108 at final"),
        ):
            name = "m7-plan.md" if key in ("D0", "D4") else "m7-acceptance.md"
            rows = [row.copy() for row in tables[name]]
            next(row for row in rows if row[0].strip("*") == key)[column] = value
            def mutated_lines(filename, *, sources=None):
                self.assertIsNone(sources)
                return rows if filename == name else tables[filename]

            with self.subTest(key=key, value=value), patch.object(m7, "lines", mutated_lines):
                with self.assertRaisesRegex(SystemExit, error):
                    m7.parse()

    def test_graph_validates_resolved_producers_and_barriers(self):
        self.assertEqual(self.external, m7.M6_IDS)
        self.assertIn("AN4", self.edges["AN5"])
        for key, refs, error in (
            ("AN5", ["AN4a", "AN4"], "Duplicate producer"),
            ("D4", ["D3", "D1a"], "Unknown producer"),
            ("D4", ["D3", "I2", "A10", "A11"], "Missing inherited M6 inputs"),
            ("L1", ["C1"], "D0 must be the sole internal root.*L1"),
            ("L32", [*self.packages["L32"]["requires"], "L36"], "Dependency cycle"),
            ("D4", [*self.packages["D4"]["requires"], "L32"], "Dependency cycle"),
        ):
            changed = {**self.packages, key: dict(self.packages[key], requires=refs)}
            with self.subTest(key=key, refs=refs), self.assertRaisesRegex(SystemExit, error):
                m7.graph(changed, self.gates, self.scenarios)
        # D1 blocks D4 via its spike. This alone cannot authorize a shared-file landing.
        with patch.dict(m7.LANDINGS, example=["D1", "D4"]), self.assertRaisesRegex(SystemExit, "Hidden LANDINGS"):
            m7.graph(self.packages, self.gates, self.scenarios)
        with patch.dict(m7.PARTS, {"ZZ0.bad": ("A", "D0", "test")}), self.assertRaisesRegex(SystemExit, "Invalid early"):
            m7.graph(self.packages, self.gates, self.scenarios)

    def test_inventory_totals(self):
        self.assertEqual(len(self.packages), 411)
        core = {k: v for k, v in self.packages.items() if v["phase"] in m7.CORE_PHASES}
        exp = {k: v for k, v in self.packages.items() if v["phase"] in m7.EXPANSION_PHASES}
        self.assertEqual(len(core), 240)
        self.assertEqual(len(exp), 171)
        self.assertEqual(len({p["track"] for p in self.packages.values()}), 42)
        self.assertAlmostEqual(sum(p["baseline_days"] for p in core.values()), 1444.5)
        self.assertAlmostEqual(sum(p["baseline_days"] for p in exp.values()), 1859.0)
        self.assertAlmostEqual(sum(p["baseline_days"] for p in self.packages.values()), 3303.5)
        self.assertEqual(len(self.gates), 38)
        self.assertIn(f"for {len(self.gates)} total", self.exits["11"]["focus"])
        self.assertIn("LC0", self.exits["11"]["focus"])
        self.assertEqual(len(self.scenarios), 128)
        self.assertEqual(len(self.invariants), 10)
        self.assertEqual(len(self.exits), 66)
        self.assertEqual(len(m7.PARTS), 75)
        self.assertEqual(len(m7.M6_IDS), 46)
        self.assertNotIn("K3", m7.M6_IDS)
        self.assertEqual(m7.M6_PENDING_GATES, frozenset({"W10", "N14"}))
        self.assertEqual(m7.M6, "bed1a153d8de9b81fabaffc868fb7fb60684687b")
        self.assertEqual(len(m7.LANDINGS), 8)
        self.assertEqual(len(list(m7.SUBSYSTEMS.rglob("m7-d[0-9]*-*.md"))), 44)
        files = {p.relative_to(check_links.ROOT).as_posix()
                 for p in check_links.source_files(check_links.ROOT)}
        expected = {"README.md", "designs/luau/README.md", "designs/tools/luau_vm/README.md",
                    "designs/tools/transfer/packing.md"}
        expected.update(f"designs/m7-{name}.md" for name in
                        ("plan", "architecture", "acceptance", "capacity", "optimization", "schedule"))
        # More probe notes are allowed. Every design still goes through the scanner.
        expected.update(p.relative_to(check_links.ROOT).as_posix()
                        for p in m7.SUBSYSTEMS.rglob("m7-d[0-9]*-*.md"))
        self.assertLessEqual(expected, files)
        self.assertEqual(len(check_links.H1_EXTS), 88)
        self.assertEqual(len(set(check_links.H1_EXTS)), 88)

    def test_zero_risk_dag_hardening(self):
        self.assertEqual(m7.PARTS["ED3.schema"][0], "B1")
        self.assertIn("AN2.ink_param", self.edges["WL0"])
        self.assertNotIn("AN2", self.edges["WL0"])
        self.assertIn("AN2.ink_param", self.edges["AN2"])
        # I20's early part is a bench scene with its counts, which ED0 has no use for.
        self.assertTrue({"I20.capture", "I20"}.isdisjoint(self.edges["ED0"]))
        self.assertIn("M2.spcol_schema", self.edges["AI1"])
        self.assertIn("M9.changeset", self.edges["AI2"])
        self.assertIn("WL3.smart_slot", self.edges["CG1"])
        self.assertIn("AI5.sensory_types", self.edges["CG1"])
        self.assertIn("AI5.sensory_types", self.edges["SO1"])
        self.assertIn("CG2.keys", self.edges["SO1"])
        self.assertIn("CG2.keys", self.edges["SO2"])
        self.assertIn("WL12.schema", self.edges["BI4"])
        self.assertIn("WL13.attenuation", self.edges["AI5"])
        self.assertIn("BI8.schema", self.edges["WS1"])
        self.assertIn("BI6.sim_weather", self.edges["AI5"])
        self.assertIn("BI6.sim_weather", self.edges["CG4"])
        self.assertIn("BI6.sim_weather", self.edges["WS2"])
        self.assertIn("CG5.proposal", self.edges["SO2"])
        self.assertIn("GK0.schema", self.edges["GK0"])
        self.assertIn("GK0.schema", self.edges["MD2"])
        self.assertNotIn("GK0", self.edges["MD2"])
        self.assertLessEqual({"GK0"}, self.edges["MD4"] & self.edges["SC5"] & self.edges["SL7"])
        self.assertIn("SL2.tenure_schema", self.edges["SL2"])
        for child in ("SL3", "SL4", "SL5", "SL6", "GP3", "GP4"):
            self.assertIn("SL2.tenure_schema", self.edges[child])
            self.assertNotIn("SL2", self.edges[child])
        self.assertLessEqual({"SL2"}, self.edges["SL7"] & self.edges["SC4"])
        self.assertIn("GP2.schema", self.edges["GP2"])
        for child in ("GP3", "GP4", "GP5"):
            self.assertIn("GP2.schema", self.edges[child])
            self.assertNotIn("GP2", self.edges[child])
        self.assertLessEqual({"GP2"}, self.edges["GP6"] & self.edges["SC4"])
        self.assertIn("FD5.sensor_schema", self.edges["FD5"])
        self.assertIn("FD5.sensor_schema", self.edges["GP5"])
        self.assertNotIn("FD5", self.edges["GP5"])
        self.assertLessEqual({"FD5"}, self.edges["GP6"] & self.edges["SC4"])
        self.assertIn("SL4.civic_schema", self.edges["SL4"])
        self.assertIn("SL4.civic_schema", self.edges["GP3"])
        self.assertIn("SL5.manifest_schema", self.edges["GP5"])
        self.assertIn("SC3.idl", self.edges["MD1"])
        self.assertIn("SC3.idl", self.edges["NW1"])
        self.assertNotIn("SC3", self.edges["NW1"])
        self.assertIn("BS3.schema", self.edges["MD3"])
        self.assertIn("BS3.schema", self.edges["SC4"])
        self.assertIn("BS3.schema", self.edges["NW1"])
        self.assertNotIn("BS3.schema", self.edges["IS8"])
        self.assertIn("BS3", self.edges["IS8"])
        self.assertIn("BS3.schema", self.edges["PX7"])
        # S1 13-edge DAG hardening: newly activated early interfaces & stripped dual P.part+P deps.
        self.assertIn("L37.packet", self.edges["O12"])
        self.assertNotIn("L37", self.edges["O12"])
        self.assertIn("Q21.audio_profile", self.edges["FM5"])
        self.assertNotIn("Q21", self.edges["FM5"])
        self.assertIn("ED7.causal_trace_api", self.edges["IM3"])
        self.assertNotIn("ED7", self.edges["IM3"])
        self.assertNotIn("AK4", self.edges["NV3"])
        self.assertNotIn("SO6", self.edges["SC1"])
        self.assertIn("SL2.tenure_schema", self.edges["IS0"])
        self.assertIn("WK0.contracts", self.edges["WK0"])
        self.assertIn("WK0.contracts", self.edges["GK0.schema"])
        self.assertIn("WK0.contracts", self.edges["FD0"])
        self.assertIn("WK0.contracts", self.edges["OB0"])
        self.assertIn("CC1.save_tlv", self.edges["CC1"])
        self.assertIn("CC1.save_tlv", self.edges["WS1.wtopo_schema"])
        self.assertIn("WS1.wtopo_schema", self.edges["WS1"])
        self.assertIn("WS1.wtopo_schema", self.edges["WS2"])
        self.assertIn("WS1.wtopo_schema", self.edges["WK0.contracts"])
        self.assertIn("L33.stet_schema", self.edges["L33"])
        self.assertIn("L33.stet_schema", self.edges["L34"])
        self.assertIn("L11.skeleton_v2", self.edges["L11"])
        self.assertIn("L11.skeleton_v2", self.edges["I19"])
        self.assertIn("BS2.volume_handle", self.edges["BS2"])
        self.assertIn("BS2.volume_handle", self.edges["BS3"])
        self.assertIn("AI1.snav_v4_schema", self.edges["AI1"])
        self.assertIn("AI1.snav_v4_schema", self.edges["AI2"])
        self.assertIn("UX9.lens_schema", self.edges["UX9"])
        self.assertIn("UX9.lens_schema", self.edges["PR2"])
        self.assertIn("UX9.lens_schema", self.edges["SC2"])
        self.assertIn("IS0", self.gates)
        self.assertIn("PX0", self.gates)
        self.assertLessEqual({"CB0", "NV0", "CR0", "HI0"}, self.edges["NW1"])
        self.assertNotIn("NW1", self.edges["NW5"])
        self.assertIn("NW1", self.edges["ST6"])
        self.assertNotIn("SL7", self.edges["ST6"])
        self.assertNotIn("GP6", self.edges["ST6"])
        self.assertEqual(m7.LANDINGS["Skeleton"], ["L11.skeleton_v2", "L11", "L13"])
        self.assertEqual(m7.LANDINGS["tagged Save"], ["CC1.save_tlv", "WS1", "WK0", "NW4"])
        self.assertIn("WK0", self.edges["NW4"])
        self.assertIn("BI4.terrain_schema", self.edges["UX8"])
        self.assertNotIn("BI2", self.edges["UX8"])
        # Guard against re-introducing inverted L3/L4->L5 serializations or cross-L3 OB edges.
        for child, forbidden in (
            ("CG3", "WL2"), ("CG3", "AK6"), ("CG4", "UX5"), ("CG5", "AK4"),
            ("SO3", "AK6"), ("SO6", "AK5"), ("WS2", "SO4"), ("WS2", "CG5"),
            ("SL1", "OB4"), ("SL2", "OB4"), ("GP2", "OB4"),
        ):
            self.assertNotIn(forbidden, self.edges[child], f"Regressed edge {child} -> {forbidden}")
        self.assertNotIn("I18", self.edges["D6"])
        self.assertIn("L11", self.edges["L13"])
        self.assertLessEqual({"A10", "A11", "A12"}, m7.M6_IDS)
        self.assertEqual(m7.M6_IDS, self.external)
        self.assertNotIn("K3", self.external)
        # Verify all 19 pure-L2 early-interface handoffs and the complete edge count.
        self.assertEqual(sum(len(v) for v in self.edges.values()), 2707)
        self.assertTrue({"SC3.idl", "NW0"}.issubset(self.edges["NV2"]))
        self.assertNotIn("NW2", self.edges["NV2"])
        for part_id, consumers in (
            ("M5.traffic_pods", ("M5", "WL2", "WL12", "WS2")),
            ("WL2.crowd_flow_api", ("WL2", "WS1", "WS2", "IM3")),
            ("AN4.post_contract", ("AN4", "BI5", "UX1")),
            ("IM4.celestial_schema", ("IM4", "HI1", "HI4")),
            ("M12.water_query", ("M12", "BI1")),
            ("WL8.clipmap_schema", ("WL8", "BI1")),
            ("ED2.spline_schema", ("ED2", "HI8")),
            ("L38.reaction_schema", ("L38", "AK3")),
            ("AK4.prosody_schema", ("AK4", "UX6", "NV3")),
            ("IM1.presence_schema", ("IM1", "SL1", "SC2")),
            ("AN3.cadence_schema", ("AN3", "UX2")),
            ("IM5.morph_schema", ("IM5", "GP1")),
            ("CC2.appearance_schema", ("CC2", "PL3", "CB3", "SO4")),
            ("ED7.causal_trace_api", ("ED7", "IM3", "PX6")),
            ("O2.face_vocab", ("O2", "O10")),
            ("IM2.discourse_schema", ("IM2", "SL1", "SL4", "SL5", "SL6", "GP5")),
            ("NW4.migration_schema", ("NW4", "NW5", "PX6")),
            ("SO6.legality_schema", ("SO6", "WS1", "SC1", "PL2")),
            ("CG6.policy_schema", ("CG6", "SC1")),
        ):
            for consumer in consumers:
                self.assertIn(part_id, self.edges[consumer], f"Missing L2 handoff {consumer} <- {part_id}")

        # The 20 phase-local paths can overlap. Their sum is only a regression check.
        expected_phase_cps = {
            "A": 41.0, "B1": 50.5, "B2": 16.5, "C": 25.5, "D": 53.0, "E": 35.0, "F": 35.5,
            "G": 29.5, "I": 28.5, "J": 33.5, "K": 36.5, "L": 32.5, "M": 22.5, "N": 28.0,
            "O": 35.0, "P": 37.5, "Q": 37.5, "R": 89.5, "S": 64.0, "H": 33.5,
        }
        self.assertAlmostEqual(sum(expected_phase_cps.values()), 765.0)
        for phase_id, expected_cp in expected_phase_cps.items():
            keys = {k for k, p in self.phase.items() if p == phase_id}
            costs = {k: self.packages[k]["baseline_days"] if k in self.packages else 0.0 for k in keys}
            cp, _ = max(m7.depths(self.edges, keys, costs).values())
            self.assertAlmostEqual(cp, expected_cp, msg=f"M7-{phase_id} internal CP drifted")
        global_cp, cp_chain = m7.global_critical_path(self.edges, self.phase, self.packages)
        self.assertAlmostEqual(global_cp, 232.5, msg=f"Global CP drifted from 232.5 d: {global_cp}")
        self.assertEqual(
            cp_chain,
            [
                "D0", "I0", "D1", "D3", "I9", "R2", "I11", "A.receipt",
                "O1", "O5", "O6", "O7", "AN2", "VX4", "VX5", "ED3",
                "WK0", "UX11", "OB5", "PX1", "ST8", "LC17", "AK18", "LC9",
                "H.ready", "L32", "L33.stet_schema", "L34", "L35", "L36",
            ],
        )
        for doc in (m7.D.parent / "README.md", m7.D / "m7-plan.md", m7.D / "m7-architecture.md"):
            txt = doc.read_text(encoding="utf-8")
            self.assertRegex(txt, r"`?75`?\s+early\s+interfaces", f"{doc.name} missing 75 early interfaces")
            self.assertIn(f"{global_cp:.1f} d", txt)
        # Milestone producers must be reachable even if an unrelated edge
        # changes and the overall edge count stays constant.
        for gate, owners in {
            "I11": {"R3.mobile", "I20.capture", "Q7.first_pair"},
            "R15": {"L23"}, "FM8": {"FM9", "AN7"},
            "BT2": {"BS3", "NW2"}, "CB6": {"MD1", "NW2", "NW1", "GP2", "BT1"},
            "NV5": {"MD1", "NW2", "SL5"}, "IS8": {"MD1", "IS6", "NW2", "BS3"},
            "CG7": {"AK3", "AK4", "AK5", "AK6", "AK7", "O2", "O18", "UX5", "WL2"},
            "MD4": {"NW1", "PX6", "GK0", "MD1", "MD3"},
            "PR5": {"IM4", "IM5", "BS4", "BS5", "NW2", "SL2"},
            "NV0": {"UX5", "FM0", "UX3.text_schema"},
            "SC3.idl": {"CB0", "NV0", "NW0", "IS0"},
            "I20": {"L15", "R11"},
            "IM1": {"WK0", "OB1", "WL2"},
            "PR2": {"WK0", "SO6", "Q22"},
            "UX11": {"WK0"},
            "OB5": {"WK0", "UX11"},
            "SC4": {"ED7"},
            "O4": {"O3", "I6"},
            "SC5": {"SC4", "CB6", "IS8", "NV5"}, "PX6": {"ST7"}, "ST7": {"ST1"},
            "D4": {"D3", "ED12", "ED13", "ED14"}, "D5": {"D2", "ED12", "ED13", "ED14"},
            "I9": {"D3"},
        }.items():
            self.assertLessEqual(owners, self.edges[gate], f"Missing producer for {gate}")

        def ancestors(node):
            seen, stack = set(), list(self.edges[node])
            while stack:
                x = stack.pop()
                if x not in seen:
                    seen.add(x)
                    stack.extend(self.edges.get(x, ()))
            return seen

        sapphire_blob_producers = (
            "D7", "L31", "M2", "M9", "WL4", "WL12", "AK8", "VX4", "AI1", "UX6", "ED1", "WS1", "L33",
            "WK0", "FD0", "OB0", "BS0", "PL0", "PR0", "IM0", "UX9", "UX10", "MD0", "MD2", "GK0", "SL0", "GP0", "SC0",
            "CB0", "NV0", "NW0", "IS0", "PX0",
        )
        for producer in sapphire_blob_producers:
            self.assertIn(
                "ED3.schema",
                ancestors(producer),
                f"SapphireBlob v1 producer {producer} lacks direct or transitive closure to ED3.schema",
            )

        # Verify M7-Core (A..P) never depends on M7-Q/R/S expansion, and Q <= R <= S monotonically.
        exp_ids = {k for k, v in self.packages.items() if v["phase"] in m7.EXPANSION_PHASES}
        for k, v in self.packages.items():
            if v["phase"] in m7.CORE_PHASES and v["phase"] != "H":
                self.assertFalse(
                    self.edges[k] & exp_ids,
                    f"M7-Core package {k} illegally depends on M7-Q/R/S expansion: {self.edges[k] & exp_ids}",
                )
        rank = {"Q": 1, "R": 2, "S": 3}
        for k in exp_ids:
            for dep in self.edges[k]:
                if dep in exp_ids:
                    self.assertLessEqual(
                        rank[self.packages[dep]["phase"]],
                        rank[self.packages[k]["phase"]],
                        f"Expansion phase inversion: {k}({self.packages[k]['phase']}) -> {dep}({self.packages[dep]['phase']})",
                    )

    def test_barrier_timing_with_unknown_early_work(self):
        timing = m7.five_owner_bounds(self.edges, self.phase, self.packages)
        self.assertEqual((timing["a_path"], timing["middle_days"], timing["h_path"]), (41.0, 3142.5, 33.5))
        self.assertEqual((timing["serial"], timing["limit"], timing["beside"], timing["split"]),
                         (35.5, 20.0, 2.5, 5.5))
        self.assertEqual((timing["a_work"], timing["idle"], timing["prefix"]), (119.0, 38.5, 660.0))
        self.assertAlmostEqual(timing["zero_days"], 703.0)
        self.assertAlmostEqual(timing["bound_days"], 701.4)
        self.assertAlmostEqual(timing["bound_days"] * 1.2 / 5, 168.336)

        # Recompute A paths for independent half-day transfers. R3.mobile and I20.capture lie on a path that's five
        # and a half days shorter than A's longest. So much of them can move without making it longer, and Q7's pair.
        a = {k for k, p in self.phase.items() if p == "A"}
        middle = {k for k, p in self.phase.items() if p not in ("A", "H")}
        estimates = {k: row["baseline_days"] for k, row in self.packages.items()}
        elapsed = []
        for r in range(1 + int(2 * estimates["R3"])):
            for i in range(1 + int(2 * estimates["I20"])):
                for q in range(1 + int(2 * estimates["Q7"])):
                    costs = estimates.copy()
                    for part, half in (("R3.mobile", r), ("I20.capture", i), ("Q7.first_pair", q)):
                        costs[part] = half / 2
                        costs[part.split(".")[0]] -= half / 2
                    self.assertEqual(sum(costs.values()), 3303.5)
                    a_path = max(m7.depths(self.edges, a, costs).values())[0]
                    capacity = (sum(costs.get(k, 0) for k in a) + 4 * 9.5 + 0.5) / 5
                    elapsed.append(max(a_path, capacity) + sum(costs.get(k, 0) for k in middle) / 5 + 33.5)
        self.assertAlmostEqual(elapsed[0], timing["zero_days"])
        self.assertAlmostEqual(min(elapsed), timing["bound_days"])
        self.assertGreaterEqual(round(elapsed[-1], 2), timing["bound_days"])

    def test_exit_calendar_includes_all_receipts_once(self):
        rows = [m7.split_table_cells(row) for row in m7.exit_calendar(self.exits)
                if row.startswith(("| M7-", "| Final"))]
        self.assertEqual(len(rows), len(m7.PHASES) + 1)
        last = {}
        actual = {key: [] for key in self.exits}
        for label, interim, final in rows:
            phase = label.strip().replace("M7-", "").replace("Final", "final")
            for column in (interim, final):
                for key in re.findall(r"\d+", column):
                    self.assertNotIn(key, last)
                    actual[key].append(phase)
            for key in re.findall(r"\d+", final):
                last[key] = phase
        self.assertEqual(last.keys(), self.exits.keys())
        for key, row in self.exits.items():
            due = row["due"].split(", ")
            expected = m7.PHASES + ["final"] if key == "5" else ["B2" if p == "B" else p for p in due]
            self.assertEqual(actual[key], expected, key)
            self.assertEqual(last[key], expected[-1])
        self.assertEqual(actual["32"], ["P", "Q", "R"])
        self.assertEqual(actual["28"], ["A", "L", "final"])
        self.assertEqual(actual["61"], ["Q", "R", "S"])
        self.assertEqual(actual["62"], ["S", "final"])
        self.assertIn("(m7-capacity.md#campaign-capacity)", self.exits["61"]["focus"])
        self.assertEqual(self.exits["62"]["tests"], ["S108", *self.invariants])

    def test_release_schedule_timing(self):
        schedule = m7.render_schedule(self.packages, self.edges, self.phase, self.exits)
        self.assertLess(schedule.index("D0 preflight"), schedule.index("1. **M7-A"))
        for checkpoint, phase in enumerate("FLPS", 1):
            self.assertIn(f"`V{checkpoint}` after `M7-{phase}`", schedule)
        signoff = next(line for line in schedule.splitlines() if line.startswith("6. **M7-S"))
        for number in (47, 53, 54, 56, 58, 60, 61, 62, 64, 65, 66):
            self.assertIn("S", self.exits[str(number)]["due"].split(", "))
            self.assertRegex(signoff, rf"\b{number}\b")
        fixtures = ", ".join(f"S{i}" for i in (*range(101, 108), *range(109, 117)))
        self.assertEqual([line for line in schedule.splitlines() if line.startswith("| S108 |")],
                         [f"| S108 | {stage} | {fixtures} |" for stage in ("M7-S", "Final")])
        self.assertIn("first six-hour `S39` soak at `M7-L`", schedule)
        self.assertIn("At `M7-H`, repeat the full transition and six-hour soak", schedule)
        active, comparison = schedule.split('<a id="five-owner-comparison"></a>')
        self.assertIn("**Active schedule · 8/30/4 engineers.**", active)
        self.assertIn("**200 working days (40 weeks)**", active)
        self.assertIn("**200 working days**", active)
        self.assertIn("ED7 → GK0 → Signed content → LC8 → LC9 → H.ready", active)
        self.assertIn("**3,666.5 person-days**", active)
        self.assertIn("**3,987.6 owner-days**", active)
        self.assertIn("| **Total** | 8/30/4 | **200** | 200 | 3,303.5 | 19.5 | **3,323.0** | 4,633.0 |", active)
        self.assertIn("| **Total** | 411 | 289 | 2,007.5 | 714.5 | 581.5 | 3,303.5 | 19.5 | 3,323.0 |", schedule)
        self.assertIn("earliest day 103.5", active)
        self.assertIn("earliest day 137.5", active)
        table = active.split('<a id="phase-readiness"></a>')[1]
        rows = [line.strip("|").split(" | ") for line in table.splitlines() if line.startswith("| M7-")]
        self.assertEqual([row[0].strip() for row in rows], [f"M7-{p}" for p in m7.PHASES])
        self.assertEqual([sum(float(row[i].replace(",", "")) for row in rows) for i in (1, 2, 3)],
                         [3303.5, 19.5, 3323])
        self.assertEqual([float(row[5]) for row in rows],
                         [32, 101, 106, 106, 106, 106, 106, 106, 106, 106,
                          106, 108.5, 108.5, 108.5, 108.5, 108.5, 129.5, 164, 174.5, 200])
        self.assertEqual([(row[6].strip(), float(row[5])) for row in rows if row[6].strip() != "—"],
                         [("V1", 106), ("V2", 108.5), ("V3", 108.5), ("V4", 174.5)])
        self.assertNotIn("703 days (140.6 weeks)", active)
        self.assertNotIn("703.0 days", active)
        self.assertIn("703.0 days (140.6 weeks)", comparison)
        for value in ("132.14 weeks", "158.57 weeks", "unlevelled throughput", "140.28 weeks", "168.336 weeks",
                      "versus 723.0 FIFO", "38.5 of the same 3,303.5 owner-days",
                      "ceil((238 + 6285 + 77) / 5) = 1320",
                      "V1 on day 205, V2 on day 273.5, V3 on day 323.5, V4 on day 669"):
            self.assertIn(value, schedule)
        self.assertIn("previous schedule took 422 working days (84.4 weeks)", schedule)
        self.assertIn("adding **281.5 days**. The A foundation adds 17.5 days, B1–S adds 246.5 and H adds 17.5.", schedule)
        # The positive-price paragraph shares its bound with test_m7_positive_split.
        for value in ("matches the 1336 + 68 half-day bound", "H takes 34 days. This gives **702 days**",
                      "V1–V4 are ready on days 204.0, 272.5, 322.5 and 668.0.",
                      "S has 7 jobs with no S successor (AK20, SC10, SC11, CR5, HI9, PX7, LC9)",
                      "The R floors are day 616 with parents and day 615.5 with priced interfaces.",
                      "R on day 663.5 and 663, so neither R date is proven minimal. "
                      "They reach S on day 670 and 669.",
                      "`N14` is closed: M6 killed it unbuilt", "the `S43` repeat for Exit 30",
                      "64 checkpoints that the candidate reproduces bit for bit",
                      "`@25` `screen_reflections` and `@26` `snow_trench`",
                      f"`SapphireHostApi v{m7.HOST_API}` / `WorldHostAbi v{m7.HOST_API}`"):
            self.assertIn(value, schedule)
        # Sparse neutral ticks still append a 40-byte chain row every 3,600 ticks at 60 Hz.
        self.assertNotIn("~102 MB", schedule)

    def test_host_api_version_comes_from_the_idl(self):
        provides = m7.PARTS["SC3.idl"][2]
        self.assertIn(f"WorldHostAbi v{m7.HOST_API} / SapphireHostApi v{m7.HOST_API} (compat ", provides)
        self.assertEqual(m7.HOST_API_COMPAT[-2:], ["SapphireHostApi v5.2", "WorldHostAbi v5.2"])
        self.assertNotIn(f"SapphireHostApi v{m7.HOST_API}", m7.HOST_API_COMPAT)
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "idl.toml"
            path.write_text('# api_version = "9.9"\napi_version = "5.4"\ncompat_v5_2 = true\ncompat_v5_3 = true\n'
                            '[old]\napi_version = "5.1"\n', encoding="utf-8")
            self.assertEqual(m7.host_api_versions(path), ("5.4", ["5.3", "5.2"]))
            path.write_text('api_version = "5.4"\ncompat_v5_2 = true\n', encoding="utf-8")
            with self.assertRaisesRegex(SystemExit, "no compatibility flag for 5.3"):
                m7.host_api_versions(path)
            for version in ("6.0", "5.2"):
                path.write_text(f'api_version = "{version}"\ncompat_v5_2 = true\n', encoding="utf-8")
                with self.assertRaisesRegex(SystemExit, f"no compatible version older than {version}"):
                    m7.host_api_versions(path)
            path.write_text("[meta]\n", encoding="utf-8")
            with self.assertRaisesRegex(SystemExit, "no api_version"):
                m7.host_api_versions(path)

    def test_interfaces_name_only_real_dependents(self):
        import inspect
        for part, dropped in (("WL2.crowd_flow_api", "IM1"), ("CC1.save_tlv", "CC4"), ("WS1.wtopo_schema", "WS3")):
            self.assertNotRegex(m7.PARTS[part][2], rf"\b{dropped}\b")
            self.assertNotIn(part, self.edges[dropped])
        self.assertIn("On1s/On2s/On3s/DynamicAction", m7.PARTS["AN3.cadence_schema"][2])
        for package in ("NW1", "SC7", "SC8"):
            self.assertIn("SC3.idl", self.edges[package])
        for package in ("SC9", "SC10", "SC11"):
            self.assertNotIn("SC3.idl", self.edges[package])
        self.assertNotIn("wasmi 2.0+", inspect.getsource(m7))

    @unittest.skipUnless(hasattr(os, "fork"), "requires fork")
    @patch("threading.active_count", return_value=1)
    @patch("os.cpu_count", return_value=4)
    def test_a_killed_design_worker_is_reported_as_such(self, *_):
        import signal
        parent, real = os.getpid(), m7._check_design_chunk

        def killed(*args, **kwargs):
            if os.getpid() != parent:
                os.kill(os.getpid(), signal.SIGKILL)
            return real(*args, **kwargs)

        deferred = []
        m7.parse(_defer_design_check=deferred)
        with patch.object(m7, "_check_design_chunk", killed):
            with self.assertRaisesRegex(SystemExit, "Design coverage worker exited without a result"):
                m7.verify_design_coverage(*deferred[0], sources=None)
        with patch.object(m7, "verify_design_coverage", side_effect=lambda *a, **k: os.kill(os.getpid(), signal.SIGKILL)):
            with self.assertRaisesRegex(SystemExit, "Staffing or design worker exited without a result"):
                m7._both_staffing_summaries(self.packages, self.edges, self.phase, design_check=deferred[0])

    def test_derived_files_in_sync(self):
        manifest_path = m7.D / "m7-manifest.json"
        schedule_path = m7.D / "m7-schedule.md"
        self.assertTrue(manifest_path.is_file(), "Missing designs/m7-manifest.json")
        self.assertTrue(schedule_path.is_file(), "Missing designs/m7-schedule.md")
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        expected_manifest = m7.build_manifest(
            self.packages, self.gates, self.scenarios, self.invariants, self.exits, self.edges, self.phase, self.external
        )
        self.assertEqual(manifest, expected_manifest, "designs/m7-manifest.json drifted from contracts")
        self.assertEqual(manifest["inspected_revision"], m7.M6)
        self.assertIn("verify-m6-handoff", manifest["m6_handoff"]["verified_by"])
        self.assertEqual(manifest["m6_handoff"]["required_tag"], "v0.3.0")
        # N14 stays an input and a gate for the release review. Line 77 closes it.
        self.assertEqual(manifest["m6_pending_gates"], ["N14", "W10"])
        self.assertIn("N14", m7.M6_IDS)
        line77 = manifest["m6_development_reference"]["line77"]
        self.assertIn("killed unbuilt at M6 line 77", line77["closed"]["N14"])
        self.assertNotIn("killed", line77)
        self.assertEqual(manifest["five_owner_lower_bound"], dict(
            days=701.4, weeks=140.28, weeks_with_uniform_20_percent_growth=168.336))
        parent = manifest["five_owner_parent_schedule"]
        priced = manifest["five_owner_priced_schedule"]
        self.assertEqual(parent["owner_days"], priced["owner_days"])
        self.assertEqual(parent["phase_receipts"]["F"]["receipt_ready_day"], 205)
        self.assertFalse(priced["positive_split_optimum_proven"])
        # With fixed prices the calendar ends on its lower bound, so it can't be shorter. With all effort on the
        # parents it ends half a day above the same bound, which another calendar reaches (test_m7_acceleration). Other
        # splits save a day.
        self.assertTrue(priced["elapsed_optimum_proven"])
        self.assertEqual((parent["optimized_days"], parent["lower_bound_days"]), (703.5, 703.0))
        self.assertEqual(priced["optimized_days"], priced["lower_bound_days"])
        self.assertEqual((priced["optimized_days"], priced["positive_split_lower_bound_days"]), (703.0, 702.0))
        self.assertEqual((parent["fifo_days"], priced["fifo_days"]), (723.5, 723.0))
        self.assertEqual(schedule_path.read_text(encoding="utf-8"),
                         m7.render_schedule(self.packages, self.edges, self.phase, self.exits))

    def test_impact_closure(self):
        buf = StringIO()
        with redirect_stdout(buf):
            m7.impact(["L32"], self.edges, self.packages, self.scenarios, self.exits)
        out = dict(line.split(": ", 1) for line in buf.getvalue().splitlines() if ": " in line)
        consumers = out["Consumers first"].split()
        self.assertIn("L36", consumers)
        self.assertIn("L32", consumers)
        self.assertLess(consumers.index("L36"), consumers.index("L32"))
        self.assertIn("S21", out["Scenarios"].split())
        self.assertIn("14", out["Scenario exits"].split())

        buf_a = StringIO()
        with redirect_stdout(buf_a):
            m7.impact(["D1"], self.edges, self.packages, self.scenarios, self.exits)
        self.assertIn("Protected M7-A foundation affected.", buf_a.getvalue())

    def test_impact_slice_and_interface_closure(self):
        def report(*names):
            with redirect_stdout(StringIO()) as buf:
                m7.impact(names, self.edges, self.packages, self.scenarios, self.exits)
            return dict(line.split(": ", 1) for line in buf.getvalue().splitlines() if ": " in line)

        result = report("AN4a")
        self.assertEqual(result["Package scope for work slices"], "AN4")
        self.assertEqual(result["Consumers first"], report("AN4", "AN4a")["Consumers first"])
        self.assertEqual(result["Consumers first"], report("AN4.post_contract")["Consumers first"])
        self.assertIn("BI5", result["Consumers first"].split())
        self.assertIn("ED3", result["Consumers first"].split())
        self.assertNotIn("ED3.schema", result["Consumers first"].split())
        self.assertNotIn("I20.capture", result["Consumers first"].split())
        self.assertIn("ED3.schema", report("ED3")["Consumers first"].split())
        self.assertEqual(set(report("I20.capture", "AN4")["Consumers first"].split()),
                         set(report("I20.capture")["Consumers first"].split()) | set(result["Consumers first"].split()))
        self.assertIn("60", result["Invariant exits"].split())
        with self.assertRaisesRegex(SystemExit, "D1a"):
            report("D1a", "AN4")

    def test_links_tables_and_hygiene(self):
        buf = StringIO()
        with redirect_stdout(buf):
            rc = check_links.main([])
        self.assertEqual(rc, 0, f"check_links.py reported errors:\n{buf.getvalue()}")

    def test_pool5_governor_and_repr_c_pods(self):
        d25 = m7.design_path("m7-d25-worldsim-governor-platform.md").read_text(encoding="utf-8")
        d34 = m7.design_path("m7-d34-composable-politics-geopolitics-mandates.md").read_text(encoding="utf-8")
        d40 = m7.design_path("m7-d40-desktop-scaling-coop-liveops.md").read_text(encoding="utf-8")
        d42 = m7.design_path("m7-d42-immsim-stealth-contraptions-arcane.md").read_text(encoding="utf-8")
        d43 = m7.design_path("m7-d43-firstperson-foley-variety-photo-ops.md").read_text(encoding="utf-8")
        cap = (m7.D / "m7-capacity.md").read_text(encoding="utf-8")

        # Exact 25-slice Pool 5 arithmetic lock (0 B page waste, dense u8 IM5 25,600 / 102,400 B untouched).
        page = 16 * 1024
        p5_ml = {
            "WK0_GovDir": 4_608, "FD": 59_392, "OB": 195_584, "BS": 114_688, "PL": 22_528,
            "PR": 16_384, "IM": 33_792, "UX+": 3_072, "SL": 28_928, "GP": 16_384,
            "SC": 4_608, "CoW": 8_192, "Pr2RamDeltaRing": 32_768, "CB": 14_848, "BT": 22_528,
            "NV": 13_824, "CR/HI": 5_632, "NW": 6_144, "IS": 17_536, "PX": 13_312,
            "UnifiedSpatialBitGrid": 4_096, "WorldSimColdSlab": 49_152,
            "UnifiedContractPool": 6_656, "UnifiedSessionPool": 3_200, "UnifiedSceneTagPool": 6_656,
        }
        p5_da = {
            "WK0_GovDir": 10_240, "FD": 376_832, "OB": 821_248, "BS": 2_322_432, "PL": 180_224,
            "PR": 110_592, "IM": 139_264, "UX+": 24_576, "SL": 216_064, "GP": 139_264,
            "SC": 98_304, "CoW": 32_768, "Pr2RamDeltaRing": 131_072, "CB": 114_688, "BT": 143_360,
            "NV": 102_400, "CR/HI": 40_960, "NW": 24_576, "IS": 139_264, "PX": 45_056,
            "UnifiedSpatialBitGrid": 32_768, "WorldSimColdSlab": 325_632,
            "UnifiedContractPool": 54_272, "UnifiedSessionPool": 24_064, "UnifiedSceneTagPool": 51_712,
        }
        table = cap.split("| # | Pool 5 canonical slice |", 1)[1]
        rows = re.findall(r"^\| \d+ \|[^|]+\| `[\d.,]+` / `([\d,]+)` \| `[\d.,]+` / `([\d,]+)` \|", table, re.M)[:25]
        self.assertEqual([[int(v.replace(",", "")) for v in col] for col in zip(*rows)],
                         [list(p5_ml.values()), list(p5_da.values())])
        self.assertEqual(len(p5_ml), 25)
        self.assertEqual(len(p5_da), 25)
        self.assertEqual(sum(p5_ml.values()), 704_512)
        self.assertEqual(704_512, 688 * 1024)
        self.assertEqual(704_512 % page, 0)
        self.assertEqual(704_512 // page, 43)
        self.assertEqual(sum(p5_da.values()), 5_701_632)
        self.assertEqual(5_701_632, 5_568 * 1024)
        self.assertEqual(5_701_632 % page, 0)
        self.assertEqual(5_701_632 // page, 348)
        self.assertEqual(5_701_632 + 136 * page, 7_929_856)
        self.assertEqual(7_929_856, 7_744 * 1024)
        self.assertEqual(7_929_856 // page, 484)
        self.assertGreaterEqual(p5_ml["IM"], 25_600)
        self.assertGreaterEqual(p5_da["IM"], 102_400)
        self.assertEqual(2_048 + 16 * 48 + 16 * 32 + 32 * 24 + 512, p5_ml["SC"])
        # IS residual & PX exact sub-sums.
        self.assertEqual(1_280 + 5_376 + 2_304 + 2_752 + 1_536 + 1_024 + 3_072 + 192, p5_ml["IS"])
        self.assertEqual(10_240 + 43_008 + 18_432 + 22_016 + 12_288 + 8_192 + 24_576 + 512, p5_da["IS"])
        self.assertEqual(768 + 384 + 1_280 + 8_192 + 2_688, p5_ml["PX"])
        self.assertEqual(6_144 + 3_072 + 10_240 + 8_192 + 17_408, p5_da["PX"])

        for doc_name, txt in (("D25", d25), ("D40", d40), ("m7-capacity.md", cap)):
            self.assertIn("688.0", txt, f"Missing 688.0 KiB ML Pool 5 in {doc_name}")
            self.assertIn("5,568", txt, f"Missing 5,568 KiB DesktopAAA Pool 5 in {doc_name}")
            self.assertIn("7,744", txt, f"Missing 7,744 KiB UltraCarve Pool 5 in {doc_name}")
        for tok in ("704,512", "5,701,632", "7,929,856"):
            self.assertIn(tok, d40, f"Missing exact Pool 5 byte count {tok} in D40")
        for doc_name, txt in (("D25", d25), ("m7-capacity.md", cap)):
            self.assertRegex(txt, r"43\s*/\s*244", f"Missing 43/244 ML Pool 5 page count in {doc_name}")
            self.assertRegex(txt, r"348\s*/\s*1,536", f"Missing 348/1,536 DA Pool 5 page count in {doc_name}")
        for tok in ("0.43", "0.64", "1.23"):
            self.assertTrue(tok in d25 or tok in cap, f"Missing WorldSimGovernor v3 latency {tok} in D25/capacity")

        # Verify #[repr(C)] POD exact layouts via field-size calculation (including nested PODs).
        known_structs = {"SimulationMode": (1, 1), "SimulationProfile": (1, 1)}

        def parse_repr_c_size(text, struct_name, required=True):
            m = re.search(rf"(?:pub struct |::){struct_name}\s*\{{([^}}]+)\}}", text, re.S) or re.search(
                rf"`?{struct_name}`?\s*\(`?#\[repr\(C[^)]*\)\]\s*\{{([^}}]+)\}}", text, re.S
            )
            if m is None and not required:
                return None
            self.assertIsNotNone(m, f"{struct_name} struct definition not found")
            prim = {"u8": 1, "i8": 1, "u16": 2, "i16": 2, "u32": 4, "i32": 4, "f32": 4, "u64": 8, "i64": 8}
            offset, max_align = 0, 1
            body = re.sub(r"//[^\n]*", "", m.group(1))
            for field in re.split(r"[,\n]", body):
                clean = field.strip()
                if not clean or ":" not in clean:
                    continue
                ty = clean.split(":", 1)[1].strip()
                arr = re.fullmatch(r"\[([A-Za-z0-9_]+);\s*(\d+)\]", ty)
                if ty in prim:
                    sz, al = prim[ty], prim[ty]
                elif ty in known_structs:
                    sz, al = known_structs[ty]
                elif arr and arr.group(1) in prim:
                    al = prim[arr.group(1)]
                    sz = al * int(arr.group(2))
                elif arr and arr.group(1) in known_structs:
                    el_sz, al = known_structs[arr.group(1)]
                    sz = el_sz * int(arr.group(2))
                else:
                    self.fail(f"Unexpected field type in {struct_name}: {ty!r}")
                offset = (offset + al - 1) // al * al + sz
                max_align = max(max_align, al)
            total = (offset + max_align - 1) // max_align * max_align
            known_structs[struct_name] = (total, max_align)
            return total

        for name, expected_b in (
            ("ExperienceDials", 16),
            ("SimulationProfileConfig", 20),
            ("CellKey3D", 12),
            ("MaterialPropVec", 32),
            ("ProxemicDwellState", 16),
            ("SoftHazardDisc", 16),
            ("CausalParentTag", 8),
            ("RecentDramaStamp", 32),
            ("ToneVector", 8),
        ):
            self.assertEqual(parse_repr_c_size(d25, name), expected_b, f"D25 {name} size mismatch")
        self.assertEqual(parse_repr_c_size(d34, "GovHookResult"), 24)
        self.assertEqual(parse_repr_c_size(d34, "OrganEdge"), 8)
        self.assertRegex(d25, r"#\[repr\(u8\)\][^\n]*\npub enum SimulationMode")
        self.assertRegex(d25, r"#\[repr\(u8\)\][^\n]*\npub enum SimulationProfile")
        self.assertIn("pub struct SimulationProfileConfig", d25)

        # Verify exact byte layouts of D42 & D43 #[repr(C)] PODs (incl. WeldMember16 16 B & WeldSteiner32 32 B).
        for name, expected_b in (
            ("Incapacitation20", 20),
            ("CarriedActorLink", 24),
            ("SceneAnomaly16", 16),
            ("WeldGraphHandle", 64),
            ("WeldMember16", 16),
            ("WeldSteiner32", 32),
            ("PartActuator12", 12),
            ("WeldJoint12", 12),
            ("SpatialTimeVolume32", 32),
            ("IcePhaseTile", 16),
            ("HydrologyStage", 12),
            ("ThermoregState", 12),
        ):
            self.assertEqual(parse_repr_c_size(d42, name), expected_b, f"D42 {name} size mismatch")
        self.assertEqual(parse_repr_c_size(d43, "ManualCarryState"), 24)
        self.assertEqual(parse_repr_c_size(d43, "MountBondActionSlot"), 12)

    def test_pipeline_inventory_and_track_summary_sync(self):
        cap = (m7.D / "m7-capacity.md").read_text(encoding="utf-8")
        # Canonical Honest WebGPU Core Uber-PSO bucket arithmetic: 45 (51 ext) / 41 / 35 / 30;
        # Wave 0 = 18/17/13/11; 0 overrides; strictly 1 ML/MH compute PSO.
        uber_buckets = {
            "Compute": [9, 8, 1, 1],
            "17A":     [11, 11, 11, 11],
            "F4/G0":   [2, 2, 2, 1],
            "17B":     [7, 6, 5, 5],
            "17C":     [3, 3, 3, 3],
            "17D":     [7, 6, 7, 4],
            "VX4":     [6, 5, 6, 5],
        }
        reconciled_buckets = {
            "Compute": [14, 10,  1,  1],
            "17A":     [24, 24, 24, 24],
            "F4/G0":   [ 8,  8,  7,  4],
            "17B":     [15, 12, 11,  9],
            "17C":     [ 8,  8,  7,  4],
            "17D":     [13, 13,  9,  5],
            "VX4":     [ 7,  7,  6,  2],
        }
        for buckets, expected, ext_delta in (
            (uber_buckets, [45, 41, 35, 30], 6),
            (reconciled_buckets, [89, 82, 65, 49], 3),
        ):
            for i in range(4):
                self.assertEqual(sum(v[i] for v in buckets.values()), expected[i])
            self.assertEqual(expected[0] + ext_delta, 51 if ext_delta == 6 else 92)
            self.assertEqual(buckets["Compute"][2], 1)
            self.assertEqual(buckets["Compute"][3], 1)
        # The capacity table prints the same bucket cells, Wave 0 plus Wave 1 and the ML union.
        manifest = cap.split('<a id="render-pipeline-and-pso-budget"></a>', 1)[1].split("| PSO Bucket |", 1)[1].split("\n\n", 1)[0]
        cells = [[re.findall(r"\d+", cell) for cell in row.split("|")[2:6]] for row in manifest.splitlines()[2:]]
        self.assertEqual([[int(tier[0]) for tier in row] for row in cells[:7]], list(uber_buckets.values()))
        self.assertEqual(sum(int(row[0][-1]) for row in cells[:7]), 51)
        self.assertEqual([[int(n) for n in tier] for tier in cells[7]], [[45, 51], [41], [35], [30]])
        self.assertEqual([sum(int(n) for n in tier[:2]) for tier in cells[8]], [45, 41, 35, 30])
        self.assertIn("union `36 ≤ 45`", manifest)
        # S01 L6_SKINNING 80 B wg_job SGPR hoist (4,176 -> 4,096 B fixes A650 14/16 -> 16/16 & A14 28/64 -> 32/64).
        occ_a650 = lambda r, wg, sram: min(16, 384 // (math.ceil(r / 4) * 4), (32768 // (math.ceil(sram / 256) * 256)) * math.ceil(wg / 64))
        occ_a14 = lambda r, wg, sram: min(64, 1664 // (math.ceil(r / 4) * 4), (32768 // (math.ceil(sram / 256) * 256)) * math.ceil(wg / 32))
        self.assertEqual(occ_a650(18, 128, 4176), 14)
        self.assertEqual(occ_a650(18, 128, 4096), 16)
        self.assertEqual(occ_a14(18, 128, 4176), 28)
        self.assertEqual(occ_a14(18, 128, 4096), 32)

        for tok in ("L6_SKINNING", "TSR_ANIME_FINAL_COMPOSITE"):
            self.assertIn(tok, cap, f"Missing closed-set pipeline token {tok!r} in m7-capacity.md")
        self.assertRegex(cap, r"45`?\s*\(`?51(?:\s*ext)?`?\)\s*/\s*`?41`?\s*/\s*`?35`?\s*/\s*`?30")
        self.assertRegex(cap, r"89`?\s*\(`?92(?:\s*ext)?`?\)\s*/\s*`?82`?\s*/\s*`?65`?\s*/\s*`?49")

        # Verify m7-plan.md Track summary table matches parsed package counts and baseline days.
        plan = (m7.D / "m7-plan.md").read_text(encoding="utf-8")
        by_track = {}
        for p in self.packages.values():
            cnt, days = by_track.get(p["track"], (0, 0.0))
            by_track[p["track"]] = (cnt + 1, round(days + p["baseline_days"], 2))
        matched_tracks = 0
        for line in plan.splitlines():
            m = re.match(r"^\|\s*\[([A-Z]+)\]\(#track-[a-z]+\)\s*\|[^|]+\|[^|]+\|\s*(\d+)\s*\|\s*([\d.]+)\s*\|$", line)
            if m:
                tr, cnt, days = m.group(1), int(m.group(2)), float(m.group(3))
                self.assertEqual((cnt, days), by_track[tr], f"m7-plan.md track summary drift on {tr}")
                matched_tracks += 1
        self.assertEqual(matched_tracks, 42, f"Expected 42 track summary rows, matched {matched_tracks}")

    def test_ml_local_pool_ledgers_and_fixed_step(self):
        cap = (m7.D / "m7-capacity.md").read_text(encoding="utf-8")
        kib, mib, page = 1024, 1024 * 1024, 16 * 1024

        # 1. Pools 1..4 exact byte & page locks (VertexDeformMl32 + RomFacialMorphSlab v2).
        p1_nom = 376_800 * 16 + (9 * 16_800 * 4 + 2_304) + (9 * 12_000 * 2) + 188_416 + 8_192 * 12 + (24_576 + 18_432 + 9_216)
        p1_str = p1_nom + (225_280 - 188_416) + 9 * 64 * kib
        p1_adv = p1_nom + (262_144 - 188_416) + 9 * 64 * kib
        self.assertEqual(p1_nom, 7_190_848)
        self.assertEqual(p1_str, 7_817_536)
        self.assertEqual(p1_adv, 7_854_400)
        self.assertEqual(8 * mib - p1_adv, 534_208)
        self.assertEqual(640 * page, 10 * mib)
        self.assertEqual(272 * page, 4_456_448)
        # Pool 3 bases plus the bytes that the residual pool, owner column, clear mask and dialects take from the last page.
        self.assertEqual(109 * page - (1_778_560 + 6_720), 576)
        self.assertEqual(115 * page - (1_877_056 + 6_720), 384)
        self.assertEqual(427 * page - (6_990_288 + 192), 5_488)
        self.assertEqual(109 * page, 1_785_856)
        self.assertEqual(115 * page, 1_884_160)
        self.assertEqual(144 * page, 2_359_296)
        self.assertEqual(427 * page, 6_995_968)
        self.assertEqual(512 * page, 8 * mib)
        self.assertEqual(901_120 + 393_344 + 135_168 + 65_536 + 196_608 + 81_920, 1_773_696)
        self.assertEqual(1_773_696 + 196_672, 1_970_368)
        self.assertEqual(160 * page, 2_621_440)

        # 2. Selected M7 Pools (2,188p), Audio SPSC (768K = 48p), UX3a (512K = 32p), UX10 (160K = 10p), wasmi (0.500 MiB = 32p), NetRollbackRingV3 (96K = 6p).
        sel_pages = 640 + 272 + 144 + 160 + 32 + 96 + 23 + 36 + 45 + 352 + 388
        self.assertEqual(sel_pages, 2_188)
        sel_b = sel_pages * page
        self.assertEqual(sel_b, 35_848_192)
        audio_b = 8 * 46_208 + 16 * 23_168 + 24 * 512 + 32_768 + 1_024
        self.assertEqual(audio_b, 786_432)
        self.assertEqual(audio_b, 48 * page)
        coop_b = (1_024 + 74_752 + 2_048) + (6_144 + 4_608 + 1_024 + 3_584 + 1_536) + 3_584
        self.assertEqual(coop_b, 98_304)
        self.assertEqual(coop_b, 6 * page)

        # 3. ML Gross Expansion Delta (HI0 allowance + backed portal depth) & All 7 ML Unified Process Crossing Rows (Scenario A & Scenario B).
        portal_depth = ((640 * 295 * 4 + page - 1) // page) * page
        self.assertEqual(portal_depth, 770_048)
        host_small_owners = 23 * page
        self.assertEqual(host_small_owners, 376_832)
        exp_unmod = 704_512 + portal_depth + 16_384 + 163_840 + 786_432 + 87_552 + 715_264 + 4_096 + 2_816 + host_small_owners
        exp_mod = exp_unmod + 524_288
        self.assertEqual(exp_unmod, 3_627_776)
        self.assertEqual(exp_mod, 4_152_064)
        self.assertAlmostEqual(round(exp_unmod / mib, 3), 3.460)
        self.assertAlmostEqual(round(exp_mod / mib, 3), 3.960)
        m6_base = 908_171_674
        pre_geo_a_tbdr = m6_base + sel_b + 65_548_864 + 12 * mib + audio_b
        pre_geo_a_backed = m6_base + sel_b + 65_926_464 + 12 * mib + audio_b
        track_b_cross = -(6 * mib + 4 * mib + 3_020_800 + 196_608)
        self.assertEqual(pre_geo_a_tbdr, 1_022_938_074)
        self.assertEqual(pre_geo_a_backed, 1_023_315_674)
        self.assertEqual(track_b_cross, -13_703_168)
        row_defs = [
            (pre_geo_a_tbdr, 108_003_328, 0, 1_135_093_466),
            (pre_geo_a_tbdr, 118_489_088, 0, 1_145_579_226),
            (pre_geo_a_tbdr, 175_112_192, 0, 1_202_202_330),
            (pre_geo_a_tbdr, 185_597_952, 0, 1_212_688_090),
            (pre_geo_a_backed, 193_724_416, 0, 1_221_192_154),
            (pre_geo_a_backed, 222_822_400, 0, 1_250_290_138),
            (pre_geo_a_backed, 222_822_400, coop_b, 1_250_388_442),
        ]
        fb_b = 3_020_800 + 4_096
        comf_b = 1_459_932_364
        for pre_geo, core_add, l6_coop, exp_a in row_defs:
            a_mod = pre_geo + core_add + exp_mod + l6_coop
            b_mod = a_mod + track_b_cross
            self.assertEqual(a_mod, exp_a)
            self.assertLess(a_mod + fb_b, comf_b)
            self.assertLess(b_mod + fb_b, comf_b)
        self.assertAlmostEqual(round(1_135_093_466 / mib, 3), 1082.509)
        self.assertAlmostEqual(round(1_250_388_442 / mib, 3), 1192.463)
        self.assertAlmostEqual(round((1_135_093_466 + track_b_cross) / mib, 3), 1069.441)
        self.assertAlmostEqual(round((1_250_388_442 + track_b_cross) / mib, 3), 1179.395)

        # 4. Exact 20-Row Fixed-Step CPU Decimal Master Ledger (0.00 us drift across t0/hH/cL, W > W_fl on 20/20 rows).
        cpu_rows = [
            ( 1, "120.8", "125.7",  "6.2", "1.7",  "3.1",  "3.6", "20.3", ("0.90","0.00","0.00","0.00","0.00","0.00","0.00","0.00"), ("137.60","138.10","154.80")),
            ( 2, "149.9", "160.2",  "6.7", "1.9",  "4.1",  "4.4", "21.1", ("0.90","0.00","0.00","0.00","0.00","0.00","0.00","0.00"), ("173.80","174.10","190.80")),
            ( 3, "149.9", "160.2",  "6.7", "2.1",  "4.1",  "4.3", "21.0", ("0.90","0.30","0.71","0.48","0.00","0.00","0.00","0.00"), ("175.49","175.69","192.39")),
            ( 4, "149.9", "161.6",  "6.9", "2.5",  "4.1",  "4.4", "21.1", ("0.90","0.30","0.71","0.48","0.00","0.85","0.08","0.00"), ("178.42","178.72","195.42")),
            ( 5, "255.6", "271.9",  "7.4", "4.2", "11.5",  "9.8", "26.5", ("0.90","0.30","0.71","0.48","0.00","0.00","0.00","0.00"), ("297.39","295.69","312.39")),
            ( 6, "154.8", "166.7",  "8.1", "3.0", "11.6",  "8.1", "24.8", ("0.90","0.00","0.00","0.00","0.00","0.00","0.00","0.00"), ("190.30","186.80","203.50")),
            ( 7, "164.4", "177.0",  "8.1", "3.0", "11.6",  "8.1", "24.8", ("0.90","0.00","0.00","0.00","0.00","0.00","0.00","0.00"), ("200.60","197.10","213.80")),
            ( 8, "164.4", "177.0",  "8.1", "3.2", "11.6",  "8.1", "24.8", ("0.90","0.30","0.71","0.48","0.00","0.00","0.00","0.00"), ("202.29","198.79","215.49")),
            ( 9, "164.4", "178.7",  "8.3", "3.8", "12.0",  "8.4", "25.1", ("0.90","0.30","0.71","0.48","0.00","1.10","0.10","0.00"), ("206.39","202.79","219.49")),
            (10, "289.6", "308.9",  "8.9", "6.5", "25.7", "19.4", "36.1", ("0.90","0.30","0.71","0.48","0.00","0.00","0.00","0.00"), ("352.39","346.09","362.79")),
            (11, "200.5", "207.5", "10.8", "2.1",  "4.7",  "6.3", "22.7", ("1.40","0.00","0.00","0.00","0.00","0.00","0.00","0.00"), ("226.50","228.10","244.50")),
            (12, "254.2", "269.9", "11.7", "2.3",  "5.4",  "6.3", "22.7", ("1.40","0.00","0.00","0.00","0.00","0.00","0.00","0.00"), ("290.70","291.60","308.00")),
            (13, "254.2", "269.9", "11.7", "2.6",  "5.3",  "6.0", "22.4", ("1.40","0.55","1.23","0.58","0.00","0.00","0.00","0.00"), ("293.26","293.96","310.36")),
            (14, "254.2", "272.1", "12.0", "3.1",  "5.2",  "5.6", "22.0", ("1.40","0.55","1.23","0.58","0.00","1.40","0.12","0.00"), ("297.68","298.08","314.48")),
            (15, "414.0", "439.5", "13.0", "4.5",  "9.9",  "9.1", "25.5", ("1.40","0.55","1.23","0.58","0.00","0.00","0.00","0.00"), ("470.66","469.86","486.26")),
            (16, "137.4", "145.3",  "7.0", "2.6",  "5.5",  "5.4", "22.1", ("0.90","0.30","0.71","0.48","1.40","0.00","0.00","0.00"), ("164.19","164.09","180.79")),
            (17, "137.4", "148.4",  "7.4", "3.6",  "6.9",  "6.4", "23.1", ("0.90","0.30","0.71","0.48","1.40","5.80","0.00","0.00"), ("175.89","175.39","192.09")),
            (18, "154.2", "169.5",  "7.6", "3.9",  "8.6",  "7.6", "24.3", ("0.90","0.30","0.71","0.48","1.40","5.80","0.00","1.20"), ("200.39","199.39","216.09")),
            (19, "171.4", "188.5",  "9.6", "5.9", "21.9", "15.7", "32.4", ("0.90","0.30","0.71","0.48","1.40","11.20","0.00","1.70"), ("242.59","236.39","253.09")),
            (20, "206.8", "235.6", "10.6", "7.7", "27.1", "20.9", "37.6", ("0.90","0.30","0.71","0.48","1.40","11.20","0.00","1.70"), ("297.69","291.49","308.19")),
        ]
        for rid, wfl, w, sf, s2, s30, s3h, s3c, xe_t, exp in cpu_rows:
            self.assertGreater(D(w), D(wfl), f"Row {rid} breached Jolt floor")
            xe = sum(D(x) for x in xe_t)
            self.assertEqual(D(w) + D(sf) + D(s2) + D(s30) + xe, D(exp[0]), f"Row {rid} t0")
            self.assertEqual(D(w) + D(sf) + D(s2) + D(s3h) + xe, D(exp[1]), f"Row {rid} hH")
            self.assertEqual(D(w) + D(sf) + D(s2) + D(s3c) + xe, D(exp[2]), f"Row {rid} cL")
        # NW2 4t-FF + Heavy Restore + 1 IRQ exact checks.
        self.assertEqual(D("54.60") + (4 * D("200.39") - D("12.00")) + (D("216.09") - D("200.39")), D("859.86"))
        self.assertEqual(4 * D("253.09") - D("16.80"), D("995.56"))

        # 5. GPU p95, Def32-reconciled BW, HostApi v4.0, SPBP v2.1, & 5-OS Stripped Binaries arithmetic locks.
        for lo, hi, add, allin in (
            (D("2.5574") + D("0.3690"), D("2.8924") + D("0.5160"), D("0.396"), D("3.8044")),
            (D("2.967")  + D("0.435"),  D("3.337")  + D("0.594"),  D("0.472"), D("4.403")),
            (D("2.346")  + D("0.356"),  D("2.640")  + D("0.497"),  D("0.360"), D("3.497")),
            (D("4.128")  + D("0.331"),  D("4.629")  + D("0.478"),  D("0.450"), D("5.557")),
        ):
            self.assertEqual(hi + add, allin)
        self.assertEqual(D("3.8044") + D("0.6040"), D("4.4084"))
        self.assertEqual([D("260.0") - D("0.5"), D("159.7") - D("0.2"), D("82.0") - D("0.3"), D("55.7") - D("3.0")],
                         [D("259.5"), D("159.5"), D("81.7"), D("52.7")])
        self.assertEqual(133 + 67 + 24 + 8 + 4 + 20, 256)
        self.assertEqual(32 + 12 + 19, 63)
        self.assertEqual(8 * 4096 + 13_504, 46_272)
        self.assertEqual(9 * 4096 + 13_504, 50_368)
        self.assertEqual(9 * 4096 + 13_328, 50_192)
        self.assertEqual(sum([64, 128, 384, 256, 128, 192, 256, 512, 512, 2560, 2560, 640]) * kib, 8 * mib)
        self.assertEqual(256 + 24_576 + 8_192 + 16_384 + 12_288 + 3_840, 65_536)
        for m6_sz, adds, c1, c2, exp_sz in (
            (D("20.749"), D("4.030"), D("-4.678"), D("-4.091"), D("16.010")),
            (D("22.200"), D("4.030"), D("-5.488"), D("-4.041"), D("16.701")),
            (D("21.050"), D("4.710"), D("-4.108"), D("-4.091"), D("17.561")),
            (D("26.500"), D("5.720"), D("-5.168"), D("-4.881"), D("22.171")),
            (D("27.250"), D("5.720"), D("-5.948"), D("-4.631"), D("22.391")),
        ):
            self.assertEqual(m6_sz + adds + c1 + c2, exp_sz)
            self.assertLess(exp_sz, m6_sz)

        # 6. Verify m7-capacity.md carries all locked headline values (resilient to 2- vs 3-decimal formatting).
        for tok in (
            "10.000", "4.250", "1.703", "2.250", "6.672", "8.000", "2.500",
            "2,188", "768.0", "512.0", "96.0", "0.500",
            "688.0", "5,568", "7,744",
            "1,082.509", "1,192.463", "1,069.441", "1,179.395",
            "195.42", "314.48", "216.09", "253.09",
            "3.4084", "3.931", "3.137", "5.107",
            "3.8044", "4.403", "3.497", "5.557",
            "259.5", "159.5", "81.7", "52.7",
            "1.929", "1.453", "1.099",
        ):
            self.assertIn(tok, cap, f"Missing locked capacity token {tok!r} in m7-capacity.md")

    def test_ssot_canonical_contracts(self):
        """Verify each canonical M7 contract in its authoritative SSOT owning document(s)."""
        docs = {
            "readme": (m7.D.parent / "README.md").read_text(encoding="utf-8"),
            "cap": (m7.D / "m7-capacity.md").read_text(encoding="utf-8"),
            "arch": (m7.D / "m7-architecture.md").read_text(encoding="utf-8"),
            "plan": (m7.D / "m7-plan.md").read_text(encoding="utf-8"),
            "acc": (m7.D / "m7-acceptance.md").read_text(encoding="utf-8"),
            "sched": (m7.D / "m7-schedule.md").read_text(encoding="utf-8"),
            "d17": m7.design_path("m7-d17-stylized-vfx-material-graph.md").read_text(encoding="utf-8"),
            "d19": m7.design_path("m7-d19-motion-ui-interactive-audio-loc.md").read_text(encoding="utf-8"),
            "d20": m7.design_path("m7-d20-studio-editor-hotreload-hardening.md").read_text(encoding="utf-8"),
            "d24": m7.design_path("m7-d24-world-scale-living-simulation.md").read_text(encoding="utf-8"),
            "d25": m7.design_path("m7-d25-worldsim-governor-platform.md").read_text(encoding="utf-8"),
            "d28": m7.design_path("m7-d28-biosphere-sdf-portals-colossal.md").read_text(encoding="utf-8"),
            "d32": m7.design_path("m7-d32-dualvm-modding-worldforge-presets.md").read_text(encoding="utf-8"),
            "d35": m7.design_path("m7-d35-luau-scripting-unified-host-abi.md").read_text(encoding="utf-8"),
            "d36": m7.design_path("m7-d36-action-combat-battalions-dungeons.md").read_text(encoding="utf-8"),
            "d37": m7.design_path("m7-d37-branching-narrative-quests-voice.md").read_text(encoding="utf-8"),
            "d38": m7.design_path("m7-d38-creatures-mounts-swarms.md").read_text(encoding="utf-8"),
            "d39": m7.design_path("m7-d39-open-world-gi-upscaling-flight-underwater.md").read_text(encoding="utf-8"),
            "d40": m7.design_path("m7-d40-desktop-scaling-coop-liveops.md").read_text(encoding="utf-8"),
            "d41": m7.design_path("m7-d41-aaa-studio-pipeline-debugger-accessibility.md").read_text(encoding="utf-8"),
            "d42": m7.design_path("m7-d42-immsim-stealth-contraptions-arcane.md").read_text(encoding="utf-8"),
            "d43": m7.design_path("m7-d43-firstperson-foley-variety-photo-ops.md").read_text(encoding="utf-8"),
        }
        ssot_checks = [
            ("bed1a153d", ("readme", "plan", "acc", "sched")),
            (f"SapphireHostApi v{m7.HOST_API}", ("readme", "arch", "plan", "sched", "d35")),
            (f"WorldHostAbi v{m7.HOST_API}", ("readme", "arch", "sched", "d32", "d35")),
            ("688.0", ("cap", "sched", "d25", "d40")),
            ("5,568", ("cap", "sched", "d25", "d40")),
            ("7,744", ("cap", "sched", "d25", "d40")),
            ("45 (51 ext) / 41 / 35 / 30", ("readme", "cap", "sched", "d17", "d39")),
            ("89 (92 ext) / 82 / 65 / 49", ("readme", "cap", "sched", "d17", "d39")),
            ("NetRollbackRingV3", ("cap", "sched", "d40")),
            ("96.0", ("readme", "cap", "sched", "d40")),
            ("0.500", ("readme", "cap", "sched", "d32", "d35")),
            ("768.0", ("cap", "d19")),
            ("HIIR", ("cap", "d19")),
            ("sapphire_pred_vm", ("readme", "arch", "d35", "d37")),
            ("SZV-512", ("readme", "arch", "d25", "d40")),
            ("BitMask64", ("arch", "d35")),
            ("EventSubscriptionMask", ("arch", "d35", "d36", "d37")),
            ("0x1000..0x3000", ("arch", "d32", "d35")),
            ("64..=82", ("readme", "arch", "sched", "d25")),
            ("SRDL", ("readme", "arch", "sched", "d25", "d40")),
            ("zstd 0.14.3", ("readme", "arch", "d25", "d40")),
            ("RFC 6716", ("d37",)),
            ("ContactSceneDomain::Combat", ("arch", "d36")),
            ("H12", ("arch", "plan", "d40")),
            ("H14", ("arch", "plan", "d40")),
            ("SdfBrick8", ("d28",)),
            ("SapphireAsyncIo", ("arch", "d40")),
            ("SPBP v2.1", ("readme", "cap", "d20")),
            ("SapphireFlightShm", ("d41",)),
            ("WeldMember16", ("d42",)),
            ("SpatialTimeVolume", ("d42",)),
            ("InvaderDelveDoctrine", ("d42",)),
            ("ice.wgsl", ("d42",)),
            ("primary_view_hide_mask", ("d43",)),
            ("WorldPhysicsAudioRing", ("d43",)),
            ("ThermalDrsGovernor", ("d43",)),
            ("PubGrub", ("d43",)),
            ("PtrHash", ("d43",)),
            ("ED11", ("d41", "d43")),
        ]
        for token, targets in ssot_checks:
            for key in targets:
                self.assertIn(token, docs[key], f"Missing SSOT token {token!r} in {key}")
        for pattern, targets in (
            (r"43\s*/\s*244", ("cap", "sched", "d25", "d40")),
            (r"(?i)Elliptic.*HIIR|HIIR.*Elliptic", ("cap", "d19")),
            (r"\.sscript`?\s+v5", ("readme", "arch", "sched", "d35")),
            (r"\.sloc`?\s+v3", ("readme", "arch", "d19", "d37")),
            (r"(?i)\bzero[- ]console|\bzero\s+console\b", ("readme", "arch", "plan", "acc", "cap", "sched")),
            (r"`?32(?:/32)?`?\s+`?--@sim", ("readme", "arch", "sched", "d35")),
            (r"`?24(?:/32)?`?\s+`?--@stage", ("readme", "arch", "sched", "d35")),
        ):
            for key in targets:
                self.assertRegex(docs[key], pattern, f"Missing SSOT regex {pattern!r} in {key}")

    def test_check_links_catches_stale_patterns(self):
        # Verify ALL 33 hygiene rules H01..H33 + legacy pre-opt guards catch regressions.
        samples = [
            "Pass 88 fix applied",
            "Epoch 9 lock applied",
            "OPT-07 Ruling 40 bundle",
            "See Bundle 3 and third pass review",
            "See m7-pass3.md archive",
            "Authored by Claude Opus 4",
            "Reviewed with Gemini 2.5 and GPT-5",
            "Neon SIMD attribution",
            "Use ARM64 NEON intrinsics",
            "Vectorized with NEON",
            "Use cel-toon shading here",
            "Kaiser beta=9.5 half-band FIR",
            "Filter with β = 5.6 window",
            "Decode with ruzstd crate",
            "Use rust-zstd decoder",
            "Compile with -fp-contract=off flag",
            "Use NVIDIA-RTX/STBN blue noise",
            "Integrate XGrammar C++ runtime",
            "SimulationProfile::DesktopStandard tier",
            "Retired Dl2LaneProfileB config",
            "Pr2RamDeltaRing in Session Scratch",
            "Call stage.actor for presentation anim",
            "Patched LargeIslandSplitter cNumSplits = 4",
            "Pinned Wasm ABI at 0x0000..0x2000",
            "WorldHostAbi v3.0 modding",
            "SapphireHostApi v3.0 host ABI",
            "SapphireHostApi v2.1 host ABI",
            "Cooked pack as AssetKind Kind 43 (.seff)",
            "Cooked pack as AssetKind Kind 54 (.sfoo)",
            "Cooked pack as AssetKind Kind 63 (.sbar)",
            "Format Snorm16x3 vertex",
            "Saved world_birth_origin_min: i32",
            "pub ancient_epoch_hi: &'a [u8; 25_600]",
            "Target PS5 and Xbox Series X and Nintendo Switch 2",
            "Gamepad glyph DualSense haptics",
            "Legacy DualShock controller support",
            "Pair Joy-Con controllers",
            "Pinned to d2665400f live commit",
            "Validate with scan.rs v4 and .sscript v3 and .sloc v2",
            "Closed-set 88 (93 ext) / 79 / 58 / 36 PSOs",
            "Closed-set 60 (63 ext) / 53 / 38 / 26 PSOs",
            "Global CP is 80.5 d (16.10 w) across 55 early interfaces",
            "Global CP 121.0 d (24.20 w) across 74 early interfaces",
            "Global CP 147.5 d (29.50 w) across 74 early interfaces",
            "Global CP 246.0 d (49.20 w) across 74 early interfaces",
            "Pool 5 is 976.0 KiB (61 / 244 pages) ML and 8,336.0 KiB (521 / 1,536) DA",
            "Audio SPSC 1,056.0 KiB, 2.49 µs quantum, 48–62 µs SILK, 144.0 KiB NetRollbackRingV2",
            "ML ModSandboxArena 0.750 MiB pre-committed",
            "Group 0 O8 at @binding(23) and O6 at @binding(24)",
            "Pruned VertexDeformMl24 and MorphDelta2B and SZR-512",
            "Pruned cs_skin_fast_1b2b and PALETTE_SCALE_16 and subgroupShuffleXor",
            "Pruned UMONITOR and UMWAIT and WFET and pageSizeShift",
            "Legacy Cut-Alt 4-LM ALT routing with top_f_cost + top_r_cost > mu_cost",
            "stage.narrative.request_line_skip directly mutates L4 dialogue",
            "WorldSimCore v2 digest 0x77be2420bcaa7c7e",
        ]
        for s in samples:
            self.assertTrue(
                any(pat.search(s) for pat, _ in check_links.FORBIDDEN_PATTERNS),
                f"check_links.FORBIDDEN_PATTERNS failed to catch synthetic regression: {s!r}",
            )
        h21_pat = next(pat for pat, reason in check_links.FORBIDDEN_PATTERNS if reason.startswith("H21:"))
        for console_brand in ("DualSense", "DualShock", "Joy-Con", "JoyCon"):
            self.assertRegex(
                f"Neutral HID check {console_brand}",
                h21_pat,
                f"H21 zero-console lock failed to catch {console_brand!r}",
            )
        legitimate = [
            "Single-pass 2-MRT anime shading with WorldForge Epoch A, Epoch B, and Epoch C",
            "Opt-in HI9 DH-Ultra with RFC 6716 SILK Opus and mistral.rs optional backend",
            "ARM64 ASIMD + x86-64 AVX2 deterministic SIMD kernels with -C llvm-args=-fp-contract=off and -ffp-contract=off",
            "M=7 Order-15 Elliptic HIIR (-88.03 dB) and 4-Term Blackman-Nuttall 3:2 Q15 FIR (-92.02 dB)",
            "zstd 0.14.3 / libzstd 1.5.7 shared ROM dictionaries dict_id = 1 and dict_id = 2",
            "Two canonical profiles only: SimulationProfile::MobileCompact and SimulationProfile::DesktopAAA",
            "Stock LargeIslandSplitter mUseLargeIslandSplitter = true (cNumSplits = 32)",
            "Pinned Wasm ABI 0x1000..0x3000 with world_birth_origin_min: i64 and ancient_epoch_hi: &'a [u8]",
            "SapphireHostApi v5.9 / WorldHostAbi v5.9 validated by scan.rs v5, .sscript v5, .sloc v3.1, .snav v5",
            "Canonical AssetKind 1..=42 (Kind 32 .seffects, Kind 42 .sambience) + open M6 gap Kind 43..=63 + Kind 64..=82 + Kind 83..=98",
            "Switch the focal anchor cleanly; neutral HID glyphs ABXY / Cross-Circle / BAYX / KB+M (zero console targets)",
            "Live M6 bed1a153d; Uber-PSO 45 (51 ext) / 41 / 35 / 30 (reconciled 89 (92 ext) / 82 / 65 / 49); O8+O17=@30 and O6=@31",
            "Global CP 238.0 d (47.60 w) across 75 early interfaces",
            "Pool 5 = 688.0 KiB (43 / 244p) ML / 5,568.0 KiB (348 / 1,536p) DA / 7,744.0 KiB UC; Pool 3 Hard Cap 2,359,296 B (2.250 MiB) ML / 8.000 MiB DA",
            "Audio SPSC 768.0 KiB (48p), 1.07–1.37 µs peak quantum, NV3 SILK 22.2–29.6 µs, NetRollbackRingV3 96.0 KiB (6p)",
            "ML ModSandboxArena 0.500 MiB (32p = 524,288 B); wasmi 2.0.6 +0.48/+0.58 µs",
            "VertexDeformMl32, RomFacialMorphSlab, 3-mode CompactBone16, portable L34, ISB/YIELD/PAUSE, 4 KiB Luau pages, unified SZV-512",
            "Sapphire-HHL/DCO + K_dec-Portal routing",
            "Stage.narrative.request_line_skip emits deterministic InputOrigin::StageScript(PlayerSlotId) TickInput (zero direct L4 mutation)",
            "ST7 streaming memchr PII scrub completes in 1.8–3.2 ms",
            "Mobile SoC 100% native p50: 1.929–1.967 W MH 60 / 1.453–1.469 W MH 40 / 1.099–1.115 W ML 30; 38 C sun 43.4–43.8 C (0 s > 45 C)",
            "Primary 34(42)M TBDR 1,082.509 MiB (Scen A) / 1,069.441 MiB (Scen B); Row 6b 1,192.463 / 1,179.395 MiB",
            "SPBP v2.1 Warm R1 48–78 DH / 115–168 ML ms; Cold R2 58–96 DH / 130–192 ML ms; ED3a PIE 0.251–0.628 ms; M2P residual budgets 10.92 / 5.89 / 22.50 ms",
        ]
        for s in legitimate:
            self.assertFalse(
                any(pat.search(s) for pat, _ in check_links.FORBIDDEN_PATTERNS),
                f"check_links.FORBIDDEN_PATTERNS false-positived on legitimate text: {s!r}",
            )

        # Verify TBL structural + odd-backtick unescaped-pipe guard.
        bad_tbl_body = [
            "| Col A | Col B |",
            "|---|---|",
            "| `a | b` | ok |",
        ]
        bad_tbl_header = [
            "| `a | b` | Col B |",
            "|---|---|",
            "| ok | ok |",
        ]
        good_tbl = [
            "| Col A | Col B |",
            "|---|---|",
            r"| `a \| b` | ``c ` d`` |",
        ]
        self.assertTrue(list(check_links.check_unescaped_table_pipes(bad_tbl_body)), "TBL missed unescaped pipe in body code span")
        self.assertTrue(list(check_links.check_unescaped_table_pipes(bad_tbl_header)), "TBL missed unescaped pipe in header code span")
        self.assertEqual(list(check_links.check_unescaped_table_pipes(good_tbl)), [], "TBL false-positived on escaped pipe")

    def test_documented_asset_registry_matches_wire_slots(self):
        arch = (m7.D / "m7-architecture.md").read_text(encoding="utf-8")
        table = arch.split("### Canonical AssetKind", 1)[1].split("\n### ", 1)[0]
        entries = re.findall(r"`(\d+) (\w+) \((\.\w+) (v[^)]*)\)`", table)
        # 84 was for where a prop is held, which its own document says now. 85 was for a scene of several people,
        # which is a timeline now. Both stay free.
        self.assertEqual([int(n) for n, *_ in entries], [*range(1, 43), *range(64, 84), *range(86, 99)])
        self.assertEqual(len({name for _, name, _, _ in entries}), 75)
        self.assertEqual(tuple(ext for _, _, ext, _ in entries),
                         check_links.M6_PACKED_EXTS + check_links.M7_EXP_EXTS + check_links.M7_CORE_EXTS)
        bumps = [version for *_, version in entries[:42] if "→" in version]
        self.assertEqual(len(bumps), 26)
        for version in bumps:
            old, new = version[1:].split("→")
            ver = lambda s: tuple(int(p) for p in s.split("/")[0].split("."))
            self.assertGreater(ver(new), ver(old))
        sidecars = table.split("**Non-Pack Sidecars**", 1)[1]
        self.assertEqual(tuple(re.findall(r"`(\.[\w.]+)`", sidecars)), check_links.NON_PACK_EXTS)

    def test_asset_kind_gap_regex_and_early_pulls(self):
        # Exhaustively prove H19 AssetKind gap regex catches 21/21 gap IDs (43..=63) with 0/77 active false positives.
        active_ids = list(range(1, 43)) + list(range(64, 83)) + list(range(83, 99))
        self.assertEqual(len(active_ids), 77)
        indices = [k - 1 - (21 if k >= 64 else 0) for k in active_ids]
        self.assertEqual(indices, list(range(77)))
        for gap_id in range(43, 64):
            sample = f"Assigns AssetKind Kind {gap_id} (.sbad)"
            self.assertTrue(
                any(pat.search(sample) for pat, _ in check_links.FORBIDDEN_PATTERNS),
                f"AssetKind gap regex missed reserved M6 headroom slot Kind {gap_id}",
            )
        for active_id in active_ids:
            sample = f"Canonical AssetKind Kind {active_id} registered"
            self.assertFalse(
                any(pat.search(sample) for pat, _ in check_links.FORBIDDEN_PATTERNS),
                f"AssetKind gap regex false-positived on active Kind {active_id}",
            )
        self.assertFalse(
            any(pat.search("M6 headroom Kind 43..=63 unassigned") for pat, _ in check_links.FORBIDDEN_PATTERNS),
            "AssetKind gap regex false-positived on Kind 43..=63 range syntax",
        )
        # Verify all 12 post-A.receipt Earliest-Start (Mid-EST) de-risking pulls.
        joined = {k: set(refs) for k, refs in self.edges.items()}
        joined["A.receipt"] = {k for k, v in self.phase.items() if v == "A"}
        joined["H.ready"] = {k for k, v in self.phase.items() if v != "H"}
        for k, p in self.phase.items():
            if p != "A":
                joined[k].add("A.receipt")
            if p == "H":
                joined[k].add("H.ready")
        costs = {k: self.packages[k]["baseline_days"] if k in self.packages else 0.0 for k in joined}
        ds = m7.depths(joined, set(joined), costs)
        # CR0 and SC2 begin once R3 ends, and R3 waits for O4's events.
        expected_mid_est = {
            "HI0": 15.5, "NV0": 24.0, "PX0": 21.5, "IS0": 26.5, "CR0": 33.0, "SC2": 33.0,
            "WS1": 21.5, "WS2": 35.0, "WK0": 51.0, "PL2": 45.0, "GP1": 53.0, "SL1": 45.0,
        }
        for pkg, exp_est in expected_mid_est.items():
            actual_est = round(ds[pkg][0] - costs[pkg] - ds["A.receipt"][0], 2)
            self.assertAlmostEqual(actual_est, exp_est, msg=f"Mid-EST drift on {pkg}: {actual_est} != {exp_est}")


if __name__ == "__main__":
    unittest.main()
