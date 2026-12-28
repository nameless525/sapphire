"""Synthetic controls for the S22 reduction. No timing data from a device."""
import copy
from fractions import Fraction
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

if __package__:
    from . import m7_latency as latency
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_latency as latency


def fixture():
    schedule, stream = latency.example()
    return json.loads(schedule), [json.loads(line) for line in stream.splitlines()[:-1]]


def seal(rows, dropped=0):
    # Independent canonicalization. The wire itself need not be compact.
    body = "".join(json.dumps(r, separators=(",", ":"), sort_keys=True) + "\n" for r in rows)
    end = dict(end=len(rows) - 1, dropped=dropped, sha256=sha256(body.encode()).hexdigest())
    return [json.dumps(r) for r in rows + [end]]


def reduce(schedule, rows, dropped=0):
    return latency.analyze(json.dumps(schedule), seal(rows, dropped))


def population(delays, mode="ML30-60", fps=30, cycle=None):
    # Start above binary64's exact integer range. Phase zero and a point
    # one nanosecond before it must land in different bins at every cadence.
    origin = 2**63
    header = dict(run="arithmetic", mode=mode, arm="reference", source="synthetic",
                  phase_zero_ns=origin, block="test")
    if cycle is None:
        cycle = 2 if fps == 120 else 1

    def boundary(j):
        return origin + (j * 1_000_000_000 + fps - 1) // fps

    feedback = [[boundary(j) + 1000, "latched"] for j in range((len(delays) + 1) * fps)]
    rows = [dict(**header, cycle_slots=cycle, slot_feedback=feedback)]
    plan = []
    for i, elapsed in enumerate(delays):
        phase, sign = i % 2, -1 if i % 4 in (0, 3) else 1
        slot = (i + 1) * fps + (i // 4) % cycle
        base = boundary(slot + phase)
        onset = base - phase
        plan.append([phase, sign, slot])
        raw = 1 + 10 * i
        cutoff = base + 1000
        prior = boundary(slot + phase - 1) + 1000
        result = dict(raw_seq=raw, published_ns=base + 500, prior=[prior, raw-1],
                      slots=[[cutoff, raw+1, "latched"]], latest_ns=cutoff-1,
                      patch_ns=cutoff+5, submit_ns=cutoff+10, scan_ns=cutoff+20,
                      photon_ns=onset + elapsed, uncertainty_ns=0)
        rows.append(dict(id=i, onset_ns=onset, direction=sign, result=result))
    return dict(**header, bins=2, plan=plan, cycle_slots=cycle, slot_count=len(feedback)), rows


def legacy(s, rows):
    s = {k: v for k, v in s.items() if k not in ("block", "phase_zero_ns", "cycle_slots", "slot_count")}
    s["plan"] = [entry[:2] for entry in s["plan"]]
    header = {k: v for k, v in rows[0].items() if k not in ("block", "cycle_slots", "slot_feedback")}
    return s, [header] + rows[1:]


def alternating(residues):
    # One on-time schedule. Odd slots take the ordinary sample 2 ms early.
    header = dict(run="alias", mode="DT120-native120", arm="candidate", source="synthetic",
                  phase_zero_ns=0, block="alternating")
    bins = 500

    def nominal(j):
        return round(Fraction(j * 1_000_000_000, 120))

    feedback = [[nominal(j) - 2_000_000, "fallback"] if j % 2 else [nominal(j), "latched"]
                for j in range(6 * (4 * bins + 1))]
    rows = [dict(**header, cycle_slots=2, slot_feedback=feedback)]
    plan = []
    for residue in residues:
        for phase in range(bins):
            for sign in (-1, 1):
                i = len(plan)
                slot = 6 * (i + 1) + 3 * residue
                plan.append([phase, sign, slot])
                onset = nominal(slot) + round(Fraction((2 * phase + 1) * 1_000_000_000, 240 * bins))
                published = onset + 250_000
                k = slot + 1
                if published > feedback[k][0]:
                    k += 1
                cutoff, kind = feedback[k]
                raw = 1000 * i + 1
                result = dict(published_ns=published, raw_seq=raw, prior=[feedback[k-1][0], raw-1],
                              slots=[[cutoff, raw, kind]], latest_ns=published,
                              patch_ns=None if k % 2 else cutoff + 10_000, submit_ns=cutoff + 50_000,
                              scan_ns=nominal(k) + 3_000_000, photon_ns=nominal(k) + 7_166_667,
                              uncertainty_ns=1)
                rows.append(dict(id=i, onset_ns=onset, direction=sign, result=result))
    return dict(**header, bins=bins, plan=plan, cycle_slots=2, slot_count=len(feedback)), rows


class LatencyTests(unittest.TestCase):
    def test_all_bins_and_signs_on_one_half_cycle_can_hide_a_failing_p95(self):
        half = reduce(*alternating([1]))
        both = reduce(*alternating([1, 0]))
        self.assertEqual(half["response_ns"]["p95"], 15_325_000)
        self.assertEqual((half["diagnostic"], half["comparisons"]), ("unverified", None))
        self.assertEqual(both["response_ns"]["p50"], 12_575_000)
        self.assertEqual(both["response_ns"]["p95"], 16_908_334)
        self.assertEqual(both["comparisons"]["p95"]["limit_ns"], [49_430_000, 3])
        self.assertEqual(both["diagnostic"], "outside")
        self.assertEqual(half["probe_fallback_frequency"], [30, 1000])
        self.assertEqual(both["probe_fallback_frequency"], [760, 2000])
        self.assertEqual(half["slot_outcomes"], both["slot_outcomes"])
        self.assertEqual(both["slot_outcomes"], dict(latched=6003, fallback=6003))
        for r in (half, both):
            self.assertEqual(r["slot_fallback_frequency"], [6003, 12006])
        self.assertEqual(half["phase_bins"][0]["residues"], {"1": dict(negative=1, positive=1)})

    def test_marginal_balance_and_uneven_joint_counts_cannot_pass(self):
        s, rows = population([10_000_000]*8, "DT120-QFT360", 120)
        self.assertEqual(reduce(s, rows)["diagnostic"], "within")
        for entry, row in zip(s["plan"], rows[1:]):
            entry[1] = row["direction"] = 1 if entry[0] == entry[2] % 2 else -1
        r = reduce(s, rows)
        self.assertTrue(all(b["negative"] == b["positive"] == 2 for b in r["phase_bins"]))
        self.assertFalse(r["joint_phase_balanced"])
        self.assertIsNone(r["comparisons"])
        uneven = reduce(*population([10_000_000]*9, "DT120-QFT360", 120))
        self.assertEqual(uneven["diagnostic"], "unverified")
        self.assertIsNone(uneven["comparisons"])

    def test_independent_origin_exact_slot_and_full_deterministic_cycle(self):
        self.assertEqual([latency._control_cycle(fps) for fps in (30, 40, 60, 120)], [1, 2, 1, 2])
        s, rows = population([10_000_000]*24, "DT120-native120", 120, cycle=6)
        r = reduce(s, rows)
        self.assertEqual((r["diagnostic"], r["cycle_slots"]), ("within", 6))
        self.assertEqual(len(r["phase_bins"][1]["residues"]), 6)
        for cycle in (True, 1, 2, 3, 0, 6.0, -2):
            self.assertRaises(ValueError, reduce, dict(s, cycle_slots=cycle), rows)
        for delta in (1, 1_000_000_000):
            self.assertRaisesRegex(ValueError, "origin", reduce, dict(s, phase_zero_ns=2**63+delta), rows)
        for slot in (False, s["slot_count"], s["plan"][0][2]+6):
            changed = copy.deepcopy(s)
            changed["plan"][0][2] = slot
            self.assertRaises(ValueError, reduce, changed, rows)
        # Covering both parities still misses four slots of a six-slot pattern.
        short, rows = population([10_000_000]*8, "DT120-native120", 120)
        rows[0]["cycle_slots"] = 6
        self.assertIsNone(reduce(dict(short, cycle_slots=6), rows)["comparisons"])

    def test_legacy_capture_remains_descriptive(self):
        s, rows = legacy(*fixture())
        r = reduce(s, rows)
        self.assertEqual((r["response_ns"]["p95"], r["diagnostic"]), (46_333_334, "unverified"))
        self.assertIsNone(r["comparisons"])
        self.assertIsNone(r["slot_fallback_frequency"])
        self.assertEqual(r["probe_fallback_frequency"], [1, 8])
        rows[1]["result"] = "no-response"
        self.assertEqual(reduce(s, rows)["diagnostic"], "no-response")

    def test_slot_feedback_is_complete_ordered_and_matches_every_probe_interval(self):
        s, rows = fixture()
        feedback = rows[0]["slot_feedback"]
        for index, item in ((0, [0, "unlatched"]), (3, feedback[2]), (6, [200000001, "latched"]),
                            (13, [feedback[13][0], "miss"]), (14, [feedback[14][0], "latched"])):
            changed = copy.deepcopy(rows)
            changed[0]["slot_feedback"][index] = item
            self.assertRaises(ValueError, reduce, s, changed)
        self.assertRaises(ValueError, reduce, dict(s, slot_count=55), rows)
        hidden_skip = copy.deepcopy(rows)
        del hidden_skip[2]["result"]["slots"][0]
        self.assertRaisesRegex(ValueError, "consecutive", reduce, s, hidden_skip)
        # A missing slot far from any onset still invalidates the census.
        feedback[-1] = None
        report = reduce(s, rows)
        self.assertEqual(report["diagnostic"], "incomplete")
        self.assertIsNone(report["response_ns"])
        self.assertIsNone(report["slot_fallback_frequency"])
        rows[1]["result"] = "no-response"
        self.assertEqual(reduce(s, rows)["diagnostic"], "no-response")

    def test_pair_requires_same_block_and_ordered_design_without_pooling(self):
        s, rows = population([20_000_000, 21_000_000, 35_000_000, 55_000_000])
        s["arm"] = rows[0]["arm"] = "candidate"
        candidate = (json.dumps(s), seal(rows))

        def against(schedule, probes):
            return latency.compare(candidate, (json.dumps(schedule), seal(probes)))

        ref, control = population([54_000_000, 22_000_000, 24_000_000, 23_000_000])
        ref["run"] = control[0]["run"] = "second"
        pair = against(ref, control)
        self.assertEqual(pair["candidate_minus_control_ns"], dict(p50=-2_000_000, p95=1_000_000))
        self.assertEqual(pair["candidate"]["diagnostic"], "outside")
        self.assertEqual(pair["control"]["diagnostic"], "within")
        self.assertEqual(pair["qualification"], "unverified")
        for key, value in (("block", "other"), ("mode", "ML30-120"), ("source", "device"), ("arm", "candidate")):
            changed = [dict(control[0], **{key: value})] + control[1:]
            self.assertRaises(ValueError, against, dict(ref, **{key: value}), changed)
        changed, probes = copy.deepcopy((ref, control))
        for step, row in zip(changed["plan"], probes[1:]):
            step[1] = row["direction"] = -step[1]
        self.assertRaisesRegex(ValueError, "matching", against, changed, probes)
        self.assertRaises(ValueError, against, *legacy(ref, control))
        control[1]["result"] = "no-response"
        pair = against(ref, control)
        self.assertIsNone(pair["candidate_minus_control_ns"])
        self.assertEqual(pair["control"]["diagnostic"], "no-response")

    def test_phase_sample_age_and_fallback(self):
        s, rows = fixture()
        r = reduce(s, rows)
        self.assertEqual((r["probes"], r["responses"], r["scheduled_fps"]), (8, 8, 30))
        self.assertEqual(r["fallback_frequency"], [1, 8])
        self.assertEqual(r["probe_fallback_frequency"], [1, 8])
        self.assertEqual(r["slot_fallback_frequency"], [1, 54])
        self.assertEqual(r["slots"]["repeat"], 1)
        self.assertEqual(r["response_ns"]["p50"], 29_666_666)
        self.assertEqual(r["selected_age_ns"]["p50"], 8_933_333)
        self.assertEqual(r["phase_bins"][3]["response_ns"]["worst_id"], 1)
        self.assertEqual(r["response_ns"]["p95"], 46_333_334)
        # A second skipped opportunity adds to actual response, never to T.
        probe = rows[2]["result"]
        probe["slots"].insert(1, [probe["slots"][1][0], None, "acquire-failed"])
        probe["slots"][-1][0] += 33_333_333
        for key in ("latest_ns", "submit_ns", "scan_ns", "photon_ns"):
            probe[key] += 33_333_333
        feedback = rows[0]["slot_feedback"]
        feedback[14][1], feedback[15][1] = "acquire-failed", "fallback"
        late = reduce(s, rows)
        self.assertEqual(late["response_ns"]["p95"], 79_666_667)
        self.assertEqual(late["selected_age_ns"], r["selected_age_ns"])
        self.assertEqual(late["comparisons"]["p95"]["limit_ns"], [162_500_000, 3])
        self.assertEqual(late["diagnostic"], "outside")
        self.assertEqual(late["slots"]["acquire-failed"], 1)

    def test_all_exact_limits_and_ns_neighbors(self):
        for mode, fps, ms in (("DT60-QFT120", 60, "10.92"), ("DT60-native60", 60, "14.87"),
                              ("DT120-QFT360", 120, "5.89"), ("DT120-native120", 120, "8.56"),
                              ("MH60-120", 60, "14.41"), ("ML30-60", 30, "22.50"),
                              ("ML30-120", 30, "13.25")):
            for q in (50, 95):
                limit = (Fraction(10*q, fps) + Fraction(ms)) * 1_000_000
                for increment, status in ((0, "within"), (1, "outside")):
                    with self.subTest(mode=mode, q=q, increment=increment):
                        r = reduce(*population([int(limit)+increment]*8, mode, fps))
                        check = r["comparisons"][f"p{q}"]
                        self.assertEqual(Fraction(*check["limit_ns"]), limit)
                        self.assertEqual(check["comparison"], status)
        # Isolate inclusive equality at an integral boundary. No new mode.
        self.assertEqual(latency._compare([10_000_000], [0], 50, 0)["p50"]["comparison"], "within")

    def test_both_quantiles_and_reordered_uncertainty_bounds(self):
        ms = 1_000_000
        for median, tail, status in ((39, 54, "within"), (40, 54, "outside"), (39, 55, "outside")):
            r = reduce(*population([median*ms]*10 + [tail*ms]*9 + [90*ms]))
            self.assertEqual(r["diagnostic"], status)
            self.assertEqual(r["response_ns"], dict(p50=median*ms, p95=tail*ms,
                                                    p99=90*ms, p99_9=90*ms, max=90*ms, worst_id=19))
            self.assertEqual(r["qualification"], "unverified")
        s, rows = population([38*ms, 39*ms, 41*ms, 50*ms])
        rows[1]["result"]["uncertainty_ns"] = 10*ms
        self.assertEqual(reduce(s, rows)["comparisons"]["p50"]["bounds_ns"], [39*ms, 41*ms])
        self.assertEqual(reduce(s, rows)["diagnostic"], "uncertain")

    def test_cutoff_ties_and_order(self):
        s, rows = population([20_000_000]*2)
        first, second = (r["result"] for r in rows[1:])
        first["published_ns"] = first["latest_ns"] = first["slots"][0][0]
        first["slots"][0][1] = first["raw_seq"]
        second["prior"][0] = second["published_ns"]
        rows[0]["slot_feedback"][60][0] = second["published_ns"]
        self.assertEqual(reduce(s, rows)["ties"], dict(included=1, excluded=1))
        for seq in (None, first["raw_seq"]-1):
            first["slots"][0][1] = seq
            self.assertRaises(ValueError, reduce, s, rows)
        first["slots"][0][1] = first["raw_seq"]
        second["prior"][1] = second["raw_seq"]
        self.assertRaises(ValueError, reduce, s, rows)

    def test_zero_based_raw_sequence_and_shared_cutoff(self):
        s, rows = legacy(*population([20_000_000]*2))
        first, second = (r["result"] for r in rows[1:])
        first["raw_seq"], first["prior"][1] = 0, None
        second["prior"] = first["slots"][0][:2]
        self.assertEqual(reduce(s, rows)["responses"], 2)
        for prior in ([second["prior"][0], 3], [second["prior"][0]-1, 2], [second["prior"][0], None]):
            second["prior"] = prior
            self.assertRaises(ValueError, reduce, s, rows)

    def test_unlatched_arm_is_separate(self):
        s, rows = population([20_000_000]*2)
        s["arm"] = rows[0]["arm"] = "unlatched"
        self.assertRaises(ValueError, reduce, s, rows)
        for row in rows[1:]:
            row["result"]["slots"][0][2] = "unlatched"
            row["result"]["patch_ns"] = None
        for slot in rows[0]["slot_feedback"]:
            slot[1] = "unlatched"
        self.assertEqual(reduce(s, rows)["fallback_frequency"], [0, 2])

    def test_no_response_stands_and_missing_evidence_never_qualifies(self):
        s, rows = fixture()
        s["source"] = rows[0]["source"] = "device"
        self.assertEqual(reduce(s, rows)["qualification"], "unverified")
        self.assertEqual(reduce(s, rows, dropped=1)["diagnostic"], "incomplete")
        rows[1]["result"] = "missing"
        partial = reduce(s, rows)
        self.assertEqual(partial["diagnostic"], "incomplete")
        self.assertIsNone(partial["probe_fallback_frequency"])
        self.assertEqual(partial["slot_fallback_frequency"], [1, 54])
        rows[2]["result"] = "no-response"
        r = reduce(s, rows, dropped=1)
        self.assertEqual((r["diagnostic"], r["no_response_ids"], r["missing_ids"]),
                         ("no-response", [1], [0]))
        for key in ("response_ns", "selected_age_ns", "comparisons", "fallback_frequency"):
            self.assertIsNone(r[key])
        with self.assertRaisesRegex(ValueError, r"no-response ids \[1\]"):
            latency.analyze(json.dumps(s), seal(rows)[:-1])

    def test_reject_silent_loss_or_substitution(self):
        s, rows = fixture()
        stream = seal(rows)
        for bad in (stream[:-1], stream + ["{}"], stream[1:], stream[:1] + stream[2:],
                    seal(rows[:1] + rows[2:]), seal([rows[0], rows[1], rows[1]] + rows[3:]),
                    seal([rows[0], rows[2], rows[1]] + rows[3:]),
                    [stream[0], stream[1].replace("10000}", "10001}")] + stream[2:],
                    [stream[0], stream[1].replace('"id": 0', '"id": 0, "id": 0')] + stream[2:],
                    stream[:-1] + [stream[-1].replace('"end": 8', '"end": 7')]):
            self.assertRaises(ValueError, latency.analyze, json.dumps(s), bad)
        for change in (dict(run="other"), dict(mode="ML30-120"), dict(arm="reference"),
                       dict(plan=[[1, 1, 6]] + s["plan"][1:]), dict(plan=[[2, -1, 6]] + s["plan"][1:]),
                       dict(bins=5), dict(plan=[[p, 1, j] for p, _, j in s["plan"]])):
            self.assertRaises(ValueError, reduce, dict(s, **change), rows)

    def test_reject_malformed_clocks_and_sequences_even_with_valid_seals(self):
        s, rows = fixture()
        r = rows[1]["result"]
        for delta in (dict(published_ns=0), dict(published_ns=r["latest_ns"]+1),
                      dict(raw_seq=0), dict(raw_seq=2), dict(uncertainty_ns=True),
                      dict(uncertainty_ns=-1), dict(latest_ns=1.0), dict(photon_ns=2**64),
                      dict(photon_ns=r["scan_ns"]-1), dict(submit_ns=r["scan_ns"]+1),
                      dict(patch_ns=r["submit_ns"]+1), dict(slots=[]), dict(slots=[[1, 1, []]]),
                      dict(prior=[]), dict(present_ns=7), dict(photon_ns=None)):
            with self.subTest(delta=delta):
                bad = copy.deepcopy(rows)
                bad[1]["result"].update(delta)
                self.assertRaises(ValueError, reduce, s, bad)
        rows[2]["result"]["slots"][0][1] = 103  # would select a future publication
        self.assertRaises(ValueError, reduce, s, rows)

    def test_isolated_smoke_and_cli_round_trip(self):
        cmd = [sys.executable, "-ISB", latency.__file__]
        smoke = json.loads(subprocess.check_output(cmd + ["--smoke"]))
        self.assertEqual(smoke["source"], "synthetic")
        with tempfile.TemporaryDirectory() as directory:
            paths = [Path(directory, name) for name in ("schedule", "probes")]
            for path in paths:
                path.write_bytes(subprocess.check_output(cmd + ["--example", path.name]))
            self.assertEqual(json.loads(subprocess.check_output(cmd + paths)), smoke)
            schedule, rows = fixture()
            schedule["arm"] = rows[0]["arm"] = "reference"
            control = [path.with_suffix(".control") for path in paths]
            control[0].write_text(json.dumps(schedule), encoding="utf-8")
            control[1].write_text("\n".join(seal(rows)), encoding="utf-8")
            pair = json.loads(subprocess.check_output(cmd + paths + ["--against"] + control))
            self.assertEqual(pair["candidate"], smoke)
            self.assertEqual(pair["candidate_minus_control_ns"], dict(p50=0, p95=0))
            paths[1].write_text("{}\n", encoding="utf-8")
            broken = subprocess.run(cmd + paths, capture_output=True)
            self.assertEqual((broken.returncode, broken.stdout), (2, b""))
            self.assertNotIn(b"Traceback", broken.stderr)


if __name__ == "__main__":
    unittest.main()
