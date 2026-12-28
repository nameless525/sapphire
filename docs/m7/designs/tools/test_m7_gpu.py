"""Cross-check interval accounting and wall p95 against occupancy and full sorting."""
from fractions import Fraction
import json
from itertools import product
from pathlib import Path
from random import Random
import struct
import subprocess
import sys
import tempfile
import unittest

if __package__:
    from . import m7_gpu as gpu
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_gpu as gpu


def schedule(**changes):
    return json.dumps(dict(dict(run="r", first=7, period_ns=[5, 2],
                                layouts={"a": ["Skin", "UI", "UI"]}, plan=[[1, "a"]]), **changes))


def frame(**changes):
    return json.dumps(dict(dict(run="r", frame=7, layout="a", bounds=[0, 12],
                                pairs=[[5, 9], [1, 6], None]), **changes))


def profile_intervals(reference):
    """Compare a prior analyze function against the current one on identical input.

    From the repo root with a trusted previous checkout at ../base
    python3 -SB -c 'import runpy; from designs.tools.test_m7_gpu import profile_intervals; print(profile_intervals(runpy.run_path("../base/designs/tools/m7_gpu.py")["analyze"]))'
    """
    import gc
    from statistics import median
    from time import perf_counter

    report = {}
    for name, count, n in (("empty", 0, 16000), ("serial", 48, 4000), ("mixed", 256, 1200)):
        rng = Random(731)
        layout = ["UI", "Fog", "Sky", "Shadow"] * (count // 4)
        s = schedule(run="test", first=0, layouts={"a": layout}, plan=[[n, "a"]])
        rows = []
        for i in range(n):
            width = 2048 + rng.randrange(10)
            if name == "serial":
                pairs = [[j*40, j*40+36] for j in range(count)]
            else:
                pairs = [None if j % 17 == 0 else [0, 0] if j % 23 == 0 else
                         sorted(rng.choices(range(0, width, 16), k=2)) for j in range(count)]
            rows.append(json.dumps(dict(run="test", frame=i, layout="a", bounds=[0, width],
                                        pairs=pairs), separators=(",", ":")))
        expected = reference(s, rows)
        if gpu.analyze(s, rows) != expected:
            raise AssertionError(name)
        samples = [[], []]
        for trial in range(6):
            for index in ((1, 0) if trial % 2 else (0, 1)):
                analyze = (reference, gpu.analyze)[index]
                gc.collect()
                start = perf_counter()
                result = analyze(s, rows)
                samples[index].append(perf_counter() - start)
                if result != expected:
                    raise AssertionError(name)
        report[name] = [median(series) for series in samples]
    return report


def profile_soak(analyze=gpu.analyze, n=432_000):
    """Optional host comparison. Pass another analyzer to profile the same stream.

    python3 -SB -c 'from designs.tools.test_m7_gpu import profile_soak; print(profile_soak())'
    """
    import gc
    from statistics import median
    from time import perf_counter
    import tracemalloc

    if tracemalloc.is_tracing():
        raise RuntimeError("run the soak profile without an active allocation trace")
    s = schedule(first=700, layouts={"a": []}, plan=[[n, "a"]])

    def rows():
        for i in range(n):
            yield '{"run":"r","frame":%d,"layout":"a","bounds":[0,%d],"pairs":[]}' % (
                700 + i, 1000 + (7919 * i) % 100003)

    times = []
    for _ in range(3):
        gc.collect()
        start = perf_counter()
        result = analyze(s, rows())
        times.append(perf_counter() - start)
    gc.collect()
    tracemalloc.start()
    try:
        traced = analyze(s, rows())
        peak = tracemalloc.get_traced_memory()[1]
    finally:
        tracemalloc.stop()
    if traced != result:
        raise AssertionError("inconsistent soak result")
    return dict(median_seconds=median(times), peak_bytes=peak, result=result)


class TimestampTests(unittest.TestCase):
    def test_family_union_uses_activated_frames_and_all_ordinals(self):
        rng = Random(153)
        layouts = {"a": ["UI", "Fog", "UI", "UI"], "b": ["Fog"], "idle": ["Shadow"]}
        plan = [[1, k] for k in "ababaa" * 25]
        rows, unions = [], []
        for i, (_, k) in enumerate(plan, 7):
            pairs = [sorted(rng.choices(range(60), k=2)) for _ in layouts[k]]
            if k == "a":
                ticks = {t for j in (0, 2, 3) for t in range(*pairs[j])}
                unions.append((len(ticks), i))
            if i == 156:
                pairs[1] = None  # Last frame withdraws the whole Fog quantile.
            rows.append(frame(frame=i, layout=k, bounds=[0, 60], pairs=pairs))
        s = schedule(layouts=layouts, plan=plan)
        r = gpu.analyze(s, iter(rows), families=True)
        groups = r.pop("families")
        self.assertEqual(r, gpu.analyze(s, rows))
        ui = groups["UI"]
        self.assertEqual((ui["frames"], ui["instances"], ui["untimed"]), (100, 300, 0))
        self.assertEqual(ui["measured_union_ticks"], sum(n for n, _ in unions))
        self.assertEqual((ui["union_p95_ticks"], ui["union_p95_frame"]), sorted(unions)[94])
        self.assertGreater(ui["gross_ticks"], ui["measured_union_ticks"])
        fog = groups["Fog"]
        self.assertEqual((fog["frames"], fog["untimed"], fog["incomplete_frames"]), (150, 1, 1))
        self.assertIsNone(fog["union_p95_ticks"])
        self.assertIsNone(fog["union_p95_frame"])
        self.assertIsNone(groups["Shadow"]["union_p95_ticks"])
        zero = gpu.analyze(schedule(), [frame(pairs=[None, [0, 0], [1, 1]])], families=True)
        self.assertEqual(zero["families"]["UI"]["union_p95_ticks"], 0)

    def test_order_is_not_coverage(self):
        r = gpu.analyze(schedule(), [frame()])
        # A watermark in graph order would report 4 + 0 instead of 8.
        self.assertEqual((r["solo_ticks"], r["overlap_ticks"], r["uncovered_ticks"]), (7, 1, 4))
        self.assertEqual(r["wall_p95_ns"], [30, 1])
        self.assertEqual(r["qualification"], "unverified")
        passes = r["layouts"]["a"]["passes"]
        self.assertEqual([(p["name"], p["gross_ticks"], p["solo_ticks"], p["untimed"]) for p in passes],
                         [("Skin", 4, 3, 0), ("UI", 5, 4, 0), ("UI", 0, 0, 1)])

    def test_half_open_nesting_and_mixed_layouts(self):
        rows = [frame(pairs=[[0, 12], [2, 6], [6, 10]]),
                frame(frame=8, pairs=[[0, 0], [0, 12], [0, 12]]),
                frame(frame=9, layout="b", bounds=[1, 14], pairs=[])]
        r = gpu.analyze(schedule(layouts={"a": ["A", "B", "C"], "b": []},
                                 plan=[[2, "a"], [1, "b"]]), rows)
        self.assertEqual((r["solo_ticks"], r["overlap_ticks"], r["uncovered_ticks"]), (4, 20, 13))
        self.assertEqual(r["layouts"]["a"]["passes"][0]["zero"], 1)
        self.assertEqual(r["layouts"]["b"], dict(frames=1, passes=[]))
        self.assertEqual((r["wall_p95_frame"], r["wall_p95_ns"]), (9, [65, 2]))

    def test_nearest_rank_does_not_drop_untimed_tail(self):
        rows = [frame(frame=7+i, bounds=[0, t], pairs=[None] * 3)
                for i, t in enumerate(range(20, 0, -1))]
        r = gpu.analyze(schedule(plan=[[20, "a"]]), rows)
        self.assertEqual((r["wall_p95_ticks"], r["wall_p95_frame"]), (19, 8))
        self.assertEqual(r["wall_ticks"], r["uncovered_ticks"])
        self.assertEqual(r["wall_p95_ns"], [95, 2])

    def test_streamed_p95_matches_full_sort(self):
        rng = Random(941)
        for n in (*range(1, 62), 99, 100, 101, 999, 1000, 1001):
            first = 2**64 - n
            plan = [[1, "ab"[i % 2]] for i in range(n)]
            s = schedule(first=first, layouts={"a": [], "b": []}, plan=plan)
            for choices in (1, 4, 2**64 - 2):
                with self.subTest(n=n, choices=choices):
                    widths = [rng.randint(1, choices) for _ in range(n)]
                    rows = (frame(frame=first+i, layout=plan[i][1], bounds=[0, t], pairs=[])
                            for i, t in enumerate(widths))
                    r = gpu.analyze(s, rows)
                    ordered = sorted((t, first+i) for i, t in enumerate(widths))
                    p95, witness = ordered[(95*n - 1) // 100]
                    exact = Fraction(p95 * 5, 2)
                    self.assertEqual((r["wall_p95_ticks"], r["wall_p95_frame"]), (p95, witness))
                    self.assertEqual(r["wall_p95_ns"], [exact.numerator, exact.denominator])
                    self.assertEqual((r["frames"], r["wall_ticks"], r["uncovered_ticks"]),
                                     (n, sum(widths), sum(widths)))
                    self.assertEqual(r["layouts"]["a"]["frames"], (n + 1) // 2)

    def test_validate_whole_plan_before_reading_without_reserving_frames(self):
        def unexpected_read():
            self.fail("read frames before validating the plan")
            yield

        for block in ([1, "unknown"], [True, "a"], [1], [2**64 - 1, "a"]):
            with self.subTest(block=block), self.assertRaises(ValueError):
                gpu.analyze(schedule(plan=[[1, "a"], block]), unexpected_read())

        # The complete uint64 frame range is valid. A short stream must still
        # report the first missing frame without allocating for the claimed run.
        s = schedule(first=0, plan=[[1, "a"], [2**64 - 1, "a"]])
        with self.assertRaisesRegex(ValueError, "missing frame 2$"):
            gpu.analyze(s, [frame(frame=0), frame(frame=1)])

    def test_discrete_oracle(self):
        rng = Random(113)
        base = 2**64 - 64  # preserve low bits even well above binary64 precision
        for _ in range(300):
            pairs = [sorted(rng.choices(range(base, base+40), k=2))
                     if rng.randrange(5) else None for _ in range(3)]
            r = gpu.analyze(schedule(), [frame(bounds=[base, base+40], pairs=pairs)])
            solo, overlaps, gaps = [0] * 3, 0, 0
            for tick in range(base, base+40):
                active = [i for i, p in enumerate(pairs) if p and p[0] <= tick < p[1]]
                if len(active) == 1:
                    solo[active[0]] += 1
                elif active:
                    overlaps += 1
                else:
                    gaps += 1
            self.assertEqual([p["solo_ticks"] for p in r["layouts"]["a"]["passes"]], solo)
            self.assertEqual((r["solo_ticks"], r["overlap_ticks"], r["uncovered_ticks"]),
                             (sum(solo), overlaps, gaps))

    def test_sweep_with_duplicate_ends_and_late_overlaps(self):
        rng = Random(471)
        for n in (1, 2, 12, 64, 256):
            s = schedule(layouts={"a": ["UI"] * n})
            ordered = [[2*i, 2*i+2] for i in range(n)]
            cases = [ordered, ordered[::-1], ordered[:-1] + [[0, 2*n]],
                     [[i, 2*n-i] for i in range(n)], [[i, 2*n] for i in range(n)]]
            cases.extend([None if rng.randrange(9) == 0 else sorted(rng.choices(range(17), k=2))
                          for _ in range(n)] for _ in range(20))
            for pairs in cases:
                end = max(2*n, 16)
                report = gpu.analyze(s, [frame(bounds=[0, end], pairs=pairs)])
                counts = [0] * end
                for pair in pairs:
                    if pair:
                        for tick in range(*pair):
                            counts[tick] += 1
                self.assertEqual(report["uncovered_ticks"], counts.count(0))
                self.assertEqual(report["solo_ticks"], counts.count(1))
                self.assertEqual(report["overlap_ticks"], sum(c >= 2 for c in counts))
                for p, pair in zip(report["layouts"]["a"]["passes"], pairs):
                    a, b = pair or (0, 0)
                    self.assertEqual((p["gross_ticks"], p["solo_ticks"], p["untimed"], p["zero"]),
                                     (b-a, counts[a:b].count(1), pair is None, pair is not None and a == b))

    def test_reject_bad_schedule(self):
        for changes in (dict(first=True), dict(period_ns=[0, 1]), dict(period_ns=[1.0, 2]),
                        dict(period_ns=[1, 0]), dict(period_ns=[1, False]), dict(layouts={}),
                        dict(layouts={"a": [" "]}), dict(run="bad "), dict(plan=[]),
                        dict(plan=[[0, "a"]]), dict(plan=[[1, "x"]]), dict(x=1),
                        dict(first=2**64-1, plan=[[2, "a"]])):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                gpu.analyze(schedule(**changes), [frame()])
        with self.assertRaisesRegex(ValueError, "duplicate"):
            gpu.analyze(schedule().replace('"a": [', '"a": [], "a": ['), [frame()])

    def test_reject_lost_reordered_and_invalid_frames(self):
        for lines in ([], [frame(), frame()], [frame(frame=8)], [frame(run="x")],
                      [frame(layout="x")], [frame(pairs=[])], [frame(x="")],
                      [frame().replace('"frame": 7', '"frame": 7, "frame": 7')]):
            with self.subTest(lines=lines), self.assertRaises(ValueError):
                gpu.analyze(schedule(), lines)
        for pair in ([3, 2], [-1, 0], [0, 13], [0, 2**64-1], [1.0, 2], [True, 3],
                     ["1", 3], [2, 3, 4], [], ["NaN", 3], False):
            with self.subTest(pair=pair), self.assertRaises(ValueError):
                gpu.analyze(schedule(), [frame(pairs=[None, pair, None])])
        for bounds in ([1, 1], [2, 10], [0, 2**64-1], None):
            with self.subTest(bounds=bounds), self.assertRaises(ValueError):
                gpu.analyze(schedule(), [frame(bounds=bounds)])

    def test_invalid_row_cannot_hide_a_tail(self):
        for invalid in (None, False, 0, {}):
            with self.subTest(invalid=invalid):
                with self.assertRaisesRegex(ValueError, "frame 7: expected JSON text"):
                    gpu.analyze(schedule(), [invalid])
                with self.assertRaisesRegex(ValueError, "unexpected frame"):
                    gpu.analyze(schedule(), iter([frame(), invalid, frame()]))

    def test_decoder_preserves_binary_and_malformed_input_handling(self):
        s = schedule(plan=[[2, "a"]])
        rows = [frame(), frame(frame=8)]
        self.assertEqual(gpu.analyze(s.encode(), [rows[0].encode("utf-16"), rows[1]]),
                         gpu.analyze(s, rows))
        for line in ("\ufeff" + rows[1], rows[1] + "{}", rows[1][:-1],
                     rows[1].replace('"frame": 8', '"frame": 8, "frame": 8')):
            with self.subTest(line=line):
                with self.assertRaises(ValueError) as error:
                    json.loads(line, object_pairs_hook=gpu._unique)
                with self.assertRaises(ValueError) as reported:
                    gpu.analyze(s, [rows[0], line])
                self.assertEqual(str(reported.exception), f"frame 8: {error.exception}")

    def test_cli_has_no_partial_output(self):
        with tempfile.TemporaryDirectory() as directory:
            plan, trace = (Path(directory, name) for name in ("plan", "trace"))
            cmd = [sys.executable, "-ISB", gpu.__file__, plan, trace]
            plan.write_text(schedule(), encoding="utf-8")
            trace.write_text(frame() + "\n", encoding="utf-8")
            p = subprocess.run(cmd, capture_output=True, check=True)
            self.assertEqual(json.loads(p.stdout), gpu.analyze(schedule(), [frame()]))
            p = subprocess.run(cmd + ["--resolve-cost", "--families"], capture_output=True, check=True)
            self.assertEqual(json.loads(p.stdout),
                             gpu.analyze(schedule(), [frame()], resolve_cost=True, families=True))
            trace.write_text(frame() + "\n{}\n", encoding="utf-8")
            p = subprocess.run(cmd, capture_output=True)
            self.assertEqual((p.returncode, p.stdout), (2, b""))


class ResolveTests(unittest.TestCase):
    def check_mask(self, mask):
        # Model the actual query buffer and the copy, independently poisoning
        # gaps with valid-looking pairs. Even invalid written words must
        # survive the transfer, so the caller can reject the same frame.
        raw = [struct.pack("<QQ", a, b) for a, b in
               ((0, 0), (5, 1), (7, 2**64-1), (2**63+1, 2**63+3))]
        words = [raw[i] if i < len(raw) else struct.pack("<QQ", i, i+1) for i in range(len(mask))]
        source = b"".join(words)
        old = bytearray(b"\xaa" * (256 * len(mask)))
        expected = {}
        for i, flag in enumerate(mask):
            if flag:
                old[i*256:i*256+16] = words[i]
                expected[i] = struct.unpack_from("<QQ", old, i*256)
        packed = bytearray(b"\xbb" * len(old))
        offsets = {}
        end = 0
        runs = gpu.resolve_runs(mask)
        for first, count, base in runs:
            self.assertEqual(base, (end+255)//256*256)
            end = base + 16 * count
            self.assertGreater(count, 0)
            self.assertLessEqual(end, (max(expected) + 1) * 256)
            self.assertTrue(all(mask[first:first+count]))
            packed[base:end] = source[16*first:16*(first+count)]
            for j in range(count):
                self.assertNotIn(first + j, offsets)
                offsets[first+j] = base + 16*j
        copy = bytes(packed[:end])
        self.assertEqual({i: struct.unpack_from("<QQ", copy, at) for i, at in offsets.items()}, expected)
        self.assertEqual(len(runs), sum(i-1 not in expected for i in expected))

    def test_sparse_masks_and_query_set_boundaries(self):
        for mask in product((False, True), repeat=10):
            self.check_mask(mask)
        for n in (0, 1, 15, 16, 17, 2048):
            self.check_mask([True] * n)
            self.check_mask([i % 2 == 0 for i in range(n)])
        for mask in ([True] * 2049, [0], [None], "", None):
            with self.assertRaises(ValueError):
                gpu.resolve_runs(mask)
        huge = schedule(layouts={"a": ["UI"] * 2049})
        with self.assertRaisesRegex(ValueError, "2048 active"):
            gpu.analyze(huge, [], resolve_cost=True)
        # Ordinary coverage analysis can span multiple query sets.
        self.assertEqual(gpu.analyze(huge, [frame(pairs=[None]*2049)])["frames"], 1)

    def test_cost_includes_alignment_and_one_copy_per_nonempty_frame(self):
        for mask, calls, m6_bytes, packed_bytes in (
                ([True]*48, 1, 12288, 768),
                ([False]+[True]*15+[False]+[True]*31, 2, 12288, 752),
                ([True, False]*24, 24, 12032, 5904),
                ([False]*48, 0, 0, 0)):
            s = schedule(layouts={"a": ["post"]*48}, plan=[[2, "a"]])
            rows = [frame(pairs=[[0, 0] if flag else None for flag in mask]),
                    frame(frame=8, pairs=[None]*48)]
            r = gpu.analyze(s, rows, resolve_cost=True)
            self.assertEqual(r.pop("resolve_cost"), dict(
                copies_each_arm=int(any(mask)), m6_resolves=sum(mask), packed_resolves=calls,
                m6_copy_bytes=m6_bytes, packed_copy_bytes=packed_bytes))
            self.assertEqual(r, gpu.analyze(s, rows))


if __name__ == "__main__":
    unittest.main()
