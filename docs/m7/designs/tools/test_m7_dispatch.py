"""Historical capture integrity and replay of new paired dispatch samples."""
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from pathlib import Path
import re
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_dispatch as native
    from .experiments import dispatch
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_dispatch as native
    from experiments import dispatch


class DispatchProvenance(unittest.TestCase):
    sample = native.SAMPLE.read_text(encoding="utf-8")
    report = native.REPORT.read_text(encoding="utf-8")

    def test_whole_capture_includes_method_columns_and_session_boundary(self):
        for old, new in (
            ("no Luau VM", "including Luau VM"),
            ("Apple LLVM 17", "Apple LLVM 16"),
            ("512/1024", "128/128"),
            ("Q3 is below forward Q1", "Q1 is below forward Q3"),
            ("ns_f ns_i", "ns_i ns_f"),
            ("on the same host", "on another device"),
        ):
            with self.subTest(field=old):
                self.assertIn(old, self.sample)
                with self.assertRaisesRegex(ValueError, "capture changed"):
                    native.validate(self.sample.replace(old, new), self.report)

    def test_disallow_changes_to_the_method_decisions_and_direction(self):
        for old, new in (
            ("seed 730035", "seed 730905"),
            ("16,384 batches", "16,000 batches"),
            ("indexed Q3 below forward Q1", "indexed Q1 below forward Q3"),
            ("no individual timings", "all individual timings"),
            ("Forward → indexed", "Indexed → forward"),
            ("Pass · 2 batches", "Pass · 18 batches"),
            ("Fail · retain forward", "Pass · retain indexed"),
            ("Time saved", "Time added"),
            ("−2.04%", "2.04%"),
            ("63.73–65.55% less", "63.73–65.55% more"),
        ):
            with self.subTest(field=old):
                self.assertIn(old, self.report)
                with self.assertRaises(ValueError):
                    native.validate(self.sample, self.report.replace(old, new, 1))

    def test_full_native_trace_covers_every_lifetime_fingerprint(self):
        old = native.check()
        full = native.check(include_lifetime=True)
        self.assertEqual(len(old), 13)
        self.assertEqual(len(full), 27)
        self.assertEqual(full[:1] + full[15:], old)
        for number in range(1, 5):
            capture = native.HERE / "dispatch" / f"lifetime-{number:02}.txt"
            headers = [line for line in capture.read_text(encoding="utf-8").splitlines()
                       if line.startswith(("MC ", "DA "))]
            self.assertEqual(full[1:15], headers)

    def test_dispatch_and_lifetime_tables_are_reconstructed_from_samples(self):
        with TemporaryDirectory() as tmp:
            report = Path(tmp, "report.md")
            for old, new in (("76.45% | 76.53%", "76.54% | 76.53%"),
                             ("40.83% | 41.28%", "41.28% | 40.83%"),
                             ("| 16–22 |", "| 16–21 |"),
                             ("| Gather control |", "| Selector workload |"),
                             ("−105.30 to −98.17 L", "−105.30 to −98.17 W"),
                             ("23.21 to 26.19 W", "23.21 to 26.91 W"),
                             ("−2.97 to 1.04 |", "−2.97 to 1.04 W |")):
                with self.subTest(field=old), patch.object(native, "REPORT", report):
                    self.assertIn(old, self.report)
                    report.write_text(self.report.replace(old, new, 1), encoding="utf-8")
                    with self.assertRaises(ValueError):
                        native.check()

    def test_guard_even_non_quartile_samples_in_each_series(self):
        read = Path.read_text
        for filename, case, phase, arm, replay in (
            ("arm64-01.txt", "MC zero", "dispatch", 3, native.validate_raw),
            ("gather-04.txt", "MC zero", "dispatch", 3, native.validate_raw),
            ("lifetime-02.txt", "MC filtered", "bind", 3, native.validate_lifetime),
            ("lifetime-04.txt", "DA dense", "life64", 4, native.validate_lifetime),
        ):
            target = native.HERE / "dispatch" / filename
            lines = read(target, encoding="utf-8").splitlines(keepends=True)
            # Raise only the largest total. Replay must agree, but the archive must reject the edit.
            start = next(i for i, line in enumerate(lines) if line.startswith(case + " "))
            sample = next(i for i in range(start + 1, len(lines)) if lines[i].startswith(phase + " 1 "))
            index = max(range(sample, sample + 9), key=lambda i: int(lines[i].split()[arm]))
            fields = lines[index].split()
            fields[arm] = str(int(fields[arm]) + 1)
            lines[index] = " ".join(fields) + "\n"
            edited = "".join(lines)
            self.assertEqual(replay(edited), replay(read(target, encoding="utf-8")))

            def mutate(path, *args, **kwargs):
                return edited if path == target else read(path, *args, **kwargs)

            with patch.object(Path, "read_text", mutate), self.assertRaisesRegex(ValueError, "sample changed"):
                native.check()

    def test_row_order_and_spacing_do_not_affect_the_result(self):
        lines = self.report.splitlines()
        i = next(i for i, line in enumerate(lines) if line.startswith("| MC · 1 of 16"))
        lines[i], lines[i + 1] = lines[i + 1].replace(" | ", "  |  "), lines[i]
        native.validate(self.sample, "\n".join(lines))
        lines[i] = lines[i + 1]
        with self.assertRaisesRegex(ValueError, "incorrect dispatch summary"):
            native.validate(self.sample, "\n".join(lines))


