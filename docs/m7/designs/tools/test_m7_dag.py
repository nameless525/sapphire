"""Regression tests for producer identities, fixture timing and scenario impact."""
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from textwrap import indent
import unittest
from unittest.mock import patch

if __package__:
    from . import m7
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7


class DerivedPublicationTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.manifest = self.root / "m7-manifest.json"
        self.schedule = self.root / "m7-schedule.md"
        self.outputs = {self.manifest: '{"phase": "A"}\n', self.schedule: "# A → B1\n"}
        for path in self.outputs:
            path.write_bytes(b"old")

    def test_byte_exact_readback_modes_and_no_op(self):
        self.manifest.unlink()
        self.schedule.chmod(0o640)
        mode = self.schedule.stat().st_mode
        self.assertTrue(m7.sync_derived(self.outputs, write=True))
        self.assertEqual(self.schedule.stat().st_mode, mode)
        self.assertEqual(self.schedule.read_bytes(), self.outputs[self.schedule].encode("utf-8"))
        with patch.object(os, "fsync") as flush, patch.object(os, "replace") as replace:
            self.assertFalse(m7.sync_derived(self.outputs, write=True))
            flush.assert_not_called()
            replace.assert_not_called()
        self.schedule.write_bytes(self.schedule.read_bytes().replace(b"\n", b"\r\n"))
        with self.assertRaisesRegex(SystemExit, "Stale m7-schedule"):
            m7.sync_derived(self.outputs, write=False)

    @unittest.skipUnless(os.name == "posix", "POSIX permissions and symlinks")
    def test_preflight_cannot_bypass_read_only_or_follow_links(self):
        self.schedule.chmod(0o444)
        with self.assertRaisesRegex(SystemExit, "Read-only"):
            m7.sync_derived(self.outputs, write=True)
        self.schedule.unlink()
        target = self.root / "other"
        self.schedule.symlink_to(target)
        for dangling in (True, False):
            if not dangling:
                target.write_bytes(b"untouched")
            with self.assertRaisesRegex(SystemExit, "regular file"):
                m7.sync_derived(self.outputs, write=True)
            self.assertEqual(target.exists(), not dangling)
            self.assertTrue(self.schedule.is_symlink())
        self.assertEqual(target.read_bytes(), b"untouched")
        self.assertEqual(self.manifest.read_bytes(), b"old")

    def test_failed_second_stage_leaves_both_originals_and_no_temporaries(self):
        with patch.object(os, "fsync", side_effect=[None, OSError("disk full")]), \
                self.assertRaisesRegex(SystemExit, "disk full"):
            m7.sync_derived(self.outputs, write=True)
        self.assertEqual(set(self.root.iterdir()), set(self.outputs))
        for path in self.outputs:
            self.assertEqual(path.read_bytes(), b"old")

    def test_changed_destination_during_staging_stops_all_replacements(self):
        with patch.object(os, "fsync", side_effect=lambda fd: self.schedule.write_bytes(b"edited")), \
                self.assertRaisesRegex(SystemExit, "changed during"):
            m7.sync_derived(self.outputs, write=True)
        self.assertEqual(self.manifest.read_bytes(), b"old")
        self.assertEqual(self.schedule.read_bytes(), b"edited")
        self.assertEqual(set(self.root.iterdir()), set(self.outputs))

    def test_failed_second_replace_detected_then_repaired(self):
        replace = os.replace

        def fail_second(source, target):
            self.assertEqual(source.parent, target.parent)
            if target == self.schedule:
                raise OSError("rename failed")
            replace(source, target)

        with patch.object(os, "replace", side_effect=fail_second), self.assertRaisesRegex(SystemExit, "rename failed"):
            m7.sync_derived(self.outputs, write=True)
        self.assertEqual(set(self.root.iterdir()), set(self.outputs))
        self.assertEqual(self.manifest.read_bytes(), self.outputs[self.manifest].encode())
        self.assertEqual(self.schedule.read_bytes(), b"old")
        with self.assertRaisesRegex(SystemExit, "Stale m7-schedule"):
            m7.sync_derived(self.outputs, write=False)
        with patch.object(os, "replace", wraps=replace) as retried:
            m7.sync_derived(self.outputs, write=True)
            self.assertEqual([call.args[1] for call in retried.call_args_list], [self.schedule])
        self.assertFalse(m7.sync_derived(self.outputs, write=False))


class DeliveryGraphTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.packages, cls.gates, cls.scenarios, invariants, cls.exits = m7.parse()
        cls.edges, cls.phase, _, external = m7.graph(cls.packages, cls.gates, cls.scenarios)
        cls.manifest = m7.build_manifest(cls.packages, cls.gates, cls.scenarios, invariants,
                                         cls.exits, cls.edges, cls.phase, external)

    def test_preflight_ignores_parent_checkout_overrides(self):
        overrides = {"GIT_DIR": "/other", "GIT_WORK_TREE": "/other", "GIT_OBJECT_DIRECTORY": "/other"}
        with patch.dict(os.environ, overrides), patch.object(m7.subprocess, "check_output",
                side_effect=["a" * 40, m7.subprocess.CalledProcessError(1, "git")]) as git:
            with self.assertRaisesRegex(SystemExit, "Pinned revision"):
                m7.verify_engine("target", m7.M6_IDS)
            self.assertEqual(git.call_count, 2)
            for call in git.call_args_list:
                self.assertTrue(overrides.keys().isdisjoint(call.kwargs["env"]))
                args = call.args[0]
                self.assertEqual(args[args.index("-C") + 1], "target")

    def test_manifest_reconstructs_resolved_dependencies(self):
        manifest = self.manifest
        external = set(manifest["m6_inputs"])
        producers = {**manifest["packages"], **manifest["parts"]}
        slices = manifest["work_slices"]
        self.assertEqual(slices["UX5a"], "UX5")
        self.assertEqual(slices["WS5"], "WS3")
        for key, row in producers.items():
            refs = {slices.get(k, k) for k in row["requires"] if k not in external}
            gates = {k for k, spike in manifest["spikes"].items() if key in spike["consumers"]}
            self.assertEqual(sorted(refs | gates), manifest["prerequisites"][key], key)
        # D3's props and D2's group are both built on D1, neither on the other. I9 cooks the shapes of D3's props.
        self.assertNotIn("D2", manifest["prerequisites"]["D3"])
        self.assertNotIn("D3", manifest["prerequisites"]["D5"])
        self.assertIn("D3", self.packages["I9"]["requires"])
        self.assertEqual({"D4", "D5", "D6", "D7"}, set(self.gates["D2"]["consumers"]))
        for key, inputs in {
            "I2": {"I0"}, "R1": {"I5"}, "R3.mobile": {"R0"}, "I19": {"R4"}, "L13": {"R4"}, "O16": {"R4"}, "FM5": {"FM4.delivery_manifest"},
            "UX5": {"FM5"}, "ED3": {"UX5", "L22"}, "ED5": {"ED3"},
            "WK0.contracts": {"SO6.legality_schema", "ED3.schema", "D3", "FM4.delivery_manifest"},
            "WK0": {"ED3", "WS1", "FM5"}, "IM5.morph_schema": {"WK0.contracts"},
            "SC1": {"SO6.legality_schema"}, "CR2": {"SO6"}, "NW2": {"M9", "HI8"},
            "IS8": {"BS3", "NW2"}, "ED2.spline_schema": {"ED1"},
        }.items():
            self.assertLessEqual(inputs, self.edges[key], key)

    def test_animation_work_and_fresh_release_replays(self):
        ids = [f"AK{i}" for i in range(12, 21)]
        self.assertEqual([self.packages[k]["baseline_days"] for k in ids],
                         [23, 23, 32, 23.5, 20.5, 22.5, 17.5, 20, 12])
        self.assertEqual([self.packages[k]["phase"] for k in ids], list("QQRQRRRRS"))
        self.assertLessEqual(set(ids[:-1]), self.edges["AK20"])
        self.assertIn("AK18", self.edges["LC9"])
        self.assertEqual(self.exits["63"]["checkpoints"],
                         {"Q": ["S117", "S118", "S120"], "R": ["S119", "S121"]})
        self.assertEqual(self.exits["64"]["checkpoints"],
                         {stage: ["S122", "S123", "S124"] for stage in ("R", "S")})
        self.assertIn("PX5", self.scenarios["S124"]["packages"])
        self.assertLessEqual({"NV1", "NV5", "CR2"}, set(self.scenarios["S125"]["packages"]))
        runs = m7.fixture_runs(self.scenarios)
        editions = [(f"S{i}", p) for i, p in enumerate("QQRQRSSS", 117)]
        for stage in ("S", "final"):
            self.assertEqual([(r["scenario"], r["phase"]) for r in runs["S125"][stage]], editions)
        for ordinal, key in enumerate(ids, 117):
            with self.subTest(key=key):
                impact = m7.impact_report([key], self.edges, self.packages, self.scenarios, self.exits)
                self.assertIn(f"S{ordinal}", impact["scenario_phases"])
                self.assertEqual(impact["exit_evidence"]["65"]["checkpoints"],
                                 {"S": ["S125"], "final": ["S125"]})
        for stage in ("S", "final"):
            reruns = {k: v.copy() for k, v in m7.RERUNS.items()}
            reruns["S125"][stage] = reruns["S125"][stage][:-1]
            with patch.object(m7, "RERUNS", reruns), self.assertRaisesRegex(SystemExit, "Exit 65"):
                m7.parse()

    def test_animation_qualification_producers_cannot_be_silently_delayed(self):
        for sid, stage, k in (("S118", "Q", "AK12"), ("S119", "R", "AK15"),
                              ("S122", "S", "CR2"), ("S123", "S", "LC9"),
                              ("S124", "R", "PX5"), ("S124", "R", "WS1"),
                              ("S124", "S", "AK17"), ("S124", "S", "LC9"),
                              ("S125", "S", "NV1"), ("S125", "final", "NV5")):
            with self.subTest(sid=sid, stage=stage, k=k):
                checks = m7.scenario_receipts(self.packages, self.scenarios, self.exits)
                del checks[sid][k]["roles"][stage]
                with self.assertRaisesRegex(SystemExit, f"Missing {k} owner at {sid}"):
                    m7.check_animation(self.scenarios, self.exits, checks)
        checks = m7.scenario_receipts(self.packages, self.scenarios, self.exits)
        checks["S124"]["AK17"]["roles"]["R"] = "owner"
        with self.assertRaisesRegex(SystemExit, "Premature AK17"):
            m7.check_animation(self.scenarios, self.exits, checks)
        del checks["S124"]["AK17"]["roles"]["R"]
        checks["S125"]["LC9"]["via"]["final"].remove("S124")
        with self.assertRaisesRegex(SystemExit, "Missing LC9 from S124"):
            m7.check_animation(self.scenarios, self.exits, checks)

    def test_animation_input_retests_and_aliases(self):
        def impact(k):
            return m7.impact_report([k], self.edges, self.packages, self.scenarios, self.exits)

        self.assertIn("AK15", self.edges["AK14"])
        self.assertNotIn("LC9", self.edges["AK20"])
        for k, cases in (("AK12", ["S117", "S118", "S121", "S122", "S124", "S125"]),
                         ("AK15", ["S119", "S120", "S125"])):
            self.assertLessEqual(set(cases), set(impact(k)["scenario_phases"]))
        self.assertEqual(impact("AK17")["scenario_phases"]["S124"], ["S"])
        for alias, key in {"AK1b": "AK1", "AK3a": "AK3", "AK5a": "AK5", "AK11": "ST4"}.items():
            self.assertEqual(impact(alias)["scenario_phases"], impact(key)["scenario_phases"])

    def test_campaign_work_is_parallel_between_contract_and_live_join(self):
        track = {k: row for k, row in self.packages.items() if row["track"] == "LC"}
        streams = {f"LC{i}" for i in range(1, 18) if i != 9}
        self.assertEqual(set(track), {"LC0", *streams, "LC9"})
        self.assertEqual({k: row["phase"] for k, row in track.items()},
                         {"LC0": "Q", **dict.fromkeys(streams, "R"), "LC9": "S"})
        self.assertEqual([track[f"LC{i}"]["baseline_days"] for i in range(18)],
                         [15.5, 18, 22.5, 20.5, 25, 28, 21, 29.5, 40.5, 15, 23.5, 23.5, 23.5, 24.5, 21, 28.5, 29, 28.5])
        for key in streams:
            self.assertEqual(self.edges[key] & track.keys(), {"LC0"}, key)
        self.assertIn("CR0", self.edges["LC5"])
        self.assertNotIn("CR2", self.edges["LC5"])
        self.assertNotIn("HI6", self.edges["LC14"])
        self.assertLessEqual(streams | {"MD4", "BS3", "NW1", "NW2", "NW4", "NW5", "IS8",
                                        "SC5", "ST6", "ST7", "PX6", "NV5", "CB6", "HI6"},
                             self.edges["LC9"])

    def test_campaign_join_covers_every_live_fixture_provider(self):
        case = self.scenarios["S113"]
        self.assertIn("HI6", case["packages"])
        result = m7.impact_report(["HI6"], self.edges, self.packages, self.scenarios, self.exits)
        order = result["retest_producers_first"]
        self.assertLess(order.index("HI6"), order.index("LC9"))
        self.assertEqual(result["scenario_phases"]["S113"], ["S"])
        self.assertEqual(result["scenario_phases"]["S108"], ["S", "final"])
        # A new fixture owner needs a path to the join even if it hasn't
        # been added to the explicit list of direct integration inputs.
        extra = dict(case, packages=[*case["packages"], "HI9"])
        with self.assertRaisesRegex(SystemExit, "Missing S108.S providers for LC9.*HI9"):
            m7.graph(self.packages, self.gates, {**self.scenarios, "S113": extra})

    def test_manifest_rejects_weakened_admission_or_campaign_before_publication(self):
        register = m7.D / "m7-acceptance.md"
        read = Path.read_text
        source = read(register, encoding="utf-8")
        for token, replacement, diagnostic in (
                ("HI2, PX5, VX4, HI9 |", "HI2, PX5, VX4 |", "S39.*HI9"),
                ("UX5, VX4@R |", "UX5 |", "S98.*VX4"),
                ("UX5, VX4@R |", "UX5, VX4 |", "S98.*VX4"),
                ("ST8 + NW1, HI9 |", "ST8 + NW1 |", "S100.*HI9"),
                ("NW2@S, WS1@S |", "NW2@S |", "S102.*WS1"),
                ("NW2@S, WS1@S |", "NW2@S, WS1 |", "S102.*WS1"),
                ("IS5, SL3, SL5, MD2", "IS5, SL5, MD2", "S102.*SL3"),
                ("BS2, WK0, BI7", "BS2, BI7", "S105.*WK0"),
                ("SL3, CR2, NW1, NW2@S", "SL3, CR2, NW2@S", "S105.*NW1"),
                ("NV3 + AK4, FM5, UX5, UX6 |", "NV3 + AK4, FM5, UX5 |", "Missing UX6 owner at S76.Q"),
                ("PX6, UX3, UX6, UX12", "PX6, UX6, UX12", "S108.S.*UX3"),
                ("PX6, UX3, UX6, UX12", "PX6, UX3, UX6@final, UX12", "S108.S.*UX6"),
                ("UX6, UX12, NV3, ST8", "UX6, UX12, ST8", "S108.S.*NV3"),
                ("| LC9, NW1, NW2, NW4, NW5,", "| NW1, NW2, NW4, NW5,", "S108.S.*LC9"),
                ("ST8, WS1, ED5, PX5 | [Sapphire Valley]", "ST8, WS1, PX5 | [Sapphire Valley]", "S108.S.*ED5"),
                ("LC1–LC6@S, NW1, NW2@S", "LC1–LC6@S, NW1, NW2", "S107.R.*NW2"),
                ("LC7, LC8, ED7, GK0 + ST3, MD2", "LC7, LC8, ED7, GK0 + MD2", "S107.R.*ST3"),
                ("| S108, G1–G10 |", "| S108 |", "Exit 62 requires")):
            self.assertEqual(source.count(token), 1)
            def changed(path, *args, **kwargs):
                return source.replace(token, replacement) if path == register else read(path, *args, **kwargs)

            with self.subTest(token=token), patch.object(Path, "read_text", changed), \
                    patch.object(m7, "sync_derived") as publish, self.assertRaisesRegex(SystemExit, diagnostic):
                m7.main(["--write"])
            publish.assert_not_called()
        without_thermal = [sid for sid in m7.RERUNS["S100"]["S"] if sid != "S98"]
        with patch.dict(m7.RERUNS["S100"], {"S": without_thermal}), \
                self.assertRaisesRegex(SystemExit, "Missing S98 rerun at S100.S"):
            m7.parse()
        with patch.dict(m7.RERUNS["S77"], {"S": ["S75"]}), \
                self.assertRaisesRegex(SystemExit, "Missing UX6 from S76 at S77.S"):
            m7.parse()
        for stage in ("S", "final"):
            partial = m7.RERUNS["S108"][stage][:-1]
            with patch.dict(m7.RERUNS["S108"], {stage: partial}), \
                    self.assertRaisesRegex(SystemExit, "Incomplete campaign qualification"):
                m7.parse()

    def test_campaign_receipt_orders_work_without_inventing_code_dependencies(self):
        gate = self.manifest["campaign_receipt"]
        self.assertEqual(gate["checkpoint"], "S107.Q")
        self.assertEqual(set(gate["requires"]), {"LC0", "ED7", "GK0"})
        self.assertEqual(set(gate["consumers"]), set(self.gates["LC0"]["consumers"]))
        self.assertTrue({"ED7", "GK0"}.isdisjoint(self.edges["LC2"]))
        joined = m7.release_barriers(self.edges, self.phase)
        self.assertLessEqual(set(gate["requires"]), joined["LC2"])
        # A changed S107.Q owner set must invalidate the scheduling contract.
        case = self.scenarios["S107"]
        missing = dict(case, packages=[k for k in case["packages"] if k != "ED7"])
        with self.assertRaisesRegex(SystemExit, "S107.Q release barrier"):
            m7.graph(self.packages, self.gates, {**self.scenarios, "S107": missing})

    def test_campaign_impact_confirms_unchanged_inputs_without_invalidating_them(self):
        with redirect_stdout(StringIO()) as out:
            m7.main(["--impact", "LC1", "--json"])
        report = json.loads(out.getvalue())
        self.assertEqual(report["campaign_receipt"], dict(
            checkpoint="S107.Q", requires=["LC0", "ED7", "GK0"],
            consumers=["LC1", "LC9"], unchanged_inputs=["LC0", "ED7", "GK0"]))
        self.assertEqual(report["invalidate_consumers_first"], ["LC9", "LC1"])
        self.assertEqual(report["retest_producers_first"], ["A.receipt", "LC1", "LC9"])
        self.assertEqual(report["scenario_phases"]["S107"], ["S"])
        with redirect_stdout(StringIO()) as human:
            m7.main(["--impact", "LC1"])
        self.assertIn("Before retesting LC1, confirm S107.Q from LC0, ED7 and GK0 together.",
                      human.getvalue().splitlines())

        # Upstream changes can reach the same gate with some or all inputs changed.
        for key, unchanged in (("LC0", ["ED7", "GK0"]), ("ED7", [])):
            with self.subTest(change=key):
                result = m7.impact_report([key], self.edges, self.packages, self.scenarios, self.exits)
                receipt = result["campaign_receipt"]
                order = result["retest_producers_first"]
                self.assertEqual(receipt["unchanged_inputs"], unchanged)
                self.assertEqual(receipt["consumers"], [k for k in order if k in self.gates["LC0"]["consumers"]])
                for owner in set(receipt["requires"]) - set(unchanged):
                    self.assertLess(order.index(owner), order.index(receipt["consumers"][0]))

    def test_campaign_impact_preserves_source_editions_at_both_qualification_runs(self):
        def impact(key):
            return m7.impact_report([key], self.edges, self.packages, self.scenarios, self.exits)

        cases = [f"S{i}" for i in (*range(101, 108), *range(109, 117))]
        spike = impact("LC0")
        self.assertEqual(set(spike["invalidate_consumers_first"]), {f"LC{i}" for i in range(18)} | {"AK18", "AK20"})
        self.assertEqual(spike["exit_evidence"]["61"]["checkpoints"],
                         {"Q": ["S107"], "R": cases, "S": cases})
        # LC7 authors and LC8 exercises the same campaign in S107.
        extra = {1: [110, 115], 2: [115], 3: [113], 4: [110, 111],
                 5: [113, 114, 115], 6: [112], 7: [116], 8: [116],
                 **{i: [116] for i in range(10, 17)}}
        for i in (*range(1, 9), *range(10, 18)):
            sid = "S107" if i in (7, 8) else f"S{100+i if i < 7 else 99+i}"
            key = f"LC{i}"
            with self.subTest(stream=key):
                result = impact(key)
                expected_order = ["LC9", "AK20", "AK18", key] if i == 17 else ["LC9", key]
                self.assertEqual(result["invalidate_consumers_first"], expected_order)
                expected = {sid: ["R", "S"], "S108": ["S", "final"],
                            "S123": ["R", "S"] if i == 17 else ["S"], "S124": ["S"], "S125": ["S", "final"]}
                expected.update({f"S{n}": ["S"] for n in extra.get(i, [])})
                if i <= 6:
                    # LC0 fixtures cover the editor until the live authoring trial.
                    expected["S107"] = ["S"]
                if key == "LC5":
                    # Ecology participates in the site revisit only at the live join.
                    expected["S103"] = ["S"]
                self.assertEqual(result["scenario_phases"], expected)
                self.assertEqual(result["scenario_exits"], ["61", "62", "64", "65"])

        # Requalifying the joined build repeats S editions without reopening Exit 61.
        joined = impact("LC9")
        self.assertEqual(joined["campaign_receipt"]["consumers"], ["LC9"])
        self.assertEqual(joined["scenario_phases"], {"S108": ["S", "final"], "S123": ["S"], "S124": ["S"], "S125": ["S", "final"]})
        self.assertEqual(joined["scenario_exits"], ["62", "64", "65"])
        self.assertIn("62", joined["invariant_exits"])
        self.assertEqual(joined["exit_evidence"]["62"]["checkpoints"],
                         {"S": ["S108"], "final": ["S108"]})
        for p in ("S", "final"):
            self.assertEqual(joined["fixture_runs"]["S108"][p],
                             [dict(scenario=sid, phase="S", fixtures=[]) for sid in cases])

    def test_campaign_direct_and_transitive_live_checks(self):
        # Ignore transitive code edges to check exactly which live trials consume each input.
        edges = dict.fromkeys(self.edges, set())
        cases = [f"S{i}" for i in (*range(101, 108), *range(109, 117))]
        for key, affected in (("NW1", cases), ("NW2", cases), ("SC5", ["S102", "S109"]),
                              ("WS1", ["S102"])):
            with self.subTest(package=key):
                report = m7.impact_report([key], edges, self.packages, self.scenarios, self.exits)
                self.assertEqual(report["exit_evidence"]["61"]["checkpoints"], {"S": affected})
                self.assertEqual(report["exit_evidence"]["62"]["checkpoints"],
                                 {"S": ["S108"], "final": ["S108"]})

        # The NW2 delay on the co-op trial cannot hide earlier code consumers.
        network = m7.impact_report(["NW2"], self.edges, self.packages, self.scenarios, self.exits)
        self.assertEqual(network["exit_evidence"]["61"]["checkpoints"],
                         {"R": ["S102", "S103", "S106", "S109"], "S": cases})

    def test_each_m6_input_reaches_exactly_its_declared_consumers_and_dependents(self):
        index = self.manifest["m6_consumers"]
        self.assertEqual(len(index), 46)
        self.assertEqual(list(index), sorted(m7.M6_IDS))
        self.assertEqual(list(index), self.manifest["m6_inputs"])
        self.assertEqual(index, m7.m6_consumers(self.packages))
        producers = {**self.manifest["packages"], **self.manifest["parts"]}
        complete = m7.completion_dependencies(self.edges)
        self.assertEqual(set(complete), set(producers))
        self.assertTrue(all(m7.M6_IDS.isdisjoint(refs) for refs in complete.values()))
        for key, direct in index.items():
            with self.subTest(key=key):
                self.assertTrue(direct)
                self.assertEqual(direct, sorted(k for k, row in producers.items() if key in row["requires"]))
                report = m7.impact_report([key], self.edges, self.packages, self.scenarios, self.exits)
                self.assertEqual(report["requested"], [key])
                self.assertEqual(report["m6_consumers"], {key: direct})
                self.assertEqual(report["roots"], direct)
                expected = set(direct) | {
                    part for part in m7.PARTS
                    if part.split(".")[0] in direct and part not in m7.M6_INTERFACE_EXEMPT
                }
                while True:
                    more = {k for k, refs in complete.items() if refs & expected} - expected
                    if not more:
                        break
                    expected.update(more)
                self.assertEqual(set(report["invalidate_consumers_first"]), expected)
                self.assertTrue(m7.M6_IDS.isdisjoint(report["retest_producers_first"]))

    def test_supplemental_evidence_routes_are_valid_and_independent(self):
        support = self.manifest["m6_support"]
        self.assertEqual(set(support), m7.M6_SUPPORT.keys() | m7.M6_LINE77_SUPPORT.keys() | m7.M6_LINE78_SUPPORT.keys())
        self.assertTrue(set(support).isdisjoint(self.manifest["m6_inputs"]))
        self.assertEqual((len(m7.M6_SUPPORT), len(m7.M6_LINE77_SUPPORT)), (24, 44))
        self.assertEqual((len(support), sum(len(row["consumers"]) for row in support.values())), (75, 194))
        self.assertIn("proxy_distance", support["G3"]["review"])
        # Line 77 took both measured last steps, so neither earlier form may come back.
        self.assertIn("Mobile-Low draws no terrain lamp lists", support["W13e"]["review"])
        self.assertIn("open wet on every tier", support["W24b"]["review"])
        self.assertNotIn("sheltered ground dry", support["W24b"]["review"])
        self.assertEqual(set(support["H6b"]["consumers"]), {"WL8", "M12", "BI1", "BI5", "BI6"})
        self.assertTrue({"WL8", "HI8", "CC1"} <= set(support["V8b"]["consumers"]))
        self.assertEqual(set(support["G4b"]["consumers"]), {"L1", "VX4", "BI3", "BI4", "AN6", "WL8"})
        self.assertTrue({"O1", "BI1", "WL8", "VX1"} <= set(support["V14b"]["consumers"]))
        for key, route in support.items():
            with self.subTest(key=key):
                roots = route["consumers"]
                self.assertEqual(roots, sorted(set(roots)))
                self.assertTrue(route["review"].strip() and roots)
                self.assertTrue(set(roots) <= self.edges.keys())
                report = m7.impact_report([key], self.edges, self.packages, self.scenarios, self.exits)
                self.assertEqual(report["roots"], roots)
                self.assertEqual(report["m6_consumers"], {})
                self.assertEqual(report["m6_support"], {key: route})
                self.assertTrue(set(roots) <= set(report["invalidate_consumers_first"]))
                self.assertTrue(set(support).isdisjoint(report["retest_producers_first"]))

        for table, key, ids in [(m7.M6_SUPPORT, "D3", "BI5"), (m7.M6_SUPPORT, "Y1", "BI5 BI5"),
                                (m7.M6_SUPPORT, "Y1", "Unknown"), (m7.M6_LINE77_SUPPORT, "W10", "BI5"),
                                (m7.M6_LINE77_SUPPORT, "Y1", "BI5"), (m7.M6_LINE77_SUPPORT, "V8b", "Unknown"),
                                (m7.M6_LINE78_SUPPORT, "Y1", "BI5"), (m7.M6_LINE78_SUPPORT, "W16d", "BI3"),
                                (m7.M6_LINE78_SUPPORT, "W10", "BI1"), (m7.M6_LINE78_SUPPORT, "S1g", "Unknown")]:
            with self.subTest(key=key, ids=ids), patch.dict(table, {key: (ids, "test")}):
                with self.assertRaisesRegex(SystemExit, "M6 review"):
                    m7.graph(self.packages, self.gates, self.scenarios)

    def test_line78_changes_route_to_all_readers_without_scheduling_edges(self):
        expected = {
            "S1f": ["BI3", "BI4", "WL4"],
            "S1g": ["BI3", "BI4", "HI1", "WL11"],
            "V5d": ["BI1", "BI6", "WL12"],
            "V5e": ["BI3", "BI6", "WL8"],
            "V8d": ["CC0", "HI8", "WL8"],
            "Y5e": ["BI6", "VX4"],
            "W16f": ["BI3", "ED5", "WL11"],
        }
        self.assertEqual(set(m7.M6_LINE78_SUPPORT), set(expected))
        with redirect_stdout(StringIO()) as output:
            m7.main(["--impact-each", *expected, "--json"])
        reports = json.loads(output.getvalue())
        self.assertEqual([r["requested"] for r in reports], [[key] for key in expected])
        for (key, readers), report in zip(expected.items(), reports):
            with self.subTest(key=key):
                self.assertEqual(report["roots"], readers)
                self.assertIn(m7.M6_LINE78[:9], report["m6_support"][key]["review"])
                self.assertEqual(report["m6_handoff"]["status"], "unverified")
        self.assertIn("per-pixel", self.manifest["m6_support"]["W16f"]["review"])
        self.assertIn("W16f", self.manifest["m6_handoff"]["review_required"])
        with patch.dict(m7.M6_LINE78_SUPPORT, clear=True):
            edges, _, _, external = m7.graph(self.packages, self.gates, self.scenarios)
        self.assertEqual(edges, self.edges)
        self.assertEqual(external, m7.M6_IDS)

    def test_review_routes_separate_wind_weather_and_water(self):
        report = m7.impact_report(["Y3", "Y1", "H1a", "W9", "W7", "BI1"],
                                  self.edges, self.packages, self.scenarios, self.exits)
        self.assertEqual(report["m6_consumers"]["Y3"], ["L13", "R1", "R13"])
        self.assertTrue({"I5", "R1", "WL7", "BI3"} <= set(report["m6_support"]["Y1"]["consumers"]))
        self.assertEqual(report["m6_support"]["W7"]["consumers"], ["AN6", "WL8"])
        self.assertTrue({"AN6", "WL8"}.isdisjoint(report["m6_consumers"]["W9"]))
        self.assertTrue({"WL13", "BI6", "O13"} <= set(report["m6_consumers"]["W9"]))
        self.assertIn("M12.water_query", report["roots"])
        self.assertTrue(report["protected_foundation"])
        self.assertEqual(report["m6_handoff"]["status"], "unverified")
        self.assertIn("SO3", self.manifest["packages"])
        self.assertIn("BI6.sim_weather", self.edges["SO3"])

    def test_prerequisite_migrations_have_early_owners(self):
        index = self.manifest["m6_consumers"]
        for key, owners in {"W12b": {"D3", "BI4"}, "U9": {"Q21", "UX0"}, "A23": {"O2"},
                            "N14": {"VX0", "VX3"}, "G1b": {"BI3"}, "A1": {"I10", "AK0"}}.items():
            self.assertLessEqual(owners, set(index[key]))
        terrain = m7.impact_report(["W12b"], self.edges, self.packages, self.scenarios, self.exits)
        self.assertTrue(terrain["protected_foundation"])
        self.assertIn("S17", terrain["scenario_phases"])
        self.assertIn("A", terrain["scenario_phases"]["S17"])
        for pane in ("FM6", "AK1", "VX5", "AI3", "UX2", "UX5"):
            self.assertIn("ED3.schema", self.edges[pane])
            self.assertIn(pane, self.edges["ED3"])

    def test_inherited_input_reaches_only_dependent_interfaces(self):
        mobile = m7.impact_report(["A8"], self.edges, self.packages, self.scenarios, self.exits)
        self.assertEqual(mobile["roots"], ["AN5", "R3"])
        # The early part of R3 doesn't need it, and it's looked at again with R3 all the same.
        self.assertEqual(mobile["retest_producers_first"][:4], ["R3.mobile", "I20.capture", "I11", "A.receipt"])
        self.assertTrue(mobile["protected_foundation"])
        self.assertIn("A", mobile["scenario_phases"]["S14"])
        self.assertIn("7", mobile["scenario_exits"])

        timeline = m7.impact_report(["A9"], self.edges, self.packages, self.scenarios, self.exits)
        self.assertLessEqual({"AI3", "ED3"}, set(timeline["roots"]))
        owned = {"AI3.blackboard_schema", "ED3.schema"}
        # B01: direct M6 consumers propagate invalidation to their owned early interfaces.
        self.assertLessEqual(owned, set(timeline["invalidate_consumers_first"]))
        self.assertFalse(timeline["protected_foundation"])
        mixed = m7.impact_report(["A9", "ED3", "AI3a"], self.edges, self.packages, self.scenarios, self.exits)
        self.assertEqual(mixed["roots"], timeline["roots"])
        self.assertEqual(mixed["work_slices"], {"AI3a": "AI3"})
        self.assertLessEqual(owned, set(mixed["invalidate_consumers_first"]))
        with patch.object(m7, "M6_INTERFACE_EXEMPT", frozenset(owned)):
            exempted = m7.impact_report(["A9"], self.edges, self.packages, self.scenarios, self.exits)
            self.assertTrue(owned.isdisjoint(exempted["invalidate_consumers_first"]))
            explicit = m7.impact_report(["A9", "ED3", "AI3a"], self.edges, self.packages, self.scenarios, self.exits)
            self.assertLessEqual(owned, set(explicit["invalidate_consumers_first"]))

    def test_mixed_m6_and_m7_impact_rechecks_the_global_handoff(self):
        args = ["--impact", "W10", "L32", "--impact", "N14", "W10"]
        with patch.object(m7, "sync_derived") as publish:
            with redirect_stdout(StringIO()) as out:
                m7.main([*args, "--json"])
            with redirect_stdout(StringIO()) as human:
                m7.main(args)
            publish.assert_not_called()
        report = json.loads(out.getvalue())
        self.assertEqual(report["requested"], ["L32", "N14", "W10"])
        consumers = report["m6_consumers"]
        self.assertEqual(list(consumers), ["N14", "W10"])
        self.assertEqual(consumers["N14"], ["VX0", "VX3"])
        self.assertIn("BI1", consumers["W10"])
        self.assertEqual(report["roots"], sorted({"L32", "VX0", "VX3", *consumers["W10"]}))
        self.assertLessEqual({"L36", "VX7", "BI2"}, set(report["invalidate_consumers_first"]))
        self.assertIn("H.ready", report["retest_producers_first"])
        self.assertEqual(report["m6_handoff"]["status"], "unverified")
        review = report["m6_handoff"]["review_required"]
        for term in ("v0.3.0", "all 46 inputs", "indirect consumers", "cannot authorize M7-A"):
            self.assertIn(term, review)
        lines = human.getvalue().splitlines()
        self.assertIn("M6 handoff unverified. " + review, lines)
        for key, ids in consumers.items():
            self.assertIn(f"Direct M7 consumers of {key}: " + " ".join(ids), lines)

    def test_join_requalifies_the_game_without_reopening_private_probes(self):
        owners = ["ED12", "ED13", "ED14"]
        join = self.manifest["finish_joins"]["D3"]
        self.assertEqual(join["requires"], owners)
        self.assertEqual((join["reserved_half_days"], join["rerun"]), (1, "D1"))
        self.assertIn("all five integrated game links", join["scope"])
        for key in ("D1", "D2", "D3"):
            self.assertTrue(set(owners).isdisjoint(self.manifest["prerequisites"][key]))

        def report(*ids):
            with redirect_stdout(StringIO()) as out:
                m7.impact(ids, self.edges, self.packages, self.scenarios, self.exits)
            return dict(line.split(": ", 1) for line in out.getvalue().splitlines() if ": " in line)

        for owner in owners:
            with self.subTest(owner=owner):
                result = report(owner)
                consumers = result["Consumers first"].split()
                self.assertLess(consumers.index("D9"), consumers.index("D3"))
                self.assertLess(consumers.index("D3"), consumers.index(owner))
                self.assertTrue({"D1", "D2"}.isdisjoint(consumers))
                self.assertEqual(set(owners).intersection(consumers), {owner})
                rerun = result["Finish-only requalification"]
                for term in ("D3", "final half-day", *owners, "Rerun D1", join["scope"]):
                    self.assertIn(term, rerun)
        self.assertIn("Finish-only requalification", report("D3"))
        self.assertNotIn("Finish-only requalification", report("D4"))
        self.assertTrue(set(owners).isdisjoint(self.edges["D3"]))

    def test_retest_order_respects_affected_edges_joins_and_release_gates(self):
        complete = m7.completion_dependencies(self.edges)
        for roots in (["D0"], ["ED13"], ["L32"], ["AK7", "I20.capture", "L34"], ["D2", "AK10"]):
            with self.subTest(roots=roots), redirect_stdout(StringIO()) as buf:
                m7.impact(roots, self.edges, self.packages, self.scenarios, self.exits)
                report = dict(line.split(": ", 1) for line in buf.getvalue().splitlines() if ": " in line)
                rerun = report["Retest producers first"].split()
                invalidate = report["Consumers first"].split()
                self.assertEqual(len(rerun), len(set(rerun)))
                self.assertEqual(invalidate, [k for k in reversed(rerun) if k in self.phase])
                positions = {k: i for i, k in enumerate(rerun)}
                self.assertEqual("H.ready" in positions, any(self.phase[k] == "H" for k in invalidate))
                for k in invalidate:
                    for predecessor in complete[k].intersection(positions):
                        self.assertLess(positions[predecessor], positions[k], (predecessor, k))
                    self.assertEqual(positions[k] < positions["A.receipt"], self.phase[k] == "A")
                    if "H.ready" in positions:
                        self.assertLess(positions["A.receipt"], positions["H.ready"])
                        self.assertEqual(positions[k] > positions["H.ready"], self.phase[k] == "H")
                if roots == ["L32"]:
                    self.assertEqual(set(invalidate), {"L32", "L33.stet_schema", "L33", "L34", "L35", "L36"})

    def test_impact_json_matches_human_closure_and_is_order_independent(self):
        ids = ["L32", "ED12", "UX5a", "UX5", "ED12"]
        with patch.object(m7, "sync_derived") as publish:
            with redirect_stdout(StringIO()) as out:
                m7.main(["--impact", *ids, "--json"])
            with redirect_stdout(StringIO()) as reordered:
                m7.main(["--json", "--impact", "ED12", "UX5", "UX5a", "L32"])
            with redirect_stdout(StringIO()) as human:
                m7.main(["--impact", *ids])
            publish.assert_not_called()
        self.assertEqual(out.getvalue(), reordered.getvalue())
        report = json.loads(out.getvalue())
        self.assertEqual(report["schema"], 1)
        self.assertEqual(report["requested"], sorted(set(ids)))
        self.assertEqual(report["roots"], ["ED12", "L32", "UX5"])
        self.assertEqual(report["m6_consumers"], {})
        self.assertNotIn("Direct M7 consumers of", human.getvalue())
        self.assertEqual(report["work_slices"], {"UX5a": "UX5"})
        self.assertEqual(report["finish_joins"], self.manifest["finish_joins"])
        self.assertTrue({"D1", "D2", "ED13", "ED14"}.isdisjoint(report["invalidate_consumers_first"]))
        self.assertEqual(report["scenario_phases"]["S39"], ["A", "L", "final"])
        self.assertTrue(report["protected_foundation"])
        self.assertEqual(report["m6_handoff"]["status"], "unverified")
        self.assertEqual(report["invariants"], [f"G{i}" for i in range(1, 11)])
        lines = human.getvalue().splitlines()
        self.assertIn("Protected M7-A foundation affected.", lines)
        self.assertIn("Finish-only requalification: " + m7.finish_join_text("D3"), lines)
        fields = dict(line.split(": ", 1) for line in lines if ": " in line)
        for label, key in (("Consumers first", "invalidate_consumers_first"),
                           ("Retest producers first", "retest_producers_first"),
                           ("Scenarios", "scenario_phases"), ("Scenario exits", "scenario_exits"),
                           ("Invariant exits", "invariant_exits")):
            self.assertEqual(fields[label].split(), list(report[key]))
        self.assertEqual({k: v.split() for k, v in fields.items() if k.startswith("Fixtures at ")},
                         {f"Fixtures at {sid} ({p})": ids for sid, runs in report["scenario_reruns"].items()
                          for p, ids in runs.items()})

    def test_impact_json_keeps_only_affected_checkpoints_and_engine_stdout_clean(self):
        blobs = ["a" * 40, m7.M6, "plan", *(line for _, line in m7.M6_SOURCE_PINS)]
        statuses = {dep: "pending" for dep in m7.M6_PENDING_GATES}
        with patch.object(m7.subprocess, "check_output", side_effect=blobs), \
                patch.object(m7, "m6_input_statuses", return_value=statuses), \
                redirect_stdout(StringIO()) as out, redirect_stderr(StringIO()) as err:
            m7.main(["--engine", "engine", "--impact", "L32", "--json"])
        self.assertIn("M6 historical preflight only", err.getvalue())
        report = json.loads(out.getvalue())
        self.assertEqual(report["m6_handoff"]["status"], "unverified")
        self.assertEqual(report["retest_producers_first"][:2], ["A.receipt", "H.ready"])
        self.assertIsNone(report["campaign_receipt"])
        self.assertNotIn("S108", report["scenario_phases"])
        self.assertIn("62", report["invariant_exits"])
        for note in ("affected S108 cells", "at most two reruns per cell", "invalidates the H wave",
                     "campaign lock requires both"):
            self.assertIn(note, report["campaign_retest_if_changed"])
        self.assertFalse(report["protected_foundation"])
        self.assertFalse(report["finish_joins"])
        self.assertEqual(report["scenario_phases"], {"S21": ["H"], "S24": ["H"], "S43": ["H"]})
        self.assertEqual(report["scenario_reruns"], {"S24": {"H": ["S21"]}})
        self.assertEqual(report["scenario_exits"], ["14", "16", "30"])
        self.assertIn("62", report["invariant_exits"])
        self.assertEqual(report["sign_off_exit"], "28")

    def test_impact_json_fails_before_output_or_publication(self):
        for args in ([], ["--write"], ["--write", "--impact", "ED12"], ["--impact", "L32", "D1a"],
                     ["--impact", "D1a", "--impact", "L32"], ["--impact", "A8", "W11", "W99", "L32"],
                     ["--impact", "W10", "K3"], ["--impact", "T17", "N14"]):
            with self.subTest(args=args), patch.object(m7, "sync_derived") as publish, \
                    redirect_stdout(StringIO()) as out, redirect_stderr(StringIO()):
                with self.assertRaises(SystemExit):
                    m7.main(["--json", *args])
                publish.assert_not_called()
                self.assertEqual(out.getvalue(), "")
        with patch.object(Path, "read_text", return_value=""), redirect_stdout(StringIO()) as out, \
                self.assertRaises(SystemExit):
            m7.main(["--impact", "L32", "--json"])
        self.assertEqual(out.getvalue(), "")

    def test_independent_impact_preserves_order_repeats_and_live_input_routes(self):
        ids = ["ED12", "R3.mobile", "Y1", "W10", "UX5a", "LC1", "LC1"]
        expected = [m7.impact_report([name], self.edges, self.packages, self.scenarios, self.exits)
                    for name in ids]
        with patch.object(m7, "parse", wraps=m7.parse) as read, patch.object(m7, "sync_derived") as publish, \
                redirect_stdout(StringIO()) as out:
            m7.main(["--impact-each", *ids[:3], "--json", "--impact-each", *ids[3:]])
        read.assert_called_once()
        publish.assert_not_called()
        self.assertEqual(json.loads(out.getvalue()), expected)
        self.assertNotIn("D3", expected[-1]["retest_producers_first"])
        with redirect_stdout(StringIO()) as out:
            m7.main(["--impact-each", "ED12", "--json"])
        self.assertEqual(json.loads(out.getvalue()), expected[:1])

    def test_batch_evidence_is_independent_and_built_once(self):
        requests = [["ED12", "W10", "LC1"]] * 2
        with patch.object(m7, "scenario_receipts", wraps=m7.scenario_receipts) as receipts:
            batch = m7.impact_reports(requests, self.edges, self.packages, self.scenarios, self.exits)
            first = next(batch)
            expected = json.loads(json.dumps(first))
            first["fixture_runs"]["S108"]["S"].clear()
            first["invariant_exits"].clear()
            first["m6_consumers"]["W10"].clear()
            self.assertEqual(next(batch), expected)
        receipts.assert_called_once()

    def test_independent_batch_rejects_bad_tail_and_conflicting_modes_before_output(self):
        for suffix in ([], ["--json", "--impact", "W10"], ["--write", "--json"], ["bad", "--json"]):
            with self.subTest(suffix=suffix), redirect_stdout(StringIO()) as out, redirect_stderr(StringIO()), \
                    patch.object(m7, "sync_derived") as publish:
                with self.assertRaises(SystemExit):
                    m7.main(["--impact-each", "D0", *suffix])
                self.assertEqual(out.getvalue(), "")
                publish.assert_not_called()

    def test_graph_rejects_ambiguous_aliases_and_invalid_gate_definitions(self):
        for alias, parent in (("D1", "D3"), ("A8", "D3"), ("WS5", "WS99")):
            with self.subTest(alias=alias), patch.dict(m7.SLICES, {alias: parent}), \
                    self.assertRaisesRegex(SystemExit, "work slice"):
                m7.graph(self.packages, self.gates, self.scenarios)
        half_days = int(2 * self.packages["D3"]["baseline_days"])
        for duration in (0, -1, True, 0.5, half_days, half_days + 1):
            with self.subTest(duration=duration), patch.dict(m7.FINISH_JOINS["D3"], reserved_half_days=duration), \
                    self.assertRaisesRegex(SystemExit, "Invalid finish join for D3"):
                m7.graph(self.packages, self.gates, self.scenarios)
        for change in (dict(checkpoint="S107.S"), dict(requires=["LC0", "ED7", "GK0", "LC0"]),
                       dict(consumers=[*m7.CAMPAIGN_RECEIPT["consumers"], "LC1"])):
            with self.subTest(change=change), patch.dict(m7.CAMPAIGN_RECEIPT, change), \
                    self.assertRaisesRegex(SystemExit, "release barrier"):
                m7.graph(self.packages, self.gates, self.scenarios)

    def test_acting_and_skin_checks_can_finish_before_integration(self):
        self.assertIn("AK1", self.edges["AK7"])
        self.assertIn("AK7", self.edges["AK10"])
        self.assertNotIn("AK10", self.packages["AK7"]["done_when"])
        self.assertIn("AK1b", self.packages["AK7"]["done_when"])
        self.assertIn("AK7", self.packages["AK10"]["verification_and_fallback"])
        self.assertEqual(self.scenarios["S22"]["owner_delays"]["O5"], "D")
        self.assertIn("O5", self.scenarios["S15"]["packages"])
        evidence = m7.scenario_receipts(self.packages, self.scenarios, self.exits)
        self.assertEqual(list(evidence["S22"]["O5"]["phases"]), ["D", "F", "G", "K"])

    def test_finish_only_dependency_still_prevents_a_merge_cycle(self):
        changed = dict(self.packages["ED13"], requires=["D0", "D3"])
        with self.assertRaisesRegex(SystemExit, "Dependency cycle"):
            m7.graph({**self.packages, "ED13": changed}, self.gates, self.scenarios)

    def test_finish_inputs_cannot_delay_private_starts(self):
        for key in ("I0", "D1", "D3"):
            row = self.packages[key]
            changed = dict(row, requires=[*row["requires"], "ED14"])
            with self.subTest(key=key), self.assertRaisesRegex(SystemExit, "private start for D3"):
                m7.graph({**self.packages, key: changed}, self.gates, self.scenarios)

    def test_missing_input_reports_the_exact_consumer(self):
        # A remaining parent and a second consumer are not evidence that
        # R13 receives its seam schema. Keep the total edge count unchanged.
        row = self.packages["R13"]
        self.assertNotIn("I0", self.edges["R13"])
        changed = dict(row, requires=["I0" if k == "R12.cloth_schema" else k for k in row["requires"]])
        with self.assertRaisesRegex(SystemExit, r"R13 <- R12\.cloth_schema"):
            m7.graph({**self.packages, "R13": changed}, self.gates, self.scenarios)

    def test_no_early_exit_depends_on_later_extensions(self):
        phases = m7.PHASES + ["final"]
        for key, row in self.packages.items():
            expected = set()
            for sid in row["scenarios"]:
                phase = self.phase[key]
                due = ["B2" if x == "B" else x for x in self.scenarios[sid]["due"].split(", ")]
                ready = {p for p in due if phases.index(p) >= phases.index(phase)}
                if key in self.scenarios[sid]["owner_delays"]:
                    starts = self.scenarios[sid]["owner_delays"][key]
                    ready = {p for p in ready if due.index(p) >= due.index(starts)}
                for eid in row["exits"]:
                    ex = self.exits[eid]
                    checkpoints = {"B2" if x == "B" else x for x in ex["due"].split(", ")}
                    review = (eid, sid) in {("11", "S22"), ("30", "S16")}
                    if sid in ex["tests"] and (ready & checkpoints or review):
                        expected.add(eid)
            self.assertTrue(expected, key)
            self.assertEqual(expected, set(row["applicable_exits"]), key)
        self.assertEqual(self.exits["7"]["subsets"], {"S14": ["I18"]})
        self.assertIn("7", self.packages["I18"]["applicable_exits"])
        for key, early in (("I19", "7"), ("NW1", "39"), ("CR2", "59"), ("BI1", "14")):
            self.assertIn(early, self.packages[key]["exits"])
            self.assertNotIn(early, self.packages[key]["applicable_exits"])

    def test_impact_includes_reruns_but_respects_the_source_phase(self):
        # Isolate fixture reuse from package edges. FD1 need not be a code
        # dependency of HI7 for the S48 fixture to be run again in S82.
        def impact(key):
            with redirect_stdout(StringIO()) as out:
                m7.impact([key], dict.fromkeys(self.edges, set()), self.packages, self.scenarios, self.exits)
            return {k: v.split() for k, v in (line.split(": ", 1) for line in out.getvalue().splitlines()
                                               if ": " in line)}

        for source, target in (("FD1", "S82"), ("CB5", "S84"), ("PX2", "S100"), ("WS2", "S86")):
            self.assertNotIn(source, self.scenarios[target]["packages"])
            self.assertIn(target, impact(source)["Scenarios"])
        self.assertIn("S20", impact("D10")["Scenarios"])
        self.assertIn("Fixtures at S20 (C)", impact("D10"))
        self.assertEqual(impact("D10")["Fixtures at S20 (F)"], ["S28"])
        # S20.F repeats S28.F, which reuses the S27.E shelter controls.
        self.assertEqual(impact("WL10")["Fixtures at S20 (F)"], ["S28"])
        for key, checkpoint in (("D10", "E"), ("M12", "E"), ("WL10", "C")):
            self.assertNotIn(f"Fixtures at S20 ({checkpoint})", impact(key))
        self.assertNotIn("Fixtures at S14 (B2)", impact("I11"))
        self.assertNotIn("14", impact("BI1")["Scenario exits"])
        self.assertIn("13", impact("BI1")["Scenario exits"])
        self.assertIn("51", impact("HI9")["Scenario exits"])
        self.assertIn("52", impact("HI9")["Scenario exits"])
        self.assertEqual(impact("HI9")["Fixtures at S81 (S)"], ["S80", "S82"])
        self.assertNotIn("S20", impact("NW1")["Scenarios"])
        self.assertLessEqual({"S84", "S85"}, set(impact("MD3")["Scenarios"]))
        self.assertNotIn("59", impact("CR2")["Scenario exits"])
        self.assertIn("60", impact("CR2")["Scenario exits"])
        self.assertIn("7", impact("I11")["Scenario exits"])
        self.assertIn("S22", impact("M5")["Scenarios"])
        self.assertIn("S22", impact("M9")["Scenarios"])
        self.assertNotIn("Fixtures at S22 (G)", impact("UX5"))
        for provider, target, phase, repeated, receiver, earlier in (
                ("AK8", "S22", "G", ["S9"], "10", "7"),
                ("NV5", "S77", "S", ["S75", "S76"], "49", "48"),
                ("CB6", "S73", "S", ["S72"], "47", "46"),
                ("IS8", "S93", "S", ["S91", "S92"], "58", "57")):
            with self.subTest(provider=provider):
                report = impact(provider)
                self.assertEqual(report[f"Fixtures at {target} ({phase})"], repeated)
                self.assertIn(receiver, report["Scenario exits"])
                self.assertNotIn(earlier, report["Scenario exits"])
        for producer in ("Q9", "R13", "R14", "R15", "AN1", "WL8"):
            with self.subTest(producer=producer):
                report = impact(producer)
                self.assertLessEqual({"S22", "S43", "S80"}, set(report["Scenarios"]))
                self.assertIn("10", report["Scenario exits"])
        for producer in ("ED5", "NV3", "ST8", "PX2"):
            self.assertLessEqual({"S36", "S37"}, set(impact(producer)["Scenarios"]))
            self.assertIn("26", impact(producer)["Scenario exits"])
        self.assertIn("S11", impact("Q5")["Scenarios"])
        self.assertIn("S68", impact("BT1")["Scenarios"])
        self.assertIn("43", impact("BT1")["Scenario exits"])
        self.assertIn("S73", impact("IS4")["Scenarios"])
        self.assertIn("47", impact("IS4")["Scenario exits"])
        self.assertIn("S33", impact("BS3")["Scenarios"])
        self.assertIn("24", impact("BS3")["Scenario exits"])
        self.assertIn("S82", impact("ED2")["Scenarios"])
        for provider in ("SL7", "GP6", "MD2", "PX6"):
            self.assertIn("S62", impact(provider)["Scenarios"])
        for phase in ("B1", "B2"):
            self.assertEqual(impact("L23")[f"Fixtures at S16 ({phase})"],
                             [f"S{i}" for i in range(1, 8)])
        after = impact("R15")
        self.assertNotIn("Fixtures at S16 (B1)", after)
        self.assertIn("S6", after["Fixtures at S16 (B2)"])
        self.assertIn("9", after["Scenario exits"])
        self.assertNotIn("7", after["Scenario exits"])

    def test_live_integration_cannot_count_only_the_schema(self):
        for target, producer in (("HI8", "WK0"), ("MD2", "IM1"), ("SC5", "O13"), ("SC5", "CR2"),
                                 ("CC2", "L17"), ("CC2", "L19"), ("CC2", "L22"),
                                 ("ST8", "PX1"), ("PX4", "NW2"), ("D7", "L12"),
                                 ("FD5", "FD1"), ("FD5", "FD4"), ("FD5", "PL3"),
                                 ("BT1", "IS4"), ("PR4", "FD1"),
                                 ("BS4", "CR0"), ("BS4", "M5"), ("BS5", "CR0"),
                                 ("L22", "L6"), ("L18", "L22.bands"), ("O15", "L6"),
                                 ("O15", "L22.bands"), ("I18", "D5"), ("I19", "I18"), ("VX2", "FM1"), ("FD4", "M2"), ("FD4", "VX2"),
                                 ("CG3", "WL2.crowd_flow_api"), ("ST5", "CC3"), ("UX8", "CG4"),
                                 ("UX8", "BI3"), ("BI9", "ED3.schema"),
                                 ("CB1", "BI6.sim_weather"), ("CB1", "M2"), ("CB1", "FD2"),
                                 ("CB1", "FD3"), ("CB2", "UX5a"), ("CB4", "UX1"),
                                 ("SL3", "CG1"), ("SL3", "OB4"), ("SL3", "FD1"),
                                 ("NV5", "ST8"), ("MD4", "GP6"), ("SC5", "GP6"),
                                 ("LC0", "GK0.schema"), ("LC1", "GP6"), ("LC2", "IS7"),
                                 ("LC3", "BS1"), ("LC4", "NV4"), ("LC5", "CR0"),
                                 ("LC6", "NV2"), ("LC7", "ED7"), ("LC8", "GK0"),
                                 ("LC9", "LC8"), ("LC9", "MD4"), ("LC9", "NW5"), ("LC9", "HI6"),
                                 ("CB5", "SL5"), ("GP6", "BT1"), ("PR5", "SL4"),
                                 ("CC3", "L31"), ("CR5", "IS3"), ("OB6", "WL11"),
                                 ("BI10", "WL11"), ("BI10", "FM8"), ("BI10", "D10"),
                                 ("AI6", "BI9"), ("WS4", "BI9"), ("SO7", "WL13"), ("SL7", "PR2")):
            row = self.packages[target]
            self.assertIn(producer, row["requires"])
            without = dict(row, requires=[ref for ref in row["requires"] if ref != producer])
            with self.subTest(target=target, producer=producer), self.assertRaisesRegex(
                    SystemExit, f"Missing live inputs for {target}"):
                m7.graph({**self.packages, target: without}, self.gates, self.scenarios)

    def test_live_votes_hazards_and_closures_have_receipt_owners(self):
        self.assertIn("M9.changeset", self.edges["FD0"])
        for key, required in {
            "S50": {"WS2", "M9", "AI2", "WL5"},
            "S57": {"PR4", "FD1"},
            "S70": {"ST8", "NW2", "SC2", "SC5"},
            "S72": {"CB1", "CB4", "BS5"},
            "S75": {"NV1", "ST8", "NW2", "SC2"},
            "S77": {"NV5", "ST8", "NW2", "MD1"},
            "S95": {"PX2", "SC2"},
            "S97": {"PX4", "SC2", "ST8", "NW2"},
            "S85": {"NW2", "CB6", "SC5", "FM1", "ST8"},
            "S90": {"NW2", "SC5", "ST8"},
        }.items():
            self.assertLessEqual(required, set(self.scenarios[key]["packages"]), key)
        for key, delayed in (("S85", ("FM1", "ST8")), ("S90", ("NW2",))):
            for owner in delayed:
                self.assertEqual(self.scenarios[key]["owner_delays"][owner], "S")
        self.assertNotIn("S24", m7.RERUNS.get("S85", {}).get("S", ()))

    def test_preferences_and_save_faults_repeat_only_at_the_owned_checkpoint(self):
        checks = m7.scenario_receipts(self.packages, self.scenarios, self.exits)
        self.assertEqual(checks["S86"]["ST8"]["roles"], {"R": "owner", "S": "owner"})
        self.assertEqual(checks["S90"]["NW4"]["roles"], {"S": "rerun"})
        self.assertEqual(checks["S90"]["NW4"]["via"], {"S": ["S86"]})
        self.assertNotIn("R", checks["S90"]["ST8"]["fixtures"])

    def test_live_wind_and_calendar_reopen_combat_and_angling(self):
        receipts = m7.scenario_receipts(self.packages, self.scenarios, self.exits)
        for scenario, owner in (("S72", "BI6"), ("S74", "BI6"), ("S74", "IM4")):
            with self.subTest(scenario=scenario, owner=owner):
                self.assertEqual(receipts[scenario][owner]["roles"], {"R": "owner", "S": "owner"})
        # Q uses the early interface. BI5 feeds the complete BI6 package
        # and must reach the live S72 reruns without reopening its Q fixture.
        weather, calendar, interface = m7.impact_reports(
            [["BI5"], ["IM4"], ["BI6.sim_weather"]], self.edges, self.packages,
            self.scenarios, self.exits)
        self.assertIn("Q", interface["scenario_phases"]["S72"])
        self.assertEqual(weather["scenario_phases"]["S72"], ["R", "S"])
        self.assertEqual(weather["exit_evidence"]["46"]["checkpoints"], {"R": ["S72"]})
        for scenario, exit_id in (("S73", "47"), ("S84", "53")):
            self.assertIn(scenario, weather["exit_evidence"][exit_id]["checkpoints"]["S"])
            self.assertIn("S72", receipts[scenario]["BI6"]["via"]["S"])
        for report in (weather, calendar):
            self.assertEqual(report["scenario_phases"]["S74"], ["R", "S"])
            for phase in ("R", "S"):
                self.assertIn("S74", report["exit_evidence"]["47"]["checkpoints"][phase])

    def test_each_dated_run_requires_an_exit_even_before_its_final_phase(self):
        checks = self.exits["9"]["checkpoints"]
        self.assertEqual(set(checks["B1"]), {"S12", "S15", "S16"})
        self.assertTrue(set(checks["B1"]) <= set(checks["B2"]))
        modified = {key: dict(row) for key, row in self.exits.items()}
        # Exit 7 has S12 at B1 too: R3's springs on phones.
        self.assertEqual(self.exits["7"]["checkpoints"]["B1"], ["S12"])
        for key, due, lost in (("9", "B2", "S15"), ("7", "A", "S12")):
            modified[key]["due"] = due
            with self.assertRaisesRegex(SystemExit, f"No linked exit covers {lost} at B1"):
                m7.index_exit_checkpoints(self.scenarios, modified)

    def test_unavailable_or_cyclic_rerun_fails_closed(self):
        for reruns, error in [({"S13": {"B2": ["S21"]}}, "Unavailable S21"),
                              ({"S16": {"B2": ["S13"]}}, "rerun cycle")]:
            with patch.dict(m7.RERUNS, reruns), self.assertRaisesRegex(SystemExit, error):
                m7.scenario_receipts(self.packages, self.scenarios, self.exits)

    def test_impact_resolves_fixture_versions_and_reviews_separately(self):
        report = m7.impact_report(["D0"], self.edges, self.packages, self.scenarios, self.exits)
        self.assertEqual(report["fixture_runs"], self.manifest["fixture_runs"])
        self.assertEqual(report["scenario_reruns"], self.manifest["scenario_reruns"])
        self.assertEqual(report["scenario_exits"], list(report["exit_evidence"]))
        for eid, receipt in report["exit_evidence"].items():
            source = self.exits[eid]
            nonempty = {phase: cases for phase, cases in source["checkpoints"].items() if cases}
            self.assertEqual(receipt["checkpoints"], nonempty, eid)
            self.assertEqual(receipt["reviews"], source.get("reviews", {}), eid)
        # S90 repeats S86 at S. Its R-only S47 fixture is not part of that edition.
        self.assertEqual(report["fixture_runs"]["S90"]["S"],
                         [dict(scenario="S86", phase="S", fixtures=[])])
        water, biome = report["fixture_runs"]["S81"]["S"]
        self.assertEqual((water["scenario"], water["phase"]), ("S80", "R"))
        shadow = dict(scenario="S25", phase="E", fixtures=[
            dict(scenario="S15", phase="B2", fixtures=[]),
            dict(scenario="S22", phase="D", fixtures=[]),
        ])
        # S80.R supersedes nested S22@D inside S25@E with direct S22@K (CRIT-15).
        shadow_deduped = dict(scenario="S25", phase="E", fixtures=[
            dict(scenario="S15", phase="B2", fixtures=[]),
        ])
        self.assertEqual(water["fixtures"], [dict(scenario="S22", phase="K", fixtures=[]), shadow_deduped])
        self.assertEqual(report["fixture_runs"]["S79"]["R"], [shadow])
        self.assertEqual([(row["scenario"], row["phase"]) for row in biome["fixtures"]],
                         [("S48", "Q"), ("S49", "Q"), ("S50", "Q")])
        # A later-only change must not order a fresh run at an earlier checkpoint.
        ux = m7.impact_report(["UX5"], self.edges, self.packages, self.scenarios, self.exits)
        self.assertEqual(ux["exit_evidence"]["11"]["reviews"]["final"]["S22"], ["K"])
        self.assertFalse(any("S22" in tests for tests in ux["exit_evidence"]["11"]["checkpoints"].values()))

    def test_late_fixture_replays_follow_their_producers_without_reopening_early_runs(self):
        def report(key):
            # Suppress code dependencies to isolate the fixture relationship.
            return m7.impact_report([key], dict.fromkeys(self.edges, set()),
                                    self.packages, self.scenarios, self.exits)

        for key, case, source, edition, checkpoints, exit_id in (
            ("R11", "S28", "S12", "B2", ["F", "R"], "20"),
            ("Q4", "S70", "S10", "B2", ["S"], "45"),
            ("WS4", "S85", "S46", "P", ["S"], "53"),
            ("GP6", "S88", "S67", "R", ["R"], "55"),
        ):
            with self.subTest(key=key):
                result = report(key)
                self.assertEqual(result["scenario_phases"][case], checkpoints)
                for phase in checkpoints:
                    self.assertIn(case, result["exit_evidence"][exit_id]["checkpoints"][phase])
                    expected = [dict(scenario=source, phase=edition, fixtures=[])]
                    if case == "S28":
                        expected.append(dict(scenario="S27", phase="E", fixtures=[]))
                    self.assertEqual(result["fixture_runs"][case][phase], expected)
        world = report("WS4")
        self.assertEqual(world["scenario_phases"]["S84"], ["S"])
        self.assertIn("S84", world["exit_evidence"]["53"]["checkpoints"]["S"])
        storm = report("BI6")
        self.assertNotIn("S12", storm["scenario_phases"])
        self.assertEqual(storm["fixture_runs"]["S20"]["F"][0]["fixtures"],
                         storm["fixture_runs"]["S28"]["F"])
        self.assertNotIn("S10", report("SC5")["scenario_phases"])

    def test_linked_controls_retest_only_available_editions(self):
        edges = dict.fromkeys(self.edges, set())
        for owner, target, source, edition, phases, exit_id in (
            ("WL10", "S28", "S27", "E", ["F", "R"], "20"),
            ("AN7", "S31", "S24", "F", ["G", "J"], "23"),
            ("R15", "S38", "S16", "B2", ["L"], "27"),
            ("D6", "S121", "S5", "B2", ["R"], "63"),
            ("CR5", "S122", "S78", "S", ["S"], "64"),
        ):
            with self.subTest(owner=owner, target=target):
                report = m7.impact_report([owner], edges, self.packages, self.scenarios, self.exits)
                self.assertEqual(report["scenario_phases"][target], phases)
                for phase in phases:
                    fixtures = report["fixture_runs"][target][phase]
                    self.assertIn((source, edition), [(v["scenario"], v["phase"]) for v in fixtures])
                    self.assertIn(target, report["exit_evidence"][exit_id]["checkpoints"][phase])
        # The R mount run has no S-only detach or freeze dependency.
        runs = self.manifest["fixture_runs"]
        self.assertEqual(runs["S122"]["R"], [dict(scenario="S78", phase="R", fixtures=[])])
        self.assertEqual(runs["S122"]["S"][0]["fixtures"], runs["S78"]["S"])
        for checkpoint in ("S", "final"):
            motion = {f["scenario"]: f for f in runs["S125"][checkpoint]}
            self.assertEqual(motion["S122"]["fixtures"], runs["S122"]["S"])
            self.assertEqual(motion["S121"]["fixtures"], runs["S121"]["R"])
        # UX5 arrives at K and cannot alter the F shutter fixture.
        late = m7.impact_report(["UX5"], edges, self.packages, self.scenarios, self.exits)
        self.assertNotIn("S31", late["scenario_phases"])

    def test_live_providers_reopen_only_applicable_acceptance_checks(self):
        # Isolate scenario ownership and nested reruns from transitive code edges.
        edges = dict.fromkeys(self.edges, set())
        def check(key, scenario, phases, exits):
            with self.subTest(key=key, case=scenario):
                result = m7.impact_report([key], edges, self.packages, self.scenarios, self.exits)
                self.assertEqual(result["scenario_phases"][scenario], phases)
                for exit_id, expected in exits.items():
                    runs = result["exit_evidence"][exit_id]["checkpoints"]
                    self.assertEqual([p for p, cases in runs.items() if scenario in cases], expected)

        physics = ["A", "B", "C", "E", "J", "P", "Q", "R"]
        for start, keys in (("C", ("M5", "M9")), ("E", ("WL4", "WL5", "WL12")),
                            ("J", ("AI1", "AI2")), ("P", ("WS2",)),
                            ("Q", ("WK0", "FD0", "FD1")), ("R", ("BS2",))):
            phases = physics[physics.index(start):]
            for key in keys:
                check(key, "S17", phases, {"6": phases})

        check("O15", "S25", ["E"], {"17": ["E"]})
        check("NW1", "S74", ["S"], {"47": ["S"]})
        check("HI1", "S79", ["R", "S"], {"50": ["R", "S"]})
        check("CR4", "S80", ["R"], {"51": ["R"]})
        check("CR4", "S81", ["S"], {"51": ["S"]})
        check("NW2", "S47", ["R", "final"], {"32": ["R"], "28": ["final"]})
        check("NW2", "S86", ["R", "S"], {"54": ["R", "S"]})
        for key in ("MD2", "PX6", "BS3", "NW1", "NW5"):
            check(key, "S86", ["S"], {"54": ["S"]})
        for key in ("PX6", "NW5"):
            check(key, "S85", ["S"], {"53": ["S"]})
            check(key, "S90", ["S"], {"56": ["S"]})
        for provider, case, dates in (
            ("GP6", "S101", ["R", "S"]), ("MD2", "S102", ["S"]),
            ("BI9", "S103", ["R", "S"]), ("NV5", "S104", ["S"]),
            ("CR2", "S105", ["S"]), ("PX4", "S106", ["R", "S"]),
            ("ED7", "S107", ["Q", "R", "S"]), ("NW4", "S107", ["R", "S"]),
            ("SC4", "S107", ["S"]),
        ):
            check(provider, case, dates, {"61": dates})
            check(provider, "S108", ["S", "final"], {"62": ["S", "final"]})

    def test_joint_live_preview_receipt_includes_every_typed_pilot(self):
        for key in ("FM6", "AK1", "VX5", "AI3b", "UX2", "UX5a"):
            result = m7.impact_report([key], dict.fromkeys(self.edges, set()),
                                      self.packages, self.scenarios, self.exits)
            self.assertEqual(result["scenario_phases"]["S38"], ["L", "Q", "R", "S"], key)
            self.assertIn("S38", result["exit_evidence"]["27"]["checkpoints"]["L"])

    def test_nested_fixture_cannot_see_an_edition_newer_than_its_own_parent(self):
        # When the outer S81 run takes place in S, its S80 source is still R.
        # S19 has editions in both R and S, but the R parent sees only the former.
        with patch.dict(m7.RERUNS, {"S80": {"R": ["S19"]}}):
            runs = m7.fixture_runs(self.scenarios)
            self.assertEqual(runs["S81"]["S"][0]["fixtures"],
                             [dict(scenario="S19", phase="R", fixtures=[])])

    def assert_source_rejected(self, doc, content, error):
        original = Path.read_text

        def read(path, *args, **kwargs):
            return content if path == doc else original(path, *args, **kwargs)

        with patch.object(Path, "read_text", read), self.assertRaisesRegex(SystemExit, error):
            m7.parse()

    def test_hidden_tables_never_supply_graph_evidence(self):
        # The unmodified sources were already parsed in setUpClass. Each
        # subsequent parse must read a fresh view and reject hidden evidence.
        for doc, header, error in (
            (m7.design_path("m7-d1-contact-posing.md"), "| ID | Scope", "No linked packages"),
            (m7.D / "m7-acceptance.md", "| ID | Obligation", "Invariant set"),
            (m7.D / "m7-plan.md", "| ID | Phase", "Bad spike row|Unknown owner|Expected 411"),
        ):
            source = doc.read_text(encoding="utf-8")
            start = source.index(header)
            table = source[start:].partition("\n\n")[0].rstrip("\n")
            for hidden in ("<!--\n" + table + "\n-->", "```md\n" + table + "\n```",
                           "~~~~\n" + table + "\n~~~~", indent(table, "    ")):
                with self.subTest(doc=doc.name, marker=hidden[:6]):
                    self.assert_source_rejected(doc, source.replace(table, hidden, 1), error)

    def test_register_column_meaning_and_identifier_markup(self):
        for name, old, new, error in (
            ("m7-plan.md", "| Days | Depends on |", "| Depends on | Days |", "Bad package header"),
            ("m7-acceptance.md", "| Obligation | Acceptance |", "| Acceptance | Obligation |",
             "Malformed acceptance header"),
            ("m7-plan.md", "| **D0** |", "| **D0* |", "Bad package row"),
        ):
            doc = m7.D / name
            with self.subTest(name=name, change=new):
                self.assert_source_rejected(doc, doc.read_text(encoding="utf-8").replace(old, new, 1), error)

    def test_design_entry_requires_one_real_package_map_row(self):
        doc = m7.design_path("m7-d1-contact-posing.md")
        text = doc.read_text(encoding="utf-8")
        entry = next(row for row in text.splitlines() if "[I0](../../m7-plan.md#pkg-i0)" in row)
        empty = f"|{entry.split('|', 2)[1]}| |"
        extra = entry.replace("#pkg-i0)", "#pkg-i0) [I1](../../m7-plan.md#pkg-i1)")
        for change, error in ((empty, "incomplete"), (extra, "incomplete"), (entry + "\n" + entry, "duplicate")):
            self.assert_source_rejected(doc, text.replace(entry, change), error)


if __name__ == "__main__":
    unittest.main()
