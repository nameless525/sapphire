"""D12/D17/D39 late fog receivers, schedule and exact budget arithmetic."""
from decimal import Decimal
from itertools import product
from pathlib import Path
import re
import unittest


def backing(schedule, *, available, edge=8, fit=True, view=(2560, 1440), overlaps=False):
    """One qualified full DH grid. Any late read prevents the T0 handoff."""
    if (schedule.count("integrate") != 1 or type(available) is not int or available < 0
            or len(view) != 2 or any(type(n) is not int or n < 1 for n in view)):
        raise ValueError("invalid view or producer")
    writer = schedule.index("integrate")
    readers = [i for i, op in enumerate(schedule) if op.startswith("read ")]
    if not readers or min(readers) <= writer or edge not in (8, 16):
        raise ValueError("invalid fog inputs")
    fits = all((n+1)//2 >= need for n, need in zip(view, (896, 504)))
    if (edge == 8 and fit is True and fits and overlaps is False
            and "focus" in schedule and max(readers) < schedule.index("focus")):
        return "T0", 0
    cost = 896 * 504 * edge
    if available < cost:
        raise ValueError("independent backing required")
    return "separate", cost


def replay(schedule, key):
    """Poison the alias at the first focus write and compare actual readers."""
    image = {}
    observed = []
    for op in schedule:
        if op == "integrate":
            image[key] = b"integrated"
        elif op == "focus":
            image["T0"] = b"focus"
        elif op.startswith("read "):
            observed.append((op, image[key]))
    return observed


class Schedule(unittest.TestCase):
    def test_equal_area_and_live_view_cannot_prove_alias(self):
        graph = ["integrate", "read opaque", "focus"]
        self.assertEqual(backing(graph, available=0, view=(1791, 1007)), ("T0", 0))
        for view in ((1790, 2000), (2000, 1006), (1008, 1792)):
            self.assertEqual(backing(graph, available=3612672, view=view), ("separate", 3612672))
        with self.assertRaises(ValueError):
            backing(graph, available=0, overlaps=True)
        with self.assertRaises(ValueError):
            backing(graph + graph, available=3612672)

    def test_split_after_clean_resolve_moves_last_read(self):
        for water, effects, rain, focus in product((False, True), repeat=4):
            graph = ["integrate", "read opaque"]
            if focus:
                graph.append("focus")
            graph.append("resolve")
            if water:
                graph.append("read displaced water")
            if effects:
                graph.append("read effects")
            if rain:
                graph.append("read rain")
            graph.extend(["meter", "bloom", "grade"])
            key, size = backing(graph, available=3612672)
            direct = replay(graph, "separate")
            self.assertEqual(replay(graph, key), direct)
            late = water or effects or rain
            self.assertEqual(size, 0 if focus and not late else 3612672)
            self.assertEqual(replay(graph, "T0") != direct, bool(focus and late))
            if size:
                with self.assertRaisesRegex(ValueError, "backing"):
                    backing(graph, available=size-1)

    def test_format_fit_and_early_completion(self):
        graph = ["integrate", "read opaque", "read water", "focus", "resolve"]
        self.assertEqual(backing(graph, available=0), ("T0", 0))
        self.assertEqual(backing(graph, available=3612672, fit=False), ("separate", 3612672))
        self.assertEqual(backing(graph, available=7225344, edge=16), ("separate", 7225344))
        with self.assertRaises(ValueError):
            backing(graph[::-1], available=7225344)
        # Use the D15 DH three-slot dual-view profile with two simultaneous
        # independent last-reader overlaps. One tight atlas fits. Two fail.
        base = 9*1024**2 + 94*1024 + 3*(128*72*48*5)
        self.assertEqual(base, 16168960)
        self.assertLessEqual(base + 3612672, 20*1024**2)
        self.assertGreater(base + 2*3612672, 20*1024**2)

    def test_frame_endpoints_are_bookkeeping_only(self):
        folder = Path(__file__).resolve().parents[1]/"subsystems"
        doc = next(folder.glob("*/m7-d39-*.md")).read_text(encoding="utf8")
        table = doc.split("### 9.1 ", 1)[1].split("### 9.2 ", 1)[0]
        rows = [line.split("|")[2:6] for line in table.splitlines() if line.startswith("| ")][1:]
        self.assertEqual(len(rows), 16)
        for tier, entries in enumerate(zip(*rows)):
            endpoints = [list(map(Decimal, re.findall(r"\d+\.\d+", cell))) for cell in entries]
            core, increments = endpoints[0], endpoints[1:12]
            subtotal, standard, all_in, ultra = endpoints[12:]
            self.assertTrue(all(len(x) == 2 and x[1] >= x[0] for x in [core]+increments))
            self.assertEqual(subtotal, list(map(sum, zip(*increments))))
            self.assertEqual(standard, [x+y for x, y in zip(core, subtotal)])
            self.assertEqual(all_in, [standard[1]+Decimal(("0.396", "0.472", "0.360", "0.450")[tier])])
            if tier == 0:
                # D39 §9.1 HI9 DH-Ultra (2x2 RC + MDF Spatial Hash: +0.190 ms -> 3.9944 ms <= 4.5 ms,
                # +0.5056 ms margin without displacement credit; legacy RQ controls 4.4084 / 4.5244 ms).
                self.assertEqual(ultra, [all_in[0] + Decimal(x) for x in ("0.190", "0.604", "0.720")])
                self.assertEqual(ultra[0], Decimal("3.9944"))
                self.assertLessEqual(ultra[0], Decimal("4.5"))
                self.assertEqual(Decimal("4.5") - ultra[0], Decimal("0.5056"))
                self.assertGreater(ultra[2], Decimal("4.5"))


    def test_canonical_64x36x33_eliminates_t0_alias_conflict(self):
        # Canonical FM-04 BI5 uses a dedicated 64x36x33 RGBA16F volume (608,256 B = 594.0 KiB),
        # never aliasing AN4b T0, so late post-focus readers (displaced water, effects, rain)
        # always read intact fog while saving 83.16% vs the retired 3,612,672 B separate DH fallback.
        canonical_bytes = 64 * 36 * 33 * 8
        self.assertEqual(canonical_bytes, 608_256)
        self.assertEqual(canonical_bytes, 594 * 1024)
        graph = ["integrate", "read opaque", "focus", "resolve",
                 "read displaced water", "read effects", "read rain", "meter", "bloom", "grade"]
        # Dedicated 594.0 KiB volume stays clean across focus; retired T0 alias would corrupt late reads.
        dedicated = replay(graph, "fog_64x36x33")
        self.assertEqual(dedicated, [
            ("read opaque", b"integrated"),
            ("read displaced water", b"integrated"),
            ("read effects", b"integrated"),
            ("read rain", b"integrated"),
        ])
        self.assertNotEqual(replay(graph, "T0"), dedicated)
        # Two simultaneous canonical views (1.160 MiB) fit comfortably inside the 20 MiB DH budget
        # alongside BI4 (5.250 MiB), BI1b (1.200 MiB), and BI3 (2.550 MiB).
        self.assertLessEqual(2 * canonical_bytes, 1_220_000)
        self.assertLess(canonical_bytes, 3_612_672 // 5)


if __name__ == "__main__":
    unittest.main()
