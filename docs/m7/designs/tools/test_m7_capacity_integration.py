"""Check M7 capacity decisions where separately valid plans share a hard limit."""

from decimal import Decimal
from pathlib import Path
import re
import unittest

if __package__:
    from .test_m7_memory import CAPACITY, KIB, MIB, PAGE, bloom_returns, numbers, pages, subsystem, table
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_memory import CAPACITY, KIB, MIB, PAGE, bloom_returns, numbers, pages, subsystem, table


class CapacityIntegrationTests(unittest.TestCase):
    def check_bytes(self, size, document=CAPACITY):
        self.assertTrue(f"{size:,} B" in document, f"Missing ledger amount {size:,} B")

    def test_receipts_and_phase_overlay(self):
        """Cross-tick owners cannot reuse a lane even when no tick is currently due."""
        scratch = table(CAPACITY, "ML SimScratch partition")
        amounts = {}
        receipt_key = None
        for name, kib, count, _ in scratch:
            kib_parts = [int(n) for n in numbers(kib)]
            page_parts = [int(n) for n in numbers(count)]
            self.assertEqual(len(kib_parts), len(page_parts))
            for k, p in zip(kib_parts, page_parts):
                self.assertEqual(k * KIB, p * PAGE)
            amounts[name] = sum(page_parts) * PAGE
            if name.startswith("Receipt ring"):
                receipt_key = name
                # ColumnarReceiptRingV2: 96 KiB (6p active) + 96 KiB (6p free reserve) = 192 KiB (12p = 8 * slot).
                self.assertEqual(kib_parts, [96, 96])
                self.assertEqual(page_parts, [6, 6])
        self.assertIsNotNone(receipt_key)
        self.assertEqual(sum(amounts.values()), 96 * PAGE)

        cue_page = 32 + 192 * (16 + 16 + 40)
        slot = 10_240 + cue_page + 480
        self.check_bytes(cue_page, CAPACITY)
        self.check_bytes(slot, CAPACITY)
        # ColumnarReceiptRing uses 33 KiB MC (3p active) + 9p reclaimed reserve inside legacy 12p = 8 * slot.
        self.assertEqual(amounts[receipt_key], 8 * slot)
        for document in (CAPACITY, subsystem(21)):
            self.assertIn("ColumnarReceiptRing", document)
            self.assertIn("33 KiB", document)
            self.assertIn("98 KiB", document)
        self.assertEqual(amounts["WS2 continuation"],
                         2 * 56 * KIB + 16384 * 4 + 16384 // 8 + 256 * 96 + 6 * KIB)
        self.assertIn(f"{amounts['WS2 continuation'] // KIB} KiB", subsystem(24))
        # Measured ARM64 sizeof for the table and last-result control.
        table_bytes, last_bytes = 12_480, 176
        stride = (table_bytes + 127) // 128 * 128
        last_stride = (last_bytes + 127) // 128 * 128
        self.check_bytes(table_bytes)
        self.check_bytes(4 * stride)
        self.assertEqual(4 * (stride - last_stride), 3 * PAGE)
        self.assertEqual(38_272 + 4 * last_stride + 9_856, 3 * PAGE)
        front = 24 + 3 * 4 + 4 + 4 * 6
        tail = 8 * 6 * 2 + 4 * 6 + 8
        self.assertEqual((front, tail), (64, 128))
        for count, reserved in ((64, 1), (256, 3)):
            self.assertEqual((count * (front + tail) + PAGE - 1) // PAGE, reserved)
            self.assertEqual(count * 256 // PAGE, reserved + count // 256)
        self.check_bytes(stride)
        self.check_bytes(amounts["Dispatch and jobs"] - 38_272 - 4 * stride)
        self.assertGreater(256 * (160 + 12 + 2 * 64 + 2 * 8), 64 * KIB)
        self.assertEqual(amounts["Phase overlay"], 4 * (64 + 128) * KIB)
        for intents in (8, 64):
            self.check_bytes(10_240 - intents * (32 + 40) - 16 * 32)
        self.check_bytes(256 * 32 - (10_240 - 64 * 72 - 16 * 32))

    def test_presentation_sharing(self):
        # The contact solver's room for one group and two ghosts and its caller's lists, as measured, and of the persistent
        # prefix what it keeps.
        four, six = 167_660 + 27_520, 210_148 + 28_352
        regions = ((304, 34_560, six), (288, 25_216, six), (240, 20_224, four), (232, 16_128, four))
        left = [region * KIB - (prefix - 9_728) - room for region, prefix, room in regions]
        self.assertEqual(left, [47_964, 40_924, 40_084, 35_988])
        self.assertIn("`47,964 / 40,924 / 40,084 / 35,988 B`", CAPACITY)
        for size in (167_660, 210_148):
            self.check_bytes(size)
        tail = left[-1]
        one_batch = 512 * 32
        # Scenes keep nothing here: a timeline is the stage's.
        lease = one_batch + 2 * 2048
        rest = [free - lease for free in left]
        # Creature IK and the like have no sizes yet.
        self.assertGreater(min(rest), 10_000)
        self.check_bytes(lease)
        self.assertIn("`" + " / ".join(f"{size:,}" for size in rest) + " B`", CAPACITY)
        for size in (tail, tail - lease):
            self.check_bytes(size)
        self.assertGreater(4 * one_batch, tail)
        self.check_bytes(4 * one_batch - tail)
        # What deciding the ticks takes doesn't fit beside those, so the persistent region has it, with what the groups keep.
        solve_of_six = six
        deciding, six, four = 87_552, 157_696, 156_160
        self.assertGreater(deciding, rest[-1])
        paid = [deciding + scenes * keeps for scenes, keeps in ((4, six), (2, six), (2, four), (1, four))]
        self.assertIn("`" + " / ".join(f"{size:,}" for size in paid) + " B`", CAPACITY)
        # Room to solve two groups at once.
        self.check_bytes(solve_of_six + deciding)

    def test_group_contact_arrays(self):
        # Array capacity is determined by the largest contact record, not its mean.
        trials = table(subsystem(7), "Base arrays (B)")
        self.assertEqual(len(trials), 3)
        for name, *cells in trials:
            c, q, n, base, limit = (int(numbers(value)[0]) for value in cells)
            self.assertEqual(c * (504 + 4) + q * 8 + n * 11824, base)
            self.assertLess(base, limit * KIB)
            self.check_bytes(base)
            if name == "Group":
                # Soft props and islands. The large-island splitter is off, and would take 16 more.
                projected = base + (120 + 40) * KIB
                self.assertLess(projected, limit * KIB)
                for doc in (CAPACITY, subsystem(7)):
                    for size in (projected, limit * KIB - projected):
                        self.check_bytes(size, doc)

        # The pair cache is persistent, distinct from the in-flight queue.
        def cache(contacts, pairs):
            buckets = sum(1 << (n - 1).bit_length() for n in (contacts, pairs))
            return 2 * (164 * contacts + 40 * pairs + 4 * buckets)

        first = cache(1024, 1024)
        self.check_bytes(first)
        self.check_bytes(cache(1024, 8192) - first)
        # Tap keeps each point for both collision steps including child indices.
        group = cache(512, 512)
        tap = 2 * 512 * 4 * (2 * 12 + 4 + 2 * 2)
        for doc in (subsystem(7), CAPACITY):
            for size in (group, tap, group + tap):
                self.check_bytes(size, doc)

        # MH: persistent stores depend on P. The Update queue uses Q.
        steady = [64 * 512 * 160, (388 * MIB + 99) // 100, (8517 * KIB + 9) // 10,
                  12 * KIB, 239296, group + tap, cache(128, 128)]
        fixed = sum(pages(size) for size in steady) * PAGE
        self.assertLess(fixed + pages(first) * PAGE, 12 * MIB)
        excess = fixed + pages(cache(4096, 4096)) * PAGE - 12 * MIB
        self.assertGreater(excess, 0)
        self.check_bytes(excess)
        update = 4096 * (504 + 4 + 8) + 11824
        self.check_bytes(update)
        self.check_bytes(update + (192 + 96 + 208 + 32) * KIB - 5 * MIB // 2)

    def test_tissue_retirement_and_publication_overlap(self):
        def slot(n):
            return (n + 255) // 256 * 256

        # Unsplit baseline kept in CAPACITY (§6.4) as a historical comparison. Admission uses the D9 split slab total below:
        hero = slot(36_000 + 16 * KIB)
        snapshot = slot(512 * 72 + 1088 + 7200 * 12 + 21_632 + 128 + 30 * 2)
        self.assertIn(f"{hero:,}", CAPACITY)
        self.assertIn(f"{snapshot:,}", CAPACITY)
        live = 3 * (6 * hero + snapshot) + 2 * 2816
        # Strict < 1.6 MiB, charging whole bytes.
        limit = (8 * MIB - 1) // 5
        headroom = limit - live
        self.assertGreater(headroom, 0)
        # The fourth snapshot borrows one of three incidence arrays after C09.
        counters = 3 * slot(3600 * 4)
        working = snapshot + slot(3600 * 16) + slot(7200 * 4) + slot(30 * 32 + 64)
        remaining = headroom - working - counters
        self.assertGreater(remaining, 0)
        self.assertLess(remaining, slot(3600 * 4))
        for value in (live, live + working + counters):
            self.check_bytes(value, CAPACITY)
        self.assertIn("TetRestStatic", CAPACITY)
        self.assertIn("TetPressure", CAPACITY)
        self.assertIn("+593 KiB", CAPACITY)
        # Canonical FM-03 aligned-SoA 16 B TetRestStatic / 2 B TetPressure split in D9 & D4:
        imm_hero = slot(600 * 12 + 1200 * 16 + 16 * KIB)
        mut_hero = slot(600 * 16) + slot(1200 * 2 + 5 * 2)
        self.assertEqual((imm_hero, mut_hero), (43_008, 12_288))
        for value in (imm_hero, 12 * imm_hero, mut_hero, 24 * mut_hero, 3 * 60_800, 2 * 2_816, 3 * 4_864):
            self.check_bytes(value, subsystem(9))
        for doc in (subsystem(9), subsystem(4)):
            self.assertIn("1,163,392–1,212,544 B", doc)
            self.check_bytes(limit, doc)
        self.assertLess(1_212_544, limit)
        self.assertGreaterEqual(limit - 1_212_544, 465_000)

    def test_contact_schedule(self):
        solve, pose, *tail = table(subsystem(1), "Stage / Component")
        ceilings = sum(sum(numbers(row[1])) for row in tail)
        self.assertEqual(ceilings, 92)
        cold = numbers(solve[2].split("cold", 1)[1].split("µs", 1)[0])
        # A scene's own work isn't measured. The walls still hold what a separate scene document would have cost.
        self.assertIn("not measured yet", pose[1])
        document = numbers(re.search(r"(\S+ µs) inside the walls above", pose[2]).group(1))
        for solver in (numbers(solve[1]), cold):
            self.assertEqual(len(solver), 2)
            serial = [ceilings + a + b for a, b in zip(document, solver)]
            self.assertIn("–".join(f"{v:.2f}" for v in serial), CAPACITY)
            self.assertLess(max(serial), 320)

    def test_physical_shadow_atlases(self):
        """Count full physical tiles, including the short bottom row on MH."""
        for tier, static, dynamic, cascades, edge, occupied, extras, cap in table(
                subsystem(14), "Cascade pages"):
            with self.subTest(tier=tier):
                edge = int(edge)
                def tiles(shape):
                    w, h = map(int, shape.split("×"))
                    return (w // edge) * (h // edge), pages(w * h * 2)

                stable, stable_pages = tiles(static)
                moving, moving_pages = tiles(dynamic)
                used = sum((int(x) // edge)**2 for x in cascades.split("/"))
                self.assertEqual(used, int(occupied))
                self.assertLessEqual(used, stable)
                leases = sum(int(item) for item in extras.split() if item.isdecimal())
                self.assertLessEqual(used + leases, moving)
                self.assertLessEqual((stable_pages + moving_pages) * PAGE, Decimal(cap) * MIB)
                if tier.startswith("ML"):
                    spare = Decimal(cap) * MIB - (stable_pages + moving_pages) * PAGE
                    line, = (s for s in CAPACITY.splitlines() if "704²" in s and "atlases" in s)
                    self.assertIn(f"{stable_pages + moving_pages} pages", line.replace("`", ""))
                    self.assertIn(f"{spare // KIB} KiB", line)

    def test_combined_pressure_and_probe_fallback(self):
        crossing = table(CAPACITY, "ML Unified Crossing Row")
        backed = int(numbers(crossing[6][1])[0])
        gross = backed + 10 * MIB + 1280 * 590 * 4 + 4 * KIB
        limit = 1536 * MIB
        self.assertLess(gross, limit)
        production = gross + (603 - 385) * MIB
        self.assertGreater(production, 17 * 1638 * MIB // 20)
        self.assertLess(production, limit)
        self.check_bytes(production)
        combined = production + (600 - 400) * MIB
        self.assertLess(combined, 1638 * MIB)
        self.assertGreater(combined, limit)
        for amount in (gross, combined, combined - limit, limit - gross + (400 + 385) * MIB):
            self.check_bytes(amount)
        # A fitting process peak can still fail the independent HI0 local cap (715,264 B).
        hi0_cap = 715_264
        rows = table(subsystem(39), "ML Exact Bytes")
        total = sum(int(numbers(row[1])[0]) for row in rows[:-1])
        self.assertEqual(total, int(numbers(rows[-1][1])[0]))
        non_pool = total - 5632
        self.assertEqual(non_pool, 657_920)
        self.assertLessEqual(non_pool, hi0_cap)
        self.check_bytes(hi0_cap + 4 * KIB)
        # Hardened RF1 v2.1 ML 128x128 octahedral RGB9E5 texture, four 64x64 quadrants: 6 M5 pages = 96 KiB. All six 32x32
        # Rgba16Float faces (48 KiB) wait for one pack into 512x8 R32Uint (16 KiB); 4 KiB stage the copies.
        probes = 4 * 6 * 4 * sum((1 << level)**2 for level in range(6))
        self.check_bytes(probes, subsystem(39))
        texels = 4 * sum((64 >> mip)**2 for mip in range(5)) * 4
        self.assertEqual(texels, 87_296)
        self.assertEqual(pages(texels), 6)
        capture, pack = 6 * 32 * 32 * 8, 512 * 8 * 4
        # Mip 0 is eight 64x8 strips. Mips 1 to 4 follow in a second pass, side by side.
        self.assertEqual(64 * 64 * 4, pack)
        self.assertLessEqual(4 * 32 + 2 * 16 + 8 + 4, 512)
        oct_rf1_bank = 6 * PAGE + capture + pack + 4 * KIB
        probe_row, = (r for r in rows if "RF1" in r[0])
        self.assertEqual(int(numbers(probe_row[1])[0]), oct_rf1_bank)
        # Hardened M5 backing in measured pages: two 16x8x32 GI planes, the probe texture, the six-layer
        # capture (64 KiB allocated), the pack target, HI5 heights, HI5/HI7 color and the 256x8x32 snow.
        texture_pages = 2 * pages(16 * 8 * 32 * 4) + 6 + 4 + pages(pack) + pages(128 * 8 * 32 * 2)
        texture_pages += pages(5 * 32 * 32 * 16) + pages(256 * 8 * 32)
        self.assertEqual(texture_pages, 26)
        # Add the 3-page swarm bank, 3 host pages (40,448 B) and 10 device pages (161,280 B).
        hardened = (texture_pages + 3 + 3 + 10) * PAGE
        self.assertEqual(hardened, 688_128)
        # A backed capture depth target takes one more page and still fits. Two more pages do not.
        self.assertLessEqual(hardened + PAGE, hi0_cap)
        self.assertGreater(hardened + 2 * PAGE, hi0_cap)
        optimization = (Path(__file__).resolve().parents[1] / "m7-optimization.md").read_text().replace("`", "")
        for doc in (CAPACITY, subsystem(39), optimization):
            for n in (total, non_pool, hardened):
                self.check_bytes(n, doc)
        for doc in (CAPACITY, subsystem(39)):
            for n in (hi0_cap - non_pool, hi0_cap - hardened):
                self.check_bytes(n, doc)
        self.check_bytes(hardened, subsystem(38))

        # Historical 43-page legacy M5 control: physical layout pays per texture even for tiny probe targets.
        # GI1 v4 mobile planes are 16x8x32 = 16,384 B (1 M5 page each). A 64x16x4 plane takes 2 pages, a 16x16x16 plane 3.
        gi_plane = 16 * 8 * 32 * 4
        textures = [24 * KIB] * 2 + [gi_plane] * 2 + [probes]
        textures += [32 * 32 * stride for stride in (8, 2, 4)]
        textures += [128 * 128 * 2] * 2
        textures += [4 * 16 * (32**2 + 16**2), 256**2]
        tex_pages = sum(pages(n) for n in textures)
        host_pages = pages((24 + 16 + 4) * KIB + 3584)
        request = (36 + 24 + 80 + 1 + 2 + 8 + 4 + 2) * KIB + 2 * 256
        self.assertEqual(request, 161_280)
        self.check_bytes(request, subsystem(39))
        # Vertex usage adds a byte before the backend rounds to four bytes.
        device_pages = pages(request + 4)
        self.assertEqual(pages(160 * KIB + 4), 11)
        self.assertEqual((tex_pages, host_pages, device_pages), (30, 3, 10))
        packed = (tex_pages + host_pages + device_pages) * PAGE
        self.assertLessEqual(packed, hi0_cap)
        self.assertGreater(packed + PAGE, hi0_cap)
        for n in (packed, hi0_cap - packed):
            for doc in (CAPACITY, subsystem(39)):
                self.check_bytes(n, doc)
        self.check_bytes(gross - (hi0_cap - packed) - 4 * KIB)
        # Even the packed option must pay transfer pitch on each dirty row.
        self.check_bytes(2 * 12 * 256)
        linear = packed - 2 * pages(gi_plane) * PAGE + 2 * 192 * 256
        self.check_bytes(linear - hi0_cap)

    def test_ml_layouts_in_the_documents(self):
        """The shapes and page counts that carry the 42-page set, read from the text and not only its byte sums."""
        doc = subsystem(39)
        shape = lambda cell: tuple(int(n) for n in cell.split("×"))
        layouts = {row[0].split(" (")[0]: row for row in table(doc, "Physical size per plane")}
        native = layouts["Mobile native"]
        self.assertEqual(shape(native[1]), (16, 8, 32))
        plane = 4 * 16 * 8 * 32
        self.assertEqual(int(numbers(native[3])[0]) * KIB, 2 * pages(plane) * PAGE)
        rows = table(doc, "ML Exact Bytes")
        gi, = (r for r in rows if "GI1 v4" in r[0])
        self.assertIn("(16×8×32 planes, 32 KiB)", gi[0])
        rf1, = (r for r in rows if "RF1" in r[0])
        self.assertIn("128×128 Octahedral RGB9E5 (four 64² quadrants)", rf1[0])
        snow, = (r for r in rows if "Snow" in r[0])
        self.assertIn(f"{pages(256 * 8 * 32)} M5 pages (256×8×32", snow[3])

        # The total row, the texture sum and the gate give the same set.
        plain = doc.replace("`", "").replace("*", "")
        parts = re.search(r"Sum = ([\d +]+) = (\d+) hardened M5 texture pages", plain)
        textures = sum(int(n) for n in parts[1].split("+"))
        self.assertEqual((textures, int(parts[2])), (26, 26))
        total = textures + 3 + 3 + 10
        self.assertIn(f"physical {total} M5 pages = {total * PAGE:,} B [{textures}p tex + 3p", rows[-1][3])
        for place in (f"the hardened layout takes {total} pages", f"Texture model ({textures} hardened M5 texture pages",
                      f"= {total}p hardened total", f"outside-Pool-5 ML backing is {total} pages"):
            self.assertIn(place, plain)
        for text in (CAPACITY, subsystem(38)):
            self.assertRegex(text.replace("`", "").replace("*", ""), rf"\b{total}p\b")

        # The payloads in those pages exceed the table by the RF1 reserve and the two GI view uniforms.
        texels = 2 * plane + 6 * PAGE + 48 * KIB + 16 * KIB + 64 * KIB + 80 * KIB + 64 * KIB
        host = (16 + 16 + 4) * KIB + 3584
        outside = int(numbers(rows[-1][1])[0]) - 5632
        self.assertEqual(texels + 48 * KIB + host + 161_280, outside + 2 * KIB + 2 * 256)
        self.assertIn("without the 2,048 B RF1 reserve and the 512 B of GI view uniforms", rows[-1][3])

        # The tiled sensitivity costs one page in either set.
        cap = 715_264
        routing, = (s for s in CAPACITY.replace("`", "").splitlines() if s.startswith("- **GI routing"))
        self.assertLessEqual((total + 1) * PAGE, cap)
        self.assertGreater(44 * PAGE, cap)
        self.assertIn(f"takes {total + 1} pages ({(total + 1) * PAGE:,} B) and still fits with "
                      f"{cap - (total + 1) * PAGE:,} B left", routing)
        self.assertIn(f"legacy control then takes 44 pages ({44 * PAGE:,} B) and exceeds the gate", routing)

    def test_gi_row_shift_control(self):
        """One X step of a cascade dirties one row for each (y, z), one Z step one row for each y."""
        acceptance = (Path(__file__).resolve().parents[1] / "m7-acceptance.md").read_text(encoding="utf-8")
        scenario, = (s for s in acceptance.splitlines() if s.startswith("| S80 |"))
        budget, = (s for s in CAPACITY.splitlines() if s.startswith("- **`GI1`.**"))
        control, = (s for s in subsystem(39).splitlines() if "*Row control.*" in s)
        scenario, budget, control = (s.replace("`", "") for s in (scenario, budget, control))
        words = {6: "six", 8: "eight"}
        result = []
        for height, depth in ((8, 16), (6, 16)):
            x_rows = height * depth
            frames = -(-x_rows // 12)
            result.append((x_rows, height, frames, frames * 150 // 30))
            self.assertGreater(result[-1][-1], 16 * 4 // 2)
        (x, z, frames, metres), (old_x, old_z, old_frames, old_metres) = result
        self.assertEqual(result, [(128, 8, 11, 55), (96, 6, 8, 40)])
        self.assertIn(f"{x} X rows versus {words[z]} Z rows", scenario)
        self.assertIn(f"{x} rows versus {words[z]} for Z on 16×8×16", control)
        self.assertIn(f"needs {x} rows, so at least {frames} frames ({old_x} rows", budget)
        self.assertIn(f"that is {metres} m ({old_metres} m on the legacy grid)", budget)
        for text in (scenario, control):
            self.assertRegex(text, rf"{frames} (exclusive )?frames, which is {metres} m")
            self.assertIn(f"has {old_x} versus {words[old_z]} rows and takes {words[old_frames]} frames, "
                          f"or {old_metres} m", text)

    def test_portal_atlas_backing(self):
        extents = [(1280, 720), (960, 540), (800, 370), (640, 295)]
        depth = [pages(w * h * 4) for w, h in extents]
        self.assertEqual(depth, [225, 127, 73, 47])
        for doc in (CAPACITY, subsystem(12)):
            self.assertIn(" / ".join(map(str, depth)), doc)
        payload = 640 * 295 * 4
        plane = depth[-1] * PAGE
        for doc in (CAPACITY, subsystem(12), subsystem(28)):
            self.check_bytes(payload, doc)
            self.check_bytes(plane, doc)
        self.check_bytes(depth[2] * PAGE)
        self.check_bytes(pages(2 * payload) * PAGE)
        # One compatible M0 color is shared, while the depth lifetimes vary.
        for count in (2, 8):
            for depths in (1, count):
                color = pages(2 * payload) * PAGE
                self.check_bytes((count - 1) * color + depths * plane)

    def test_mh_crossing(self):
        selected = table(CAPACITY, "Selected pools (MiB)")
        mh = {row[0].split()[0]: numbers(row[3]) for row in selected}
        # Gross sources/outputs in row order, independent scratch and named arenas.
        gross = sum(numbers(r[3])[0] for r in selected if r[0].startswith("Deformable"))
        pools = (gross + sum(mh["Simulation"]) + mh["Persistent"][0] + mh["AI"][0]
                 + mh["Combined"][0] + mh["WL"][0] + mh["BI"][0] + mh["VX"][1])
        increments = [
            (600 + 603 + 64) * MIB,
            pools * MIB,
            (2 * MIB + MIB // 2 + (43 + 6 + 48 + 23) * PAGE),
            6 * MIB + 5 * MIB // 2,
            (54 + 12) * MIB,
        ]
        limit = 2867 * MIB
        comfort = 17 * limit // 20
        self.check_bytes(limit)
        self.check_bytes(comfort)
        rows = table(CAPACITY, "MH simultaneous charges")
        self.assertEqual(len(rows), len(increments))
        total = 0
        for row, charge in zip(rows, increments):
            total += charge
            self.assertEqual([numbers(s)[0] for s in row[1:]],
                             [charge, total, comfort - total, limit - total], row[0])

    def test_mobile_source_and_output_ownership(self):
        # Two independent incoming sets. Only D through G share the core base.
        a = b = 24_000 + 18_400 + 5600
        c = 24_576 + 23_424
        d_to_g = 18_400 + 4 * 29_600
        unique = a + b + c + d_to_g + 2 * 48_000
        self.check_bytes(16 * unique)
        wings = 2 * 24_000 + 24_576
        self.check_bytes(4 * wings)
        adv = table(CAPACITY, "ML local pool check")[0]
        usable = numbers(adv[1])[0]
        source_peak = max(numbers(adv[-1]))
        self.assertLess(source_peak, usable)
        self.assertGreater(source_peak + 16 * wings, usable)
        self.check_bytes(source_peak + 16 * wings - usable)
        # Price the MH case on both sides of the deformation boundary.
        count = (4 + 2) * 48_000 + 56 * 8000
        for record, capacity in ((24 + 8 + 4, 32 * MIB), (18, 16 * MIB)):
            for doc in (subsystem(4), CAPACITY):
                self.check_bytes(count * record, doc)
                self.check_bytes(capacity - count * record, doc)
                self.check_bytes(count * 8, doc)

    def test_desktop_source_sharing(self):
        independent = 8 * 120_000 + 53 * 23_424 + 23_528
        shared = independent - (53 - 8) * 23_424
        source_room = 54 * MIB - 36 * shared
        self.assertGreater(36 * independent, 54 * MIB)
        self.assertGreater(source_room, 8 * 120_000 * 8)
        for size in (18 * independent, 46 * MIB - 18 * independent,
                     36 * independent - 54 * MIB, 36 * shared, 8 * shared,
                     source_room, source_room - 8 * 120_000 * 8):
            self.check_bytes(size)

    def test_bootstrap_policy_and_tick_one(self):
        # Two live banks share action masks. The complete route index is external.
        topology_keys = round(4096 * (Decimal("27.2") + Decimal("27.5")) * 2)
        self.assertGreater(topology_keys, 256 * KIB)
        self.check_bytes(topology_keys)
        for archetypes in (8, 32):
            policy = 2 * (3200 + archetypes * 384) + archetypes * 16 * 4
            self.check_bytes(policy, subsystem(21))
            self.assertIn(f"{policy:,}", CAPACITY)
        self.assertIn("40.25 KiB", CAPACITY)
        self.assertIn("< 192 KiB", CAPACITY)
        # Pool 3 = 109p ML (1,778,560 B), Pool 5 = 43p ML (688.0 KiB) / 348p DA (5,568.0 KiB) / 484p UltraCarve (7,744.0 KiB).
        self.assertEqual(pages(1_778_560), 109)
        self.check_bytes(1_778_560)
        self.assertIn("109/122", CAPACITY)
        for kib, pg in ((688, 43), (5568, 348), (7744, 484)):
            self.assertEqual(kib * KIB, pg * PAGE)
            self.assertIn(f"{kib:,}.0", CAPACITY)
            self.assertIn(f"{kib * KIB:,}", CAPACITY)
        named_pages = 352 + 96 + 109 + 43 + 23
        self.assertEqual(named_pages, 623)
        self.assertGreater(named_pages, 551)
        self.check_bytes(named_pages * PAGE)

    def test_optical_mip_rounding(self):
        rows = table(CAPACITY, "Logical optical payload")
        line, = (s for s in CAPACITY.splitlines() if s.startswith("**Odd mip dimensions."))

        def payload(width, height, bias):
            total = 0
            for _ in range(4):
                total += width * height * 4
                width, height = (width + bias) // 2, (height + bias) // 2
            return total

        extents = [(1280, 720), (960, 540), (800, 370), (640, 295)]
        for bias in (0, 1):
            amounts = [payload(w, h, bias) for w, h in extents]
            self.assertIn(" / ".join(f"{n:,}" for n in amounts[:3]) + " B", line)
            self.check_bytes(amounts[-1], line)
        for i, (w, h) in enumerate(extents, 1):
            soft, bloom = w * h * 5, payload(w, h, 1) * (2 if i == 4 else 1)
            back = bloom_returns(2 * w, 2 * h, i == 4)
            self.assertEqual([Decimal(row[i]) for row in rows],
                             [round(Decimal(n) / MIB, 3) for n in (soft, bloom, back, soft + bloom + back)])
        staging = [((n * 4 + 255) // 256) * 256 * n * n // KIB for n in (16, 32)]
        for doc in (line, subsystem(12)):
            self.assertIn(" / ".join(map(str, staging)) + " KiB", doc)

    def test_post_and_water_leases(self):
        flare = 2 * 4 * 16 + 64 + 128
        grid = 16 * 8 * 16
        direct = flare + grid + 128
        for n in (flare, direct):
            for doc in (CAPACITY, subsystem(17)):
                self.check_bytes(n, doc)
        self.check_bytes(direct + grid + 7 * 128)
        for doc in (CAPACITY, subsystem(12)):
            self.check_bytes(128 * 128 * (4 + 4) + 32, doc)

        fft = sum(8 * n * (n // 2 + 1) + 2 * n * n * 4 for n in (256, 128))
        for doc in (CAPACITY, subsystem(15)):
            self.check_bytes(fft, doc)
        self.assertGreater(fft + 8 * (256**2 + 128**2), Decimal("1.2") * MIB)
        history = 128 * 72 * 48 * 5
        self.assertEqual(history, 512 * 1080 * 4)
        self.check_bytes(history)
        legacy_mib = [
            round(Decimal((views + 1) * history + auxiliary * KIB) / MIB, 3)
            for views, auxiliary in ((1, 18 + 72 + 4), (2, 27 + 54 + 4 + 9))
        ]
        self.assertEqual(legacy_mib, [Decimal("4.311"), Decimal("6.420")])
        self.assertIn("4.311 / 6.420 MiB", CAPACITY)
        # Canonical BI5 sparse 64×36×33 RGBA16F residual fog (33 prefix edges = 608,256 B = 594.0 KiB).
        sparse_fog = 64 * 36 * 33 * 8
        self.assertEqual(sparse_fog, 608_256)
        self.assertEqual(Decimal(sparse_fog) / KIB, Decimal("594.0"))
        self.check_bytes(sparse_fog, subsystem(15))
        for doc in (CAPACITY, subsystem(15)):
            self.assertIn("64×36×33", doc)
            self.assertIn("594.0 KiB", doc)
        # Test both tile axes. A 640×400 half-size Deck allocation needs the smaller grid.
        atlas = [(7 * w, 7 * h) for w, h in ((128, 72), (80, 50))]
        self.assertEqual([w <= 640 and h <= 400 for w, h in atlas], [False, True])
        self.assertIn(" / ".join(f"{w * h * 8:,}" for w, h in atlas) + " B", CAPACITY)

    def bindings(self, text):
        slots = [(int(group), int(index))
                 for group, indices in re.findall(r"G(\d+) @([\d/]+)", text)
                 for index in indices.split("/")]
        self.assertEqual(len(slots), len(set(slots)))
        return set(slots)

    def test_world_fragment_bindings(self):
        # Include stand-ins and unused visible bindings. Exclude vertex-only data.
        stages = dict(table(CAPACITY, "Stage or resource"))
        world = stages["World fragment"]
        water = stages["Water"]
        terrain = stages["Terrain"]

        bindings = self.bindings
        global_views = bindings("G0 @5/6/12/15/17/23/29/32")
        expanded = bindings("G2 @12/13/14")
        # One World layout serves materials, terrain and fields. A row may name a slot twice.
        cited = {(int(g), int(i)) for g, idxs in re.findall(r"G(\d+) @(\d+(?:/@?\d+)*)", world)
                 for i in idxs.replace("@", "").split("/")}
        arrays = {(3, i) for i in range(4)}
        dfg = {(3, 4)}
        self.assertLessEqual(global_views | expanded | dfg, cited)
        self.assertIn("four texture_2d_array views at G3 @0..@3", world)
        self.assertEqual(len(global_views | expanded | arrays | dfg), 16)
        self.assertEqual(len(global_views | expanded | arrays - {(3, 3)}), 14)
        self.assertIn("8 + 3 + 4 + 1 = 16/16", world)
        self.assertIn("8 + 3 + 3 = 14/16", world)
        for slot in ("G2 @19", "G2 @20/@21", "G2 @22", "G3 @0..@3"):
            self.assertIn(slot, terrain)
        # Terrain, GI and material samplers never take a view slot of the World layout.
        samplers = bindings("G0 @16 G2 @8/15 G3 @8/9")
        self.assertLessEqual(samplers - {(2, 15)}, cited)
        self.assertIn("@15/@16 the GI sampler and view uniform", world)
        self.assertTrue(samplers.isdisjoint(global_views | expanded | arrays | dfg))
        for slot in ("terrain through G2 @8", "GI through G2 @15"):
            self.assertIn(slot, terrain)
        # Water prose cites G0 @32 twice to confirm it stays retained (never dropped);
        # every other binding appears once and G2 @10 (separate depth plane) is retired.
        raw_slots = [(int(g), int(i))
                     for g, idxs in re.findall(r"G(\d+) @([\d/]+)", water)
                     for i in idxs.split("/")]
        self.assertEqual(raw_slots.count((0, 32)), 2)
        self.assertEqual(len(raw_slots) - 1, len(set(raw_slots)))
        samplers = bindings("G0 @7/10/16 G2 @3/15 G3 @8/9/10")
        self.assertLessEqual(samplers, set(raw_slots))
        self.assertEqual(len(samplers), 8)
        reads = set(raw_slots) - samplers
        reads.remove((0, 32))  # Already among the global views.
        reads.remove((2, 9))   # Vertex FFT buffer.
        self.assertNotIn((2, 10), reads)  # Retired separate R32Float depth plane.
        self.assertEqual(reads, bindings("G2 @1/2/4/6/7/8 G3 @0/1"))
        self.assertEqual(len((global_views | reads) - bindings("G2 @6/7/8")), 13)
        self.assertTrue(global_views.isdisjoint(reads | samplers))
        self.assertEqual(len(global_views | reads), 16)

    def test_planar_water_slice_depth(self):
        planar = self.bindings("G0 @5/6/12/15/17/23/29/32 G2 @1/2/4/6/7/8 G3 @0/1")
        layouts = table(subsystem(15), "Planar water layout")
        self.assertCountEqual([row[3:] for row in layouts], [
            ["Nonnegative τ_total in alpha", "15", "Ship (Canonical)"],
            ["Nonnegative τ_total in alpha", "16", "Qualify (Exact 16/16)"],
            ["H_curr", "17", "Reject"],
            ["Upper edge", "16", "Qualify"],
        ])
        for name, removed, extra, source, count, decision in layouts:
            with self.subTest(layout=name):
                drop, add = self.bindings(removed), self.bindings(extra)
                # Canonical FM-04 water layouts retain G0 @32 (never drop it).
                self.assertEqual(drop, {(0, 32)} if "G0 @32" in removed else set())
                self.assertIn("None", removed)
                sampled = source == "H_curr"
                self.assertEqual(add, {(2, 10)} if sampled else set())
                views = numbers(count)
                self.assertTrue(views)
                self.assertEqual(max(views) <= 16, decision != "Reject")
                if sampled:
                    self.assertEqual(len(planar | add), int(views[0]))
                    self.assertEqual(decision, "Reject")
        # Sparse 64x36x33 RGBA16F residual fog (33 prefix edges) packs nonnegative τ_total in alpha (594.0 KiB = 608,256 B).
        sparse_bytes = 64 * 36 * 33 * 8
        self.assertEqual(sparse_bytes, 608_256)
        self.assertEqual(Decimal(sparse_bytes) / KIB, Decimal("594.0"))
        self.assertIn("64×36×33", subsystem(15))
        self.assertIn("594.0 KiB", subsystem(15))
        self.assertIn("RGBA16F", subsystem(15))
        plane_sizes = [w * h * 48 * 4 for w, h in ((128, 72), (80, 50))]
        for doc in (CAPACITY, subsystem(15)):
            self.assertIn(" / ".join(f"{n:,}" for n in plane_sizes) + " B", doc)

    def test_partial_descriptor_fixtures_and_thermal_union(self):
        fixtures = table(CAPACITY, "Descriptor fixture")
        self.assertEqual(len(fixtures), 7)
        reconciled, compact, joint_ap, uber_active, uber_union, hdr10, ceiling = fixtures
        self.assertEqual([int(x) for x in hdr10[1:]], [46, 52, 42, 36, 31])
        self.assertEqual([int(x) for x in reconciled[1:]], [89, 92, 82, 65, 49])
        self.assertEqual([int(x) for x in compact[1:]], [73, 76, 66, 50, 45])
        self.assertEqual(int(joint_ap[-1]), 45)
        self.assertEqual([int(x) for x in uber_active[1:]], [45, 51, 41, 35, 30])
        self.assertEqual([int(x) for x in uber_union[1:]], [45, 51, 41, 35, 36])
        limits = [int(x) for x in ceiling[1:]]
        self.assertEqual(limits, [100, 100, 90, 70, 45])
        # Pre-consolidation ML (49) exceeds the 45-key ceiling; Honest WebGPU Uber-PSO ML 4x U 1x (36) has +9 spare.
        self.assertGreater(int(reconciled[-1]), limits[-1])
        for row in (uber_active, uber_union):
            for val, cap_lim in zip((int(x) for x in row[1:]), limits):
                self.assertLessEqual(val, cap_lim)
        self.assertEqual(limits[-1] - int(uber_union[-1]), 9)

    def test_manifest_buckets_and_boot_waves(self):
        cap, vfx = [table(doc, "PSO Bucket") for doc in (CAPACITY, subsystem(17))]
        self.assertEqual((len(cap), len(vfx)), (9, 8))
        limits = numbers(cap[7][-1])[5:9]
        self.assertEqual(limits, [100, 90, 70, 45])
        # Verify CAP 7-bucket Uber-PSO sums, Wave 0/1 split, and ML/MH single-compute invariant.
        self.assertEqual(numbers(cap[0][3]), [1])
        self.assertEqual(numbers(cap[0][4]), [1])
        for tier in range(1, 5):
            base = ext = 0
            for row in cap[:7]:
                bucket = numbers(row[tier])
                base += bucket[0]
                ext += bucket[-1]
            totals = numbers(cap[7][tier])
            self.assertEqual((base, ext), (totals[0], totals[-1]))
            waves = numbers(cap[8][tier])
            self.assertEqual((base, ext), (waves[0] + waves[1], waves[0] + waves[-1]))
            self.assertLessEqual(ext, limits[tier - 1])
        # Verify D17 table matches CAP reconciled baseline [89(92)/82/65/49] and Honest Uber-PSO [45(51)/41/35/30].
        reconciled_sums = [0, 0, 0, 0]
        reconciled_ext = 0
        uber_sums = [0, 0, 0, 0]
        uber_ext = 0
        for row in vfx[:7]:
            rec_nums = numbers(row[1])
            ub_nums = numbers(row[2])
            if len(rec_nums) == 5:
                reconciled_sums[0] += rec_nums[0]
                reconciled_ext += rec_nums[1]
                for i in range(1, 4):
                    reconciled_sums[i] += rec_nums[i + 1]
            else:
                reconciled_sums[0] += rec_nums[0]
                reconciled_ext += rec_nums[0]
                for i in range(1, 4):
                    reconciled_sums[i] += rec_nums[i]
            if len(ub_nums) == 5:
                uber_sums[0] += ub_nums[0]
                uber_ext += ub_nums[1]
                for i in range(1, 4):
                    uber_sums[i] += ub_nums[i + 1]
            else:
                uber_sums[0] += ub_nums[0]
                uber_ext += ub_nums[0]
                for i in range(1, 4):
                    uber_sums[i] += ub_nums[i]
        self.assertEqual((reconciled_sums, reconciled_ext), ([89, 82, 65, 49], 92))
        self.assertEqual((uber_sums, uber_ext), ([45, 41, 35, 30], 51))
        self.assertEqual(numbers(vfx[7][1])[:5], [89, 92, 82, 65, 49])
        self.assertEqual(numbers(vfx[7][2])[:5], [45, 51, 41, 35, 30])
        # Verify D17 Wave 0 / Wave 1 totals equal Honest Uber-PSO totals.
        w_nums = numbers(vfx[7][3])
        self.assertEqual(w_nums, [0, 18, 17, 13, 11, 1, 27, 33, 24, 22, 19])
        self.assertEqual([w_nums[1] + w_nums[6], w_nums[1] + w_nums[7],
                          w_nums[2] + w_nums[8], w_nums[3] + w_nums[9], w_nums[4] + w_nums[10]],
                         [45, 51, 41, 35, 30])


if __name__ == "__main__":
    unittest.main()
