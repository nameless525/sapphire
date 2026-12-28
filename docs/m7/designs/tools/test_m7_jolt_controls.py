"""D7 leaf, tree and inherited query controls using only retained captures."""
from contextlib import redirect_stderr, redirect_stdout
import gzip
from io import StringIO
import os
from pathlib import Path
import random
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from .fp_gate import fused, verify as fp
    from .fp_gate.folding import verify as folding
    from .jolt import poses, probe, slices
    from .jolt.claims import check as claims
    from .jolt.controller import check as controller
    from .jolt.queue import check as queue, orders
    from .jolt.geometry import check as geometry
    from .jolt.sharp import check as sharp
    from .jolt.support_y.gjk import verify as gjk
    from .jolt.queue.timing import check as timing
    from .jolt.window import check as window
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from fp_gate import fused, verify as fp
    from fp_gate.folding import verify as folding
    from jolt import poses, probe, slices
    from jolt.claims import check as claims
    from jolt.controller import check as controller
    from jolt.queue import check as queue, orders
    from jolt.geometry import check as geometry
    from jolt.sharp import check as sharp
    from jolt.support_y.gjk import verify as gjk
    from jolt.queue.timing import check as timing
    from jolt.window import check as window


class JoltControls(unittest.TestCase):
    def test_pose_selection_reuses_only_layout_and_handles_full_width(self):
        rng = random.Random(73)
        rows = [poses.TICKS]
        expected = [0] * 6
        tick = 0
        for n in (1, 3, 4, 5, 6, 65, 128, 65, 128):
            for dead in (0, (1 << n) - 1, rng.getrandbits(n), 0):
                roster = list(range(n))
                active = [i for i in roster if not dead & (1 << i)]
                for gate in (("cold" if not tick else "roster"), "compare", "compare",
                             "command", "compare", "compare"):
                    tick += 1
                    mask = (0, (1 << n) - 1, rng.getrandbits(n))[tick % 3] if gate == "compare" else 0
                    frozen = rng.getrandbits(n)
                    rows.append(f"a,{tick},{n},128,{128-n},0,0,{gate},{mask:x},{dead:x},{frozen:x}\n".encode())
                    if gate != "compare":
                        continue

                    def guarded(indices):
                        m = len(indices)
                        votes = [i for i in indices if mask & (1 << i)]
                        if m and any(indices[k] in votes for k in (0, m // 3, 2 * m // 3, m - 1)):
                            return votes
                        return []

                    hits, survivors = guarded(roster), guarded(active)
                    expected[0] += sum(bool(mask & (1 << i)) for i in roster)
                    expected[1] += len(hits)
                    expected[2] += len(hits) == n
                    expected[3] += sum(i not in active for i in hits)
                    expected[4] += len(survivors)
                    expected[5] += sum(bool(frozen & (1 << i)) for i in survivors)
        record, = poses.reconstruct(b"".join(rows))
        self.assertEqual([record[i] for i in (4, 5, 7, 14, 15, 18)], expected)

    def test_queue_boundaries_and_coverage(self):
        records = queue.reference()
        for cap, solo, split in [(128, 125, 106), (512, 502, 483), (1024, 1004, 985)]:
            self.assertIn(f"split {cap} {split+1} {split+1} {split} {split+1} 1".encode(), records["shared"])
            self.assertIn(f"contiguous {cap} {solo} {solo} 0".encode(), records["shared"])
            self.assertIn(f"isolated {cap} {cap} {cap} 0".encode(), records["separate"])
        for raw in records.values():
            rows = [row.split() for row in raw.splitlines()]
            miss, = [row for row in rows if row[:2] == [b"miss", b"8"]]
            even, = [row for row in rows if row[:4] == [b"stress", b"3", b"even", b"1024"]]
            # A producer fills its queue once: 1,024 // 8 pairs, and 3 * (1,024 // 3).
            self.assertGreaterEqual(int(miss[2]), 128)
            self.assertEqual((int(miss[2]) + int(miss[3]), miss[4]), (1024, b"1024"))
            self.assertGreaterEqual(int(even[4]), 1023)
            self.assertEqual(int(even[4]) + int(even[5]), 8192)
        self.assertIn(b"fragmented 8 128 108 110 3", records["shared"])

    def test_controller_records(self):
        with patch.object(controller, "run") as run, redirect_stdout(StringIO()) as report:
            controller.main([])
            run.assert_not_called()
        self.assertIn("all 192042/502117 (38.25%)", report.getvalue())
        self.assertIn("nav-chase 3621/146604 (2.47%)", report.getvalue())

    def test_claims_agree_with_the_documents(self):
        values = claims.recorded_values()
        self.assertEqual(claims.check_documents(values), [])
        output = StringIO()
        with redirect_stdout(output):
            self.assertEqual(claims.main([]), 0)
        self.assertIn("SKIPPED the measurements: no Jolt given.", output.getvalue())

    def test_claims_find_each_change(self):
        values = claims.recorded_values()
        self.assertEqual(claims.compare(values, values), [])
        for program, keys in claims.CLAIMS.items():
            for key, (_, texts) in keys.items():
                changed = {**values, program: {**values[program], key: "-1"}}
                problem, = claims.compare(values, changed)
                where = dict.fromkeys(claims.position(*place) for place in claims.places(program, key))
                self.assertTrue(problem.endswith(f"measured -1; printed in {', '.join(where) or 'no document'}"), problem)
                self.assertEqual(bool(where), bool(texts), key)
                prints = any(claims.re.compile(pattern).groups for _, pattern in texts)
                self.assertEqual(bool(claims.check_claim(program, key, "-1")), prints, key)
                for document, pattern in texts:
                    # Every text is needed: without it the check fails
                    def without(name, document=document, pattern=pattern):
                        text = claims.read_document(name)
                        return claims.re.sub(pattern, "", text) if document in (name, claims.EVERY) else text
                    self.assertTrue(any(f"the text for {key} is gone, looked for {pattern}" in problem
                                        for problem in claims.check_claim(program, key, values[program][key], without)), (key, pattern))
        problem, = claims.compare(values, {**values, "jobs": "it does not build"})
        self.assertIn("jobs: no values, it does not build", problem)

    def test_claims_name_every_place_with_a_known_spelling(self):
        # A place that CLAIMS does not name would stay old after a Jolt upgrade without a sign
        spellings = {
            "size.ObjectLayer": r"sizeof\((?:JPH::)?ObjectLayer\)|\b64-bit `?ObjectLayer\b",
            "size.BodyPair": r"sizeof\((?:JPH::)?BodyPair\)",
            "size.Step": r"\b11,?824\b",
            "size.pair_entry": r"\b40 B` `BodyPair|\b(?!five )\w+ 40 B pair|(?<![\w.,])40P\b",
            "size.manifold_entry_1_point": r"\b80 B` 1-pt|(?<![\w.,])80M \+",
            "size.manifold_entry_4_points": r"\b164 B (?:manifold|four-point|pair)|(?<![\w.,])164[CM]\b",
            "size.cached_point": r"\b28 B` `ExtraPoint|(?<![\w.,])28E\b",
            "size.max_constraint": r"cMaxConstraintSize|(?<![\w.,])504C\b|\(504 \+",
            "size.CharacterContact": r"512 × 160\b",
            "limit.contact_constraints": r"8,?521,?760",
            "limit.splits": r"cNumSplits|\b32 splits\b",
            "limit.barrier_jobs": r"2,?048-entry",
            "limit.physics_jobs": r"2,?048`? jobs|cMaxPhysicsJobs",
            "limit.concurrency": r"cMaxConcurrency",
            "limit.tree_build_stack": r"entry build stack|of the build stack",
            "limit.tree_abort_stack": r"entry abort stack|of the abort stack",
            "default.in_flight_pairs": r"16,?384(?:-pair| control)",
            "jobs.steps_until_full": r"`81` steps",
        }
        programs = {key: program for program, keys in claims.CLAIMS.items() for key in keys}

        def unnamed(key, spelling, read=claims.read_document):
            named, count = {}, 0
            for name, match in claims.places(programs[key], key, read):
                named.setdefault(name, []).append(match.span())
            for name in claims.documents():
                for match in claims.re.finditer(spelling, read(name)):
                    count += 1
                    if not any(start < match.end() and match.start() < end for start, end in named.get(name, [])):
                        yield claims.position(name, match)
            self.assertTrue(count, key)

        for key, spelling in spellings.items():
            self.assertEqual(list(unnamed(key, spelling)), [], key)
        # Control: another wording in a page without a place of its own
        extra = {claims.D8: "\nA barrier holds 2,048-entry spans.\n"}
        self.assertEqual(len(list(unnamed("limit.barrier_jobs", spellings["limit.barrier_jobs"],
                                          lambda name: claims.read_document(name) + extra.get(name, "")))), 1)

    def test_claims_read_the_stack_sizes_in_the_source(self):
        header = "\tstatic constexpr int\t\tcStackSize = 128;\n"
        code = """QuadTree::NodeID QuadTree::BuildTree(int inNumber)
{
\tStackEntry stack[cStackSize / 4]; // a comment
\tJPH_ASSERT(top < cStackSize / 4);
}

void QuadTree::AddBodiesAbort(int inNumber)
{
\tNodeID node_stack[cStackSize];
\tJPH_ASSERT(top < cStackSize);
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            folder = Path(temporary, "Jolt/Physics/Collision/BroadPhase")
            folder.mkdir(parents=True)
            self.assertIn("is not readable", claims.read_source(Path(temporary)))
            for old, new, expected in (
                ("", "", {"limit.tree_abort_stack": "128", "limit.tree_build_stack": "32"}),
                ("cStackSize / 4", "cStackSize / 8", {"limit.tree_abort_stack": "128", "limit.tree_build_stack": "16"}),
                ("cStackSize]", "cStackSize / 2]", "QuadTree::AddBodiesAbort"),
                ("stack[cStackSize / 4]", "stack[cStackSize / 8]", "QuadTree::BuildTree"),
                ("stack[cStackSize / 4]", "stack[32]", "QuadTree::BuildTree"),
                ("BuildTree", "Build", "QuadTree::BuildTree"),
            ):
                (folder / "QuadTree.h").write_text(header)
                (folder / "QuadTree.cpp").write_text(code.replace(old, new) if old else code)
                found = claims.read_source(Path(temporary))
                if isinstance(expected, str):
                    self.assertIn(expected, found)
                else:
                    self.assertEqual(found, expected)

    def test_claims_against_jolt(self):
        source = os.environ.get("SAPPHIRE_JOLT_SRC")
        if not source:
            self.skipTest("set SAPPHIRE_JOLT_SRC to an unpacked Jolt to measure the claims again")
        output = StringIO()
        with redirect_stdout(output):
            status = claims.main(["--source", source])
        self.assertEqual(status, 0, output.getvalue())

    def test_cli_requires_explicit_native_inputs(self):
        for module, native, invalid in (
            (geometry, "capture", (["--arch", "local"], ["local"])),
            (window, "rebuild", (["--arch", "local"], ["--archive", "local", "--tim"], ["--time"])),
            (sharp, "run", ([], ["--archive"], ["--hel"], ["local", "extra"])),
        ):
            with patch.object(module, native) as build, redirect_stderr(StringIO()), redirect_stdout(StringIO()):
                for args in invalid:
                    with self.subTest(module=module.__name__, args=args), self.assertRaises(SystemExit) as error:
                        module.main(args)
                    self.assertEqual(error.exception.code, 2)
                build.assert_not_called()

    def test_leaf_paired_gains_and_losses(self):
        with patch.object(geometry, "capture") as build, redirect_stdout(StringIO()) as report:
            geometry.main([])
            build.assert_not_called()
        rows = [row for row in map(str.split, report.getvalue().splitlines()) if row and row[0] in geometry.EXPECTED]
        self.assertEqual([row[0] for row in rows], list(geometry.EXPECTED) * 2)
        self.assertEqual([row[-2:] for row in rows[::5]], [["16.4", "-7.9"], ["16.1", "-7.7"]])
        self.assertEqual([row[-1] for row in rows[2::5]], ["38.1", "38.8"])
        self.assertEqual([row[-1] for row in rows[4::5]], ["-54.9", "-55.3"])

    def test_leaf_controls_rounds_and_durations(self):
        raw = gzip.decompress((geometry.HERE / "run.csv.gz").read_bytes())
        for invalid in (raw[1:], raw[:-1], raw + b"\n", raw.replace(b"unique,1,", b"unique,0,"),
                        raw.replace(b"cycle,0,48,0,36", b"cycle,0,48,0,37"),
                        raw.replace(b"reject,63,0", b"reject,63,1")):
            with redirect_stdout(StringIO()), self.assertRaises(ValueError):
                geometry.summarize(invalid)
        for bad in (b"0", b"+1", b"1_0", b"9223372036854775808"):
            with self.subTest(ns=bad), redirect_stdout(StringIO()), self.assertRaisesRegex(ValueError, "unique"):
                geometry.summarize(raw.replace(b"135375", bad, 1))

    def test_window_coherent_wins_and_zero_reuse_loss(self):
        with patch.object(window, "rebuild") as build, redirect_stdout(StringIO()) as report:
            window.main([])
            build.assert_not_called()
        lines = report.getvalue().replace("( ", "(").splitlines()
        rows = [line.split() for line in lines if line.strip()[0].isdigit()]
        self.assertEqual(len(rows), 12)
        for start in (0, 6):
            self.assertEqual([row[-1] for row in rows[start:start+3]], ["(12)"] * 3)
        self.assertEqual([row[7] for row in rows[1::6]], ["+26.93", "+26.26"])
        self.assertEqual([row[7] for row in rows[3::6]], ["-0.39", "-0.89"])

    def test_window_counters_scene_checksum_and_samples(self):
        reference = window.pinned("run.txt")
        for i, old, new in ((0, "filter_calls=2", "filter_calls=1"), (4, "bypass=10000", "bypass=0"),
                            (5, "stride=4", "stride=8"), (6, "checksum=4", "checksum=5"),
                            (7, "0 ", "1 "), (7, "258.78906", "nan"), (7, "258.78906", "0.00000"),
                            (7, "258.78906", "2_58.78906")):
            changed = reference.copy()
            changed[i] = changed[i].replace(old, new, 1)
            with self.subTest(line=i, replacement=new), redirect_stdout(StringIO()), self.assertRaises(ValueError):
                window.summarize(changed, reference)
        with self.assertRaises(ValueError):
            window.summarize(reference[:-1], reference)

    def test_window_live_timing_uses_the_current_counters(self):
        reference = window.pinned("run.txt")
        current = window.pinned("verify.txt")
        live = [*current[:5], *reference[5:]]
        # Another layout may fill and reuse differently. The query total and the hits may not change.
        live[6] = "native=0 fills=392 reuse=15992 checksum=4178201280"
        with redirect_stdout(StringIO()):
            window.summarize(live, reference, current)
            for i, bad in ((1, reference[1]), (6, live[6].replace("392", "393")),
                           (6, live[6].replace("4178201280", "4178201281")), (6, live[6] + " "),
                           (5, live[5].replace("stride=4", "stride=8"))):
                with self.subTest(line=i, row=bad), self.assertRaises(ValueError):
                    window.summarize([*live[:i], bad, *live[i+1:]], reference, current)
            with self.assertRaises(ValueError):
                window.summarize(live, reference)

    def test_window_untimed_differential(self):
        reference, current = window.pinned("run.txt"), window.pinned("verify.txt")
        self.assertEqual(current[-1], "differential bypass=14101 fill=7969 reuse=42506")
        # Both layouts saw the same probe, scenes, filter calls and hits. Only the window counters differ.
        self.assertEqual([current[0], *current[5:-1]], [reference[0], *reference[5::14]])
        for new, old in zip(current[1:5], reference[1:5]):
            self.assertEqual(new.split()[:3] + new.split()[-2:], old.split()[:3] + old.split()[-2:])
        window.check_differential(current, current)
        for invalid in (current[:-1], [*current[:-1], current[-1].replace("14101", "14100")],
                        reference[:5] + current[5:]):
            with self.assertRaises(ValueError):
                window.check_differential(invalid, current)

    def test_queue_patches_have_valid_unified_hunk_counts(self):
        import re
        qdir = queue.HERE
        for rel in ("lifetime.patch", "stores.patch", "hooks.patch", "plain.patch", "relaxed.patch",
                    "packed/packed.patch", "stripes/stripes.patch"):
            raw_lines = (qdir / rel).read_text(encoding="utf-8").splitlines()
            i = 0
            hunks = 0
            while i < len(raw_lines):
                m = re.match(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", raw_lines[i])
                if not m:
                    i += 1
                    continue
                hunks += 1
                old_c, new_c = int(m.group(2) or 1), int(m.group(4) or 1)
                j = i + 1
                oc = nc = 0
                while j < len(raw_lines) and not raw_lines[j].startswith(("@@ ", "--- ", "+++ ", "diff ")):
                    ch = raw_lines[j][0] if raw_lines[j] else " "
                    if ch == "-":
                        oc += 1
                    elif ch == "+":
                        nc += 1
                    else:
                        oc += 1
                        nc += 1
                    j += 1
                self.assertEqual((oc, nc), (old_c, new_c), f"{rel} hunk at line {i + 1}")
                i = j
            self.assertGreater(hunks, 0, rel)

    def test_queue_trace_relaxes_only_scheduling_counts(self):
        rows = queue.reference()["separate"].splitlines()

        def compare(start, *replacements):
            i, = [k for k, row in enumerate(rows) if row.startswith(start)]
            fields = rows[i].split()
            for at, value in replacements:
                fields[at] = value
            return queue.compare_traces(b"\n".join([*rows[:i], b" ".join(fields), *rows[i+1:]]), b"\n".join(rows))[0]
        self.assertTrue(compare(b"miss 8 ", (2, b"128"), (3, b"896")))
        self.assertTrue(compare(b"miss 8 ", (2, b"1024"), (3, b"0")))
        for queued, inline in ((b"127", b"897"), (b"1024", b"1"), (b"1025", b"-1")):
            self.assertFalse(compare(b"miss 8 ", (2, queued), (3, inline)))
        self.assertFalse(compare(b"miss 8 ", (4, b"1023")))
        self.assertFalse(compare(b"miss 8 ", (5, b"0" * 16)))
        # A hot producer owns one queue of 128 slots, eight producers own 1,024 together.
        self.assertTrue(compare(b"stress 8 hot 1024 ", (4, b"128"), (5, b"8064")))
        self.assertFalse(compare(b"stress 8 even 1024 ", (4, b"1023"), (5, b"7169")))
        self.assertFalse(compare(b"stress 8 even 1024 ", (6, b"127")))
        # One worker has one schedule.
        self.assertFalse(compare(b"stress 1 hot 1024 ", (4, b"1025"), (5, b"7167")))
        self.assertFalse(compare(b"handoff 8 ", (3, b"149")))

    def test_sanitizer_reports_name_the_two_racing_functions(self):
        report = """==1==
WARNING: ThreadSanitizer: data race (pid=1)
  Read of size 8 at 0x1 by thread T1:
    #0 JPH::QueueTest::copy(JPH::PhysicsUpdateContext::Step*, int) <null> (queue_probe:arm64+0x1)
    #1 JPH::PhysicsSystem::JobFindCollisions(JPH::PhysicsUpdateContext::Step*, int) <null> (queue_probe:arm64+0x2)

  Previous write of size 8 at 0x1 by thread T2:
    #0 JPH::PhysicsSystem::JobFindCollisions(JPH::PhysicsUpdateContext::Step*, int)::MyBodyPairCallback::AddHit(JPH::BodyPair const&) <null> (queue_probe:arm64+0x3)

  Location is heap block of size 8 at 0x1 allocated by main thread:
    #0 posix_memalign <null> (libclang_rt.tsan_osx_dynamic.dylib:arm64e+0x4)
"""
        self.assertEqual(queue.races(report), ["copy / AddHit"])
        self.assertEqual(queue.races(report * 2), ["copy / AddHit"] * 2)
        self.assertEqual(queue.races(""), [])

    def test_sanitizer_record_covers_every_build(self):
        rows = [row[5:].split(":", 1) for row in (queue.HERE / "tsan.txt").read_text().splitlines()
                if row.startswith("tsan ")]
        self.assertEqual([name for name, _ in rows], ["shared", "separate", "striped", "shared plain", "separate plain", *(
            store + run + " without hooks" for store in ("shared", "separate") for run in ("", " slot reuse", " plain slot reuse"))])
        for name, result in rows:
            if "plain" in name:
                self.assertRegex(result, r"reports \[[1-9]\d*(, [1-9]\d*)+\], all between AddHit and (copy|JobFindCollisions)$")
            else:
                self.assertTrue(result.endswith("no report"), result)

    def test_queue_memory_orders_and_their_controls(self):
        lines = orders.verify()
        self.assertEqual([line.split()[0] for line in lines], ["orders"] + ["control"] * 4)
        for path in orders.PATCHES:
            patch_text = path.read_text()
            order = orders.read(patch_text)
            self.assertEqual(order, {"free": "acquire", "publish": "release", "observe": "acquire", "claim": "acq_rel"})
            for old, new in (("mReadIdx.load(memory_order_acquire)", "mReadIdx.load(memory_order_relaxed)"),
                             ("mWriteIdx.store(write_idx + 1, memory_order_release)",
                              "mWriteIdx.store(write_idx + 1, memory_order_relaxed)"),
                             ("mWriteIdx.load(memory_order_acquire)", "mWriteIdx.load(memory_order_relaxed)"),
                             ("memory_order_acq_rel, memory_order_acquire", "memory_order_acquire, memory_order_acquire")):
                with self.subTest(patch=path.name, order=old):
                    self.assertEqual(patch_text.count(old), 1)
                    with self.assertRaisesRegex(ValueError, "the wrong pair"):
                        orders.verify([patch_text.replace(old, new)])
            # An access without an explicit order, or in another place, needs a new review.
            with self.assertRaisesRegex(ValueError, "accesses of the patch changed"):
                orders.read(patch_text.replace("mReadIdx.load(memory_order_acquire)", "mReadIdx"))
        # The acquire half of the claim is not needed for the pair itself.
        self.assertEqual(orders.total({**order, "claim": "release"}), orders.total(order))

    def test_new_timing_captures_name_their_sources(self):
        now = timing.digests(timing.SOURCES)
        with redirect_stdout(StringIO()) as out:
            self.assertEqual(timing.unpack(timing.pack([[1]], now), now), [[1]])
            self.assertEqual(out.getvalue(), "")
            with self.assertRaisesRegex(ValueError, "other sources"):
                timing.unpack(timing.pack([[1]], {**now, "../lifetime.patch": "0" * 64}), now)
            timing.unpack((timing.HERE / "capture.json.gz").read_bytes(), now)
        self.assertIn("retired single-write queue", out.getvalue())

    @unittest.skipUnless(shutil.which("clang++"), "needs clang++")
    def test_upright_capsule_box_depth_against_an_oracle(self):
        with tempfile.TemporaryDirectory() as out:
            exe = Path(out) / "analytic"
            subprocess.run(["clang++", "-std=c++17", "-O2", "-Wall", "-Wextra", "-Werror", "-ffp-contract=off",
                            geometry.HERE / "analytic_check.cpp", "-o", exe], check=True)
            done = subprocess.run([exe], capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("all depths minimal", done.stdout)

    def test_every_checker_shares_the_fused_table(self):
        fused.self_test()
        for op in fused.FUSED_ARM64:
            self.assertTrue(fp.scan_symbol("aarch64-apple-darwin", [op + " v0"]), op)
            self.assertTrue(probe.FUSED.match(op) and gjk.FUSED_ARM64.match(op), op)
        asm = ".build_version macos, 14, 0\n\tretq\n"
        for line in [op + " %xmm0" for op in fused.FUSED_X86] + fused.HELPERS:
            self.assertTrue(fp.scan_symbol("x86_64-unknown-linux-gnu", [line]), line)
            with self.assertRaisesRegex(ValueError, "fused|libm"):
                slices.check(slices.BASE, asm + "\t" + line + "\n", False, False)
        for line in fused.HELPERS:
            if line.startswith(("bl", "adrp", "ldr")):
                self.assertTrue(probe.FMA_THUNK.search("  10: \t" + line), line)

    def test_gjk_audit_keeps_its_stock_control(self):
        # Mach-O names carry one more underscore than the Rust symbol.
        stock = "__RNvX_7SegmentNtX_13support_point:\n1000\tfmla.4s v0, v1, v2\n1004\tret\n"
        named = "__RNv_7measure:\n2000\tblr x8\n__RNv_14closest_points:\n2004\tblr x8\n"
        for arm in (0, 1):
            body = "fmul s0, s1, s2\n30{}4\tfcmp s0, s1".format(arm)
            named += f"__RNv_4scanKb{arm}_:\n3000\tret\n__RNv_5MoverKb{arm}_13support_point:\n3000\t{body}\n3008\tret\n"
        named += "__RNv_9memo_scan:\n4000\tret\n"
        for observer in ("u", "R_5Trace"):
            named += f"__RNv_4Memo{observer}E_13support_point:\n5000\tfmul s0, s1, s2\n5004\tfcmp s0, s1\n5008\ttbz w0\n"

        def inspect(asm):
            with patch.object(gjk.subprocess, "check_output", return_value=asm), redirect_stdout(StringIO()):
                gjk.inspect("binary")
        inspect(stock + named)
        for bad, message in ((stock.replace("fmla.4s", "fmul.4s") + named, "lost its fused"),
                             (stock + named.replace("blr x8", "fmadd s0, s1, s2, s3", 1), "fused operation")):
            with self.assertRaisesRegex(ValueError, message):
                inspect(bad)

    def test_f16_folding_lint_denies_by_default(self):
        lint = folding.lint_wgsl_const_f16_fma
        for bad in ("const a = fma(1.5h, 1.0h, 2.0h);", "const a = fma(sqrt(2.0h), 1.0h, 2.0h);",
                    "const a = fma(exp2(2.0h), 1.0h, 2.0h);", "const a: f16 = fma(fract(2.5h), 1.0h, 2.0h);",
                    "const v = vec2h(1.0h, 2.0h); const a = fma(v.x, 1.0h, 2.0h);",
                    "alias h = f16; const a: h = fma(h(1.5), h(1.0), h(2.0));",
                    "alias h = f16; alias v = vec2<h>; const k = v(1, 2); const a = fma(k.y, 1, 2);",
                    "struct S { a: f16 } const s = S(1.5); const a = fma(s.a, 1.0, 2.0);",
                    "override k: f16 = 1.5; fn f() -> f16 { return fma(k, 1.0, 2.0); }",
                    "fn f() -> f16 { let k = 1.5h; return fma(k, 1.0, 2.0); }",
                    "const x = 1.5h; fn f() -> f16 { return fma(x, 1.0, 2.0); } fn g(x: f32) {}"):
            with self.subTest(source=bad):
                self.assertEqual(len(lint(bad)), 1)
        for good in ("fn f(x: f16) -> f16 { return fma(x, 1.0h, 2.0h); }",
                     "fn f(@location(0) p: vec2<f16>) -> f16 { let q = p.x * 2.0h; return fma(q, 1.0h, 2.0h); }",
                     "var<private> v: vec3h; fn f() -> f16 { return fma(v.z, 1.0h, 2.0h); }",
                     "fn g() -> f16 { return 1.0h; } fn f() -> f16 { return fma(g(), 1.0h, 2.0h); }",
                     "const a = fma(sqrt(2.0), 1.0, 2.0);", "/* /* */ const a = fma(1h, 1h, 1h); */"):
            with self.subTest(source=good):
                self.assertEqual(lint(good), [])

    def test_sharp_coverage_and_inherited_limitations(self):
        data = (sharp.HERE / "reference.txt").read_bytes()
        sharp.check_counts(data)
        header, *profiles, total = data.decode("ascii").splitlines()
        rows = [dict(zip(header.split(), line.split())) for line in profiles]
        self.assertEqual([int(row["n"]) for row in rows], [10000] * 10)
        self.assertEqual([(r["case"], r["unresolved"]) for r in rows if r["unresolved"] != "0"],
                         [("remote", "828")])
        sums = [sum(int(row[key]) for row in rows) for key in header.split()[1:]]
        self.assertEqual(total.split(), ["all", *map(str, sums)])
        self.assertEqual(sums[-2:], [9630, 31115])
        for invalid in (data[:-1], data + b"\n", data.replace(b"828", b"827"), data.replace(b"axis", b"free")):
            with self.assertRaisesRegex(SystemExit, "Counts differ"):
                sharp.check_counts(invalid)
        with patch.object(sharp, "REFERENCE", "0" * 64), self.assertRaisesRegex(SystemExit, "SHA-256"):
            sharp.check_counts(data)


if __name__ == "__main__":
    unittest.main()