class RawDispatch(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        parity, *signatures = native.check()
        lines = [parity, "Native scope selection + digest only, no Luau VM. Test",
                 *native.RAW_HEADER]
        # Indexed time, indexed rebuild, gain, and expected crossover. Sparse
        # needs two batches by just 1 ns over 512 rebuilds. Moderate ties at
        # the quartile boundary, near-dense clears it by a single total ns.
        cases = {
            "zero": (819200, 30721, "50.00", "retain-forward"),
            "sparse": (819200, 30721, "50.00", "2.00"),
            "moderate": (1474560, 5120, "10.00", "retain-forward"),
            "filtered": (819200, 4096, "50.00", "1.00"),
            "near-dense": (1474559, 5120, "10.00", "1.00"),
            "dense": (2048000, 30721, "-25.00", "retain-forward"),
        }
        for signature in signatures:
            lines.append(signature)
            i, new, gain, verdict = cases[signature.split()[1]]
            offsets = (0, 2, -3, 4, -1, -4, 3, -2, 1)
            for phase, fwd, idx, step in (("dispatch", 1638400, i, 40960),
                                           ("rebuild", 5120, new, 1)):
                for pair, offset in enumerate(offsets, 1):
                    order = "FI" if pair % 2 else "IF"
                    lines.append(f"{phase} {pair} {order} {fwd + step*offset} {idx - step*offset}")
            lines.append(f"summary 1556480 1638400 1720320 {i-81920} {i} {i+81920} "
                         f"5118 5120 5122 {new-2} {new} {new+2} {gain} {verdict}")
        cls.raw = "\n".join(lines)

    def test_unrounded_screen_and_signed_rebuild_crossover(self):
        table = native.validate_raw(self.raw)
        self.assertEqual(len(table.splitlines()), 14)
        self.assertIn("| MC sparse | 95.00 / 100.00 / 105.00 | 45.00 / 50.00 / 55.00 "
                      "| 10.00 / 10.00 / 10.00 | 60.00 / 60.00 / 60.01 | 50.00% | 2 |", table)
        self.assertIn("-25.00% | retain-forward |", table)

    def test_cli_preserves_forward_control_across_line_endings_and_padding(self):
        with TemporaryDirectory() as tmp:
            capture = Path(tmp, "capture.txt")
            for suffix, mode in (("", "branching forward"), (" [gather]", "forward gather")):
                for newline, padding in (("\n", ""), ("\n", " "), ("\r\n", " \t")):
                    raw = self.raw.replace("VM. Test", "VM. Test" + suffix + padding)
                    capture.write_bytes(raw.replace("\n", newline).encode())
                    with self.subTest(mode=mode, newline=newline, padding=padding), \
                            patch.object(sys, "argv", ["m7_dispatch", "--raw", str(capture)]), \
                            redirect_stdout(StringIO()) as out:
                        native.main()
                        self.assertIn(f"F = {mode}, I = indexed.", out.getvalue())

    def test_reject_unknown_duplicated_or_malformed_controls(self):
        for version in ("", "[gather]", "Test [lifetime]", "Test [unknown]", "Test [gather] [gather]",
                        "Test [gather] extra", "Test [gather", "Test[gather]", "Test\n [gather]"):
            with self.subTest(version=version), self.assertRaisesRegex(ValueError, "header"):
                native.validate_raw(self.raw.replace("VM. Test", "VM. " + version))

    def test_reverse_order_preserves_fi_columns_and_alternates_both_phases(self):
        indexed = self.raw.replace("total_ns_i\n", "total_ns_i (indexed first)\n")
        with self.assertRaises(ValueError):
            native.validate_raw(indexed)
        swapped = indexed.replace(" FI ", " XX ").replace(" IF ", " FI ").replace(" XX ", " IF ")
        self.assertEqual(native.validate_raw(swapped), native.validate_raw(self.raw))
        with self.assertRaises(ValueError):
            native.validate_raw(swapped.replace("rebuild 1 IF", "rebuild 1 FI", 1))

    def test_reject_corrupt_method_trace_samples_or_summary(self):
        for old, new in (
            ("seed=730035", "seed=730036"), ("16384", "16385"), ("512 full", "511 full"),
            ("0x7fb048db6c16125", "0x7fb048db6c16126"), ("224.00 14.00", "224.00 15.00"),
            ("MC sparse", "MC dense"), ("dispatch 2 IF", "dispatch 2 FI"),
            ("rebuild 1 FI", "dispatch 1 FI"), ("rebuild 3 FI", "rebuild 1 FI"),
            ("FI 1638400", "FI 0"), ("FI 1638400", "FI -1"), ("FI 1638400", "FI 1.5"),
            ("FI 1638400", "FI 9223372036854775808"), ("FI 1638400", "FI 1638401"),
            ("summary 1556480", "summary 1556479"), ("5118 5120", "5118 5119"),
            ("50.00 2.00", "49.99 2.00"), ("50.00 2.00", "50.00 1.00"),
            ("10.00 retain-forward", "10.00 1.00"), ("50.00 retain-forward", "50.00 2.00"),
        ):
            with self.subTest(field=old, replacement=new):
                self.assertIn(old, self.raw)
                with self.assertRaises(ValueError):
                    native.validate_raw(self.raw.replace(old, new, 1))

    def test_reject_missing_or_extra_records(self):
        for data in ("", self.raw.rsplit("\n", 1)[0], self.raw + "\nextra"):
            with self.assertRaises(ValueError):
                native.validate_raw(data)


class LifetimeDispatch(unittest.TestCase):
    forward = (native.HERE / "dispatch/lifetime-01.txt").read_text(encoding="utf-8")
    indexed = (native.HERE / "dispatch/lifetime-02.txt").read_text(encoding="utf-8")

    def test_single_scope_trials_keep_the_same_fingerprints_but_name_their_own_controls(self):
        # Exercise the parser on synthetic timing inputs, in both orders.
        old = "F=original indexed bind or forward gather lifetime. I=tiled indexed."
        new = "F=forward gather. I=single-scope index with forward gather fallback."
        for raw in (self.forward, self.indexed):
            trial = raw.replace("[lifetime]", "[single]").replace(old, new)
            self.assertEqual(native.validate_lifetime(trial), native.validate_lifetime(raw))
            for bad in (trial.replace(new, old), trial.replace("[single]", "[lifetime]"),
                        trial.replace("[single]", "[lifetime] [single]"),
                        trial.replace("DA thin", "DA dense"), trial.replace("life1 2", "life1 1")):
                with self.assertRaises(ValueError):
                    native.validate_lifetime(bad)
            with TemporaryDirectory() as tmp:
                path = Path(tmp, "trial.txt")
                path.write_text(trial, encoding="utf-8")
                with patch.object(sys, "argv", ["m7_dispatch", "--lifetime", str(path)]), \
                        redirect_stdout(StringIO()) as out:
                    native.main()
                self.assertIn("I = single-scope index", out.getvalue())
                self.assertIn("fallback to forward gather", out.getvalue())

    def test_archive_requires_fi_if_if_fi_even_if_digests_move_with_files(self):
        with TemporaryDirectory() as tmp:
            archive = Path(tmp, "dispatch")
            archive.mkdir()
            order = (1, 2, 4, 3)
            for number, original in enumerate(order, 1):
                source = native.HERE / "dispatch" / f"lifetime-{original:02}.txt"
                (archive / f"lifetime-{number:02}.txt").write_bytes(source.read_bytes())
            digests = tuple(native.LIFETIME_DIGESTS[n - 1] for n in order)
            with patch.object(native, "HERE", Path(tmp)), patch.object(native, "LIFETIME_DIGESTS", digests):
                with self.assertRaisesRegex(ValueError, "initial lifetime arm"):
                    native.validate_lifetime(self.forward)

    def test_quartiles_per_bind_and_per_batch_in_either_order(self):
        # Change just MC sparse. A 1 ns difference in a total must break a
        # quartile tie even when the per-batch times display identically.
        offsets = (0, 2, -3, 4, -1, -4, 3, -2, 1)
        medians = {"bind": 5 * 512, "life1": 12 * 8192 + 1, "life4": 12 * 8192,
                   "life16": 8 * 8192, "life64": 8 * 8192 - 1}
        for raw in (self.forward, self.indexed):
            lines = raw.splitlines()
            start = next(i for i, line in enumerate(lines) if line.startswith("MC sparse ")) + 1
            for i in range(start, start + len(medians) * len(offsets)):
                phase, number, order, *_ = lines[i].split()
                scale = 512 if phase == "bind" else 8192
                shift = offsets[int(number) - 1] * (scale // 2)
                lines[i] = f"{phase} {number} {order} {10 * scale + shift} {medians[phase] - shift}"
            table = native.validate_lifetime("\n".join(lines))
            self.assertEqual(len(table.splitlines()), 2 + 14 * 5)
            for phase, indexed, gain, outcome in (
                ("bind", "4.00 / 5.00 / 6.00", "50.00", "win"),
                ("life1", "11.00 / 12.00 / 13.00", "-20.00", "loss"),
                ("life4", "11.00 / 12.00 / 13.00", "-20.00", "overlap"),
                ("life16", "7.00 / 8.00 / 9.00", "20.00", "overlap"),
                ("life64", "7.00 / 8.00 / 9.00", "20.00", "win"),
            ):
                self.assertIn(f"| MC sparse | {phase} | 9.00 / 10.00 / 11.00 | {indexed} "
                              f"| {gain}% | {outcome} |", table)

    def test_reject_changed_input_and_each_schedule_digest(self):
        identity = next(line for line in self.forward.splitlines() if line.startswith("DA thin "))
        for field in range(2, 7):
            words = identity.split()
            words[field] = hex(int(words[field], 16) ^ 1)
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "DA thin"):
                native.validate_lifetime(self.forward.replace(identity, " ".join(words), 1))

    def test_reject_corrupt_method_workload_phase_or_order(self):
        for old, new in (
            ("seed=730035", "seed=730036"), ("8192 batches", "8191 batches"),
            ("8 manifests", "7 manifests"), ("64 fixtures", "63 fixtures"),
            ("IF first.", "FI first."), ("total_ns_f total_ns_i", "total_ns_i total_ns_f"),
            ("MC thin", "MC sparse"), ("DA dense", "MC dense"),
            ("bind 1 IF", "bind 1 FI"), ("life1 2 FI", "life1 2 IF"),
            ("life4 9 IF", "life4 7 IF"), ("life16 1 IF", "life4 1 IF"),
            ("life64 3 IF", "life32 3 IF"),
        ):
            with self.subTest(field=old):
                self.assertIn(old, self.indexed)
                with self.assertRaises(ValueError):
                    native.validate_lifetime(self.indexed.replace(old, new, 1))

    def test_reject_truncated_arms_bad_totals_and_wrong_record_count(self):
        prefix, last = self.forward.rstrip().rsplit("\n", 1)
        pair, f, i = last.rsplit(" ", 2)
        for totals in (f, i, f"{f} 0", f"-1 {i}", f"{f} {2**63}", f"{f} {i} {i}"):
            with self.subTest(totals=totals), self.assertRaises(ValueError):
                native.validate_lifetime(f"{prefix}\n{pair} {totals}")
        for raw in ("", prefix, self.forward + last):
            with self.assertRaises(ValueError):
                native.validate_lifetime(raw)


class SingleScopeDispatch(unittest.TestCase):
    def test_all_kinds_and_ordinals_including_zero_and_disabled_listeners(self):
        for count in (16, 32):
            active = (1 << count) - 1
            for offset in range(count):
                scopes = [(None, []) for _ in range(count)]
                for kind in range(256):
                    scopes[(offset + kind) % count][1].append((kind, kind % 3, kind))
                plan = dispatch.single_index(scopes)
                self.assertEqual(len(plan.planes), count.bit_length() - 1)
                self.assertEqual([plan[kind] for kind in range(256)], dispatch.invert(scopes))
                events = [(kind, 0) for kind in (0, 63, 64, 127, 128, 191, 192, 255)]
                self.assertEqual(dispatch.compare(scopes, events, active), (count * 8, 8))
                self.assertEqual(dispatch.compare(scopes, events, 0), (count * 8, 0))

    def test_duplicate_declarations_keep_priority_order_and_repeated_events(self):
        scopes = [(7, [(255, 2, 0), (255, 0, 1), (255, 0, 2)])]
        plan = dispatch.single_index(scopes)
        self.assertEqual((plan[0], plan[255]), (0, 1))
        events = [(0, 7), (255, 7), (255, 8), (255, 7)]
        visits, trace = dispatch.route(scopes, events, 1, plan)
        self.assertEqual(visits, 3)
        self.assertEqual(trace, [(i, priority, 0, ordinal) for i in (1, 3)
                                 for priority, ordinal in ((0, 1), (0, 2), (2, 0))])

    def test_last_kind_collision_requires_full_fallback_before_eligibility(self):
        scopes = [(None, [(0, 0, 0), (255, 1, 1)])] + [(None, []) for _ in range(31)]
        events = [(0, 1), (255, 1)]
        before = dispatch.single_index(scopes)
        scopes[-1] = (2, [(255, 0, 0)])
        self.assertIsNone(dispatch.single_index(scopes))
        self.assertEqual(dispatch.compare(scopes, events, 1), (64, 2))
        self.assertEqual(dispatch.compare(scopes, events, 1 | (1 << 31)), (64, 3))
        self.assertEqual(before[255], 1)
        scopes[-1] = (2, [(192, 0, 0)])
        self.assertEqual(dispatch.single_index(scopes)[192], 1 << 31)

    def test_validation_survives_early_collision(self):
        for bad in ((256, 0, 0), (-1, 0, 0), (0, 3, 0)):
            with self.assertRaises(ValueError):
                dispatch.single_index([(None, [(0, 1, 0)]), (None, [(0, 1, 0), bad])])
        with self.assertRaises(ValueError):
            dispatch.single_index([(None, [])] * 33)

    def test_batched_soa_event_ring_slice_dispatch(self):
        for count in (16, 32):
            scopes = [(None, [(i, i % 3, i) for i in range(14)]) for _ in range(count)]
            events = [(i, 3) for i in range(14)]
            active = (1 << count) - 1
            self.assertEqual(dispatch.compare_batched(scopes, events, active), (count * 14, count))
            self.assertEqual(dispatch.compare_batched(scopes, events, 0), (count * 14, 0))
        # Owner filtering, duplicate handlers, and mixed priorities match scalar oracle exactly.
        scopes = [(7, [(255, 2, 0), (255, 0, 1), (255, 0, 2)]),
                  (None, [(255, 1, 0), (0, 0, 1)])]
        events = [(0, 7), (255, 7), (255, 8), (255, 7)]
        self.assertEqual(dispatch.compare_batched(scopes, events, 3), (8, 2))
        for bad_mask in (-1, 4):
            with self.assertRaises(ValueError):
                dispatch.route_batched(scopes, events, bad_mask, dispatch.invert(scopes))


class V5CaptureTests(unittest.TestCase):
    """--v5 must reject an edited capture. The current form is made from an archived one, so the timings are not new."""
    archive = (native.HERE / "dispatch" / "v5-router-01.txt").read_text(encoding="utf-8")
    TAIL = """\
v5_router_v2 rules=62 csr_bytes=2430 fixed_bytes=10560 ram_saved_pct=76.99 base_ns=32.12 v2_ns=0.95 saved_pct=97.04
v5_pred_v21 base_ns=176.73 v21_ns=7.38 saved_pct=95.82
v5_stage_v52 hero_rig_bytes=16
v53_phys_abi ray_req=32
v54_jobs_abi skernel=64
v55_lw_abi citizen=48
v56_p5_abi ui_patch=32
v57_procgen_abi vtx16=16
"""

    @classmethod
    def setUpClass(cls):
        text = cls.archive.replace("Sapphire Luau v5.0 EventRouter64 + O(1) Robin-Hood Disclosure.",
                                   "Sapphire Luau v5.9 EventRouter64V2 + DisclosureMap v2 + PredOp8 v2.1.")
        for line in cls.archive.splitlines():
            if line.startswith("v5_disclosure "):
                kv = dict(tok.split("=", 1) for tok in line.split()[1:])
                q, linear = int(kv["Q"]), float(kv["probes_lin"])
                own, plain = 6 * q + 8 + 16 * (q + 1), 40 * q
                text = text.replace(line, (
                    f"v5_disclosure Q={q} max_psl=3 probes_lin={linear:.2f} probes_rh=12.00 "
                    f"probe_saved_pct={100 * (linear - 12) / linear:.2f} index_bytes={6 * q + 8} total_bytes={own} "
                    f"hash_map_bytes={plain} ram_saved_pct={100 * (plain - own) / plain:.2f} drops=0"))
        cls.current = text.rstrip("\n") + "\n" + cls.TAIL

    def rejects(self, text, message):
        with self.assertRaisesRegex(ValueError, message):
            native.validate_v5(text)

    def test_archive_is_named_historical_and_the_current_form_is_accepted(self):
        old, new = native.validate_v5(self.archive), native.validate_v5(self.current)
        self.assertEqual(old["version"], "v5.0 Robin-Hood (historical)")
        self.assertEqual(new["version"], "v5.9 DisclosureMap v2")
        self.assertEqual((len(new["rom"]), len(new["dyn"]), len(new["disclosure"])), (12, 14, 4))
        with redirect_stdout(StringIO()) as out, patch.object(sys, "argv", ["m7_dispatch.py", "--v5"]):
            native.main()
        self.assertIn("v5.0 Robin-Hood (historical)", out.getvalue())

    def test_edited_summaries_digests_and_probe_counts_are_rejected(self):
        for text in (self.archive, self.current):
            lines = text.splitlines()
            for index, line in enumerate(lines):
                words = line.split()
                if words[0] in ("summary_rom", "summary_disclosure"):
                    for field in (1, 2, 3):
                        edited = [*words]
                        edited[field] = f"{float(edited[field]) + 0.01:.2f}"
                        with self.subTest(line=line, field=field):
                            self.rejects("\n".join([*lines[:index], " ".join(edited), *lines[index + 1:]]),
                                         f"invalid {words[0]}")
                elif words[0] in ("v5_rom", "v5_dyn"):
                    edited = line[:-1] + ("0" if line[-1] != "0" else "1")
                    with self.subTest(line=line):
                        self.rejects("\n".join([*lines[:index], edited, *lines[index + 1:]]), "trace parity mismatch")
        self.rejects(self.archive.replace("probes_rh=4.00", "probes_rh=12.00", 1), "tariff of 4.00")
        self.rejects(self.current.replace("probes_rh=12.00", "probes_rh=4.00", 1), "tariff of 12.00")
        self.rejects(self.current.replace("drops=0", "drops=1", 1), "dropped keys")
        for name in ("probe_saved_pct", "ram_saved_pct"):
            self.rejects(self.current.replace(f"{name}=", f"{name}=1", 1), f"incorrect {name}")

    def test_the_eight_trailing_lines_are_complete_ordered_and_consistent(self):
        body, tail = self.current[:-len(self.TAIL)], self.TAIL.splitlines()
        for bad in (tail[:-1], [], [*tail[1:], tail[0]], [*tail[:2], *tail[3:], tail[2]]):
            with self.subTest(count=len(bad)):
                self.rejects(body + "\n".join(bad), "missing or misplaced trailing lines")
        self.rejects(self.current + "v58_abi nav=32\n", "extra trailing lines")
        self.rejects(self.archive + self.TAIL, "extra trailing lines")
        for old, new, message in (
            ("saved_pct=97.04", "saved_pct=97.14", "saved_pct for v5_router_v2"),
            ("saved_pct=95.82", "saved_pct=94.82", "saved_pct for v5_pred_v21"),
            ("ram_saved_pct=76.99", "ram_saved_pct=94.55", "ram_saved_pct for v5_router_v2"),
            ("csr_bytes=2430", "csr_bytes=576", "table bytes"),
        ):
            with self.subTest(field=old):
                self.assertIn(old, self.TAIL)
                self.rejects(self.current.replace(old, new), message)

    def test_a_missing_field_or_a_short_capture_is_reported_without_a_traceback(self):
        for field in ("max_psl=3", "probes_lin=", "probes_rh=12.00", "probe_saved_pct=", "total_bytes=", "hash_map_bytes=",
                      "ram_saved_pct=", "drops=0", "rules=62", "csr_bytes=2430", "fixed_bytes=10560", "base_ns=32.12",
                      "v2_ns=0.95", "v21_ns=7.38"):
            key = field.partition("=")[0]
            text = re.sub(rf" {re.escape(field)}\S*", "", self.current, count=1)
            with self.subTest(field=key):
                self.assertNotEqual(text, self.current)
                self.rejects(text, f"missing field {key} in v5_")
        self.rejects(self.current.replace(" drops=0", " drops", 1), "bad field 'drops' in v5_disclosure")
        self.rejects(self.current.replace("drops=0", "drops=none", 1), "field drops in v5_disclosure is not a number")
        lines = self.current.splitlines()
        first_summary = next(i for i, line in enumerate(lines) if line.startswith("summary_rom"))
        for count in (first_summary, first_summary + 1):
            self.rejects("\n".join(lines[:count]), "v5 capture ends early")
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "capture.txt"
            path.write_text(self.current.replace(" drops=0", "", 1), encoding="utf-8")
            with redirect_stderr(StringIO()) as err, patch.object(sys, "argv", ["m7_dispatch.py", "--v5", str(path)]):
                with self.assertRaises(SystemExit) as stop:
                    native.main()
        self.assertEqual(stop.exception.code, 2)
        self.assertIn("missing field drops", err.getvalue())


if __name__ == "__main__":
    unittest.main()
