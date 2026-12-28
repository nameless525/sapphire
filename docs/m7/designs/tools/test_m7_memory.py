"""Recompute the published M7 memory tables. Run with python3 -B designs/tools/test_m7_memory.py."""

from decimal import Decimal
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[1]
CAPACITY = (ROOT / "m7-capacity.md").read_text(encoding="utf-8")
KIB = 1024
MIB = KIB * KIB
PAGE = 16 * KIB


def subsystem(number):
    path, = (ROOT / "subsystems").glob(f"*/m7-d{number}-*.md")
    return path.read_text(encoding="utf-8")


def table(document, header):
    """Return body cells for one pipe table, preserving the units and signs."""
    lines = document.splitlines()
    start, = (i for i, line in enumerate(lines) if line.startswith("|") and header in line)
    rows = []
    for line in lines[start + 2:]:
        if not line.startswith("|"):
            break
        rows.append([cell.strip().replace("`", "").replace("*", "") for cell in line.split("|")[1:-1]])
    return rows


def numbers(cell):
    return [Decimal(n) for n in re.findall(r"[+-]?\d+(?:\.\d+)?", cell.replace(",", "").replace("−", "-"))]


def pages(size):
    return (size + PAGE - 1) // PAGE


def mib(size, decimals=3):
    return round(Decimal(size) / MIB, decimals)


def bloom_returns(width, height, ml):
    """Payload of the bloom return targets M0'..M2'. ML has only M1' and M2', at 8 B a texel."""
    return sum((width >> n) * (height >> n) for n in ((2, 3) if ml else (1, 2, 3))) * (8 if ml else 4)


class MemoryLedgerTests(unittest.TestCase):
    def assert_reported(self, value):
        self.assertIn(value, CAPACITY, f"Missing memory ledger value {value}")

    def test_concurrent_recovery_and_non_cue_claims(self):
        slot = 10_240 + 32 + 192 * (16 + 16 + 40) + 480
        cue = slot - 10_240 - 480
        receipt, = (line for line in CAPACITY.splitlines()
                    if line.startswith("**Concurrent receipt test.**"))
        available = [min(5_120, 10_240 - intents * (32 + 40) - 16 * 32) - 128 for intents in (8, 64)]
        # Each event keeps its own private companion through the last reader.
        remaining_bytes = [amount - 32 - 4 * (64 + 32) for amount in available]
        for mc, da in (available, remaining_bytes):
            self.assertEqual(mc, da)
            self.assertIn(f"`{mc:,} B`", receipt)
        # Two separately rounded 1,500-entry ID/generation arrays and a hit mask.
        batch = 2 * ((4 * 1500 + 63) // 64 * 64) + 256
        second_pages = 8 * (batch + cue)
        remaining = 240 * KIB - second_pages - 14 * 128
        self.assertLess(2 * cue, remaining)
        self.assertGreater(3 * cue, remaining)
        for n in (second_pages, remaining, 3 * cue - remaining):
            self.assert_reported(f"{n:,} B")
        rows = table(CAPACITY, "Additional ML backing in the test")
        lead, backlog = 32, 8
        repair = (lead + backlog) * (slot + cue + batch)
        self.assertEqual(numbers(rows[5][1])[-1], repair)
        self.assertEqual(numbers(rows[5][2]), [pages(repair) * PAGE])

    def test_additive_reservation_including_rounding_and_failure_controls(self):
        ledger = table(CAPACITY, "Additional ML backing in the test")
        clock = (208 + 128 * 64 + 63) // 64 * 64
        # Projectile core, epoch table, 512 hurtbox rows of 16 B, knockback, then
        # SubjectQuestSub8 (256 rows of 8 B, a 16 B bitset and 128 one-byte heads).
        projectile = 7_744 + 1_024 + 512 * 16 + 192 + (256 * 8 + 16 + 128)
        commands = (64 + 14 * 128) + (64 + 32 * 64)
        host = [2 * (clock + 128 + 16 * 64), projectile + commands,
                16 * 64 * 8 + 32 * 128 + 64, 1024 * (8 + 16 + 16),
                128 * 32 + 384 + 6 * 16 * 8 + 48 * 16 + 3072 + 2048 + 6 * 32]
        self.assertEqual([numbers(row[1])[-1] for row in ledger[:5]], host)
        for n in (sum(host), pages(sum(host)) * PAGE, sum(map(pages, host)) * PAGE):
            self.assert_reported(f"{n:,} B")
        # One layered eye texture, one reusable depth tile, one scene span,
        # distinct history pair, copy staging and constants for ML flare.
        tile = 128 * 128 * 4
        render = [6 * tile, tile, 8192 * (8 + 1) + 2 * 544 + 6 * 32,
                  64, 64, 64, 128]
        self.assertEqual(numbers(ledger[6][1])[2], render[2])
        charges = [pages(n) * PAGE for n in host]
        charges.extend([pages(int(numbers(ledger[5][1])[-1])) * PAGE,
                        sum(map(pages, render)) * PAGE, 6 * PAGE - 87_552, 2 * MIB])
        self.assertEqual([numbers(row[2]) for row in ledger], [[n] for n in charges + [sum(charges)]])
        gross = 1_263_899_098
        acceptance = (ROOT / "m7-acceptance.md").read_text(encoding="utf-8")
        for extra in (0, 603 - 385, 603 - 385 + 600 - 400):
            peak = gross + sum(charges) + extra * MIB
            self.assert_reported(f"{peak:,} B")
            self.assert_reported(f"{mib(peak):,} MiB")
            self.assertIn(f"{mib(peak):,} MiB", acceptance)
            comfort = 1638 * MIB * 17 // 20
            self.assertEqual(peak > comfort, extra > 0)
            self.assertEqual(peak > 1536 * MIB, extra > 218)
            self.assertLess(peak, 1638 * MIB)
            for cap in ([comfort] if extra <= 218 else [1536 * MIB, 1638 * MIB]):
                self.assert_reported(f"{abs(peak - cap):,} B")

    def test_pool5_slices_and_consumers(self):
        rows = table(CAPACITY, "Pool 5 canonical slice")
        self.assertEqual(len(rows), 25 + 2)
        slices = {}
        for index, (serial, name, mobile, desktop, _) in enumerate(rows[:-2], 1):
            self.assertEqual(int(serial), index)
            amounts = []
            for cell in (mobile, desktop):
                kib, size = numbers(cell)
                self.assertEqual(kib * KIB, size, name)
                amounts.append(size)
            slices[name.split()[0]] = amounts
        self.assertEqual(len(slices), 25)

        # Cross-check by owner so offsets can move without changing the contract.
        governor = table(subsystem(25), "Canonical Pool 5 Slice")
        allocations = table(subsystem(40), "Pool-5 Partition")
        self.assertEqual(len(governor[:-1]), 25)
        self.assertEqual(len(allocations[:-2]), 25)
        self.assertEqual(slices, {
            name.split()[0]: [numbers(ml)[0], numbers(da)[0]]
            for _, name, ml, da, _ in governor[:-1]
        })
        self.assertEqual(slices, {
            name.replace("CR / HI", "CR/HI")
                .replace("Pool-5 CoW Save Arena", "CoW")
                .replace("UnifiedSpatialBitGrid", "SapphireSpatialAtlas")
                .split()[0]:
                [numbers(ml)[0] * KIB, numbers(da)[0]]
            for name, ml, _, da, _, _ in allocations[:-2]
        })
        ml, da = map(sum, zip(*slices.values()))
        ultra = da + 2176 * KIB
        for size, cell, count in ((ml, rows[-2][2], 43), (da, rows[-2][3], 348), (ultra, rows[-1][3], 484)):
            self.assertEqual(numbers(cell), [size / KIB, size])
            self.assertEqual(size, count * PAGE)
        limits = [n * 17 // 20 for n in (1536, 1408, 640, 288)]
        self.assert_reported(" / ".join(f"{n:,}" for n in limits))

    def test_crossings_and_fallback(self):
        ledger = table(CAPACITY, "ML Unified Crossing Row")
        rows = ledger[:-2]  # exclude info and historical comparator
        self.assertEqual([r[0].split(".")[0] for r in rows], ["1", "2", "3", "4", "5", "6", "6b"])
        selected_line, = (s for s in CAPACITY.splitlines() if "ML Selected M7 Pools Total" in s)
        parts = [int(n) for n in re.findall(r"`(\d+)`p", selected_line)]
        self.assertEqual(parts, [640, 272, 144, 160, 32, 96, 16, 36, 45, 352, 395])
        selected = sum(parts) * PAGE
        base = (400 + 385 + 64) * MIB + (171 * MIB + 9) // 10
        backed = base + selected + 65_926_464 + 12 * MIB + 48 * PAGE
        expansion_line, = (s for s in CAPACITY.splitlines() if "ML Expansion Gross Δ" in s)
        charges = [int(n.replace(",", "")) for n in re.findall(r"`\+?([\d,]+) B`", expansion_line)]
        portal = pages(640 * 295 * 4) * PAGE
        host_owners = 16_384 + 335_872 + 8_320 + 5_120 + 2_560
        rest = [portal, PAGE, 10 * PAGE, 48 * PAGE, 87_552, 720_896 - 5632, 4096, 2816,
                pages(host_owners) * PAGE]
        expansion = 43 * PAGE + sum(rest)
        self.assertEqual(charges[:2], [expansion, 43 * PAGE])
        self.assertEqual(charges[2:11], rest)
        self.assertEqual(charges[-4:], [expansion + 32 * PAGE, 32 * PAGE, 6 * PAGE, 0])
        for size in (base, selected, backed, backed - 377_600, expansion, expansion + 32 * PAGE):
            self.assert_reported(f"{size:,} B")
        common = backed + (6 + 160) * MIB + 5 * MIB // 2 + expansion + 32 * PAGE
        cuts = (6 + 4) * MIB + 3_020_800 + 196_608
        fallback = 1280 * 590 * 4 + 4096
        for color_bytes in (4, 8):
            samples = 1280 * 590 * 4 * (color_bytes + 4)
            self.assert_reported(f"{samples:,} B")
            self.assertLessEqual(samples, 71 * MIB // 2)
        caps = (1638 * MIB * 17 // 20, 1536 * MIB, 1638 * MIB)
        info = {0: [], cuts: []}
        for i, (label, a, spare_a, b, spare_b, fb) in enumerate(rows):
            total = common + (34 if i in (0, 2) else 44) * MIB
            if i < 2:
                total -= 64 * MIB
            if i < 4:
                total -= 377_600 + 71 * MIB // 2
            elif i == 4:
                total -= 111 * MIB // 4
            elif i == 6:
                total += 6 * PAGE
            with self.subTest(row=label):
                for size, entry, spare in ((total, a, spare_a), (total - cuts, b, spare_b)):
                    self.assertEqual(numbers(entry), [size, pages(size), mib(size)])
                    self.assertEqual(numbers(spare), [mib(cap - size, 2) for cap in caps])
                    if i in (0, 6):
                        unmod = size - 32 * PAGE
                        core = unmod - expansion - (6 * PAGE if i == 6 else 0)
                        info[total - size].extend([mib(core), mib(unmod)])
                self.assertEqual(numbers(fb), [mib(total + fallback), mib(total - cuts + fallback)])
        for column, deduction in ((1, 0), (3, cuts)):
            self.assertEqual(numbers(ledger[-2][column]), info[deduction])
        gross = total + fallback + 10 * MIB
        self.assert_reported(f"{gross:,} B")
        self.assertLess(gross, caps[0])
        # Extra format pressure and a simultaneous thermal target switch are separate runs.
        for extra in (0, 2 * MIB, 1280 * 590 * 4 + 31 * MIB // 4):
            self.assert_reported(f"{gross + extra:,} B")

    def test_local_peaks_and_reserves(self):
        rows = table(CAPACITY, "ML local pool check")
        source = 376_800 * 16 + 9 * 16_800 * 4 + 2304 + 216_000 + 98_304 + 52_224
        dna = 9 * 64 * KIB
        sources = (source + 188_416, source + 225_280 + dna, source + 262_144 + dna)
        nominal = 374_192 * 6 + 48_000 * 2 + 48 * KIB
        wings = nominal + 290_304
        crowd = 2_409_728  # D4 L6 v4.1 with shared crowd output, before the fused L12 output
        unshared = wings + 48 * KIB
        # Continuous velocity everywhere, less 16,000 certified pairs after their headers.
        stress = wings + 87_000 + 374_192 * 2 - 16_000 * 8 + 128 * 16
        outputs = (crowd, unshared, stress)
        for row, peaks, usable in zip(rows, (sources, outputs), (512, 208)):
            self.assertEqual(numbers(row[1])[0], usable * PAGE)
            self.assertEqual(numbers(row[2]), [mib(n) for n in peaks])
            self.assertIn(" / ".join(f"{n:,}" for n in peaks), row[-1])
            self.assertIn(f"+{usable * PAGE - max(peaks):,} B", row[-1])
            self.assertLessEqual(pages(max(peaks)), usable)
            self.assertGreater(pages(max(peaks)), usable * 17 // 20)
        self.assert_reported(f"{wings + 374_192 * 2 - 208 * PAGE:,} B")
        # Pool 3 post-D24 Merkle reclamation: ML 1,778,560 B (109p, -6,848 B vs uncompacted 1,785,408 B),
        # MH base 1,877,056 B (115p = 1,884,160 B; +76,800 B Meso = 120p / 1,966,080 B solo MH100k),
        # DA 6,990,288 B (427p = 6,995,968 B).
        high = 4096 // 8 * 15
        compact_uncompacted = 24_384 + 652_416 + high + 1_100_452 + 476
        compact = compact_uncompacted - 6_848
        mh_base = 35_392 + 749_632 + 1_091_556 + 476
        desktop = 140_032 + 2_883_840 + 3_965_632 + 320 + 464
        self.assertEqual((compact_uncompacted, compact, mh_base, desktop),
                         (1_785_408, 1_778_560, 1_877_056, 6_990_288))
        self.assertEqual(tuple(pages(n) for n in (compact, mh_base, desktop)), (109, 115, 427))
        for raw in (compact_uncompacted, compact, mh_base, desktop):
            self.assert_reported(f"{raw:,} B")
        self.assert_reported(f"{pages(mh_base) * PAGE:,} B")
        self.assert_reported(f"{(pages(mh_base) + 5) * PAGE:,} B")
        self.assert_reported(f"{pages(desktop) * PAGE:,} B")
        core = [
            pages(compact) + pages(25_600 + 768 + 512),
            pages(mh_base) + pages(102_400 + 768 + 512),
            pages(desktop) + pages(102_400 + 6_144 + 2048),
        ]
        self.assertEqual(core, [111, 122, 434])
        for used_p, limit in zip(core, (144, 144, 512)):
            self.assertLessEqual(used_p, limit * 17 // 20)
        self.assert_reported("`111`p ML / `122`p solo MH")
        self.assert_reported("`434`p DA")

    def test_pool2_birth_and_continuous_frames(self):
        vertices = 374_192
        births = 2 * 48_000
        usable = (272 - 64) * PAGE
        fixed = vertices * 6 + 48_000 * 2 + 48 * KIB + 290_304
        for extra in (0, 87_000):
            live = (usable - fixed - extra) // 2
            self.assertLessEqual(vertices - births, live)
            self.assertLess(live, vertices)
            self.assertLessEqual(fixed + extra + 2 * live, usable)
            self.assertGreater(fixed + extra + 2 * (live + 1), usable)
        excess = fixed + 2 * vertices - usable
        # Legacy dense continuous-motion overflow (+21,120 B) and retired ML SkinnedVtx12 (+33,856 B over gross).
        self.assertEqual(excess, 21_120)
        self.assertEqual(vertices * 12 - 272 * PAGE, 33_856)
        self.assert_reported(f"+{excess:,} B")
        self.assert_reported(f"{vertices * 12:,} B")
        self.assert_reported(f"+{vertices * 12 - 272 * PAGE:,} B")
        for doc in (CAPACITY, subsystem(4), subsystem(5), subsystem(22),
                    (ROOT / "m7-acceptance.md").read_text(encoding="utf-8")):
            self.assertRegex(doc, rf"`{vertices - births:,}(?: × 2 B)?`")
            self.assertRegex(doc, rf"`\+?(?:{excess:,}) B`")
            self.assertIn("SkinnedPlanar6", doc)
            self.assertIn("PackedVel16", doc)

    def test_optical_rounding_and_masks(self):
        optical = table(CAPACITY, "Logical optical payload")
        self.assertEqual(len(optical), 4)
        for column, (width, height) in enumerate(((2560, 1440), (1920, 1080), (1600, 740), (1280, 590)), 1):
            back = bloom_returns(width, height, column == 4)
            bloom = 0
            for level in range(4):
                width, height = (width + 1) // 2, (height + 1) // 2
                if level == 0:
                    half = width * height * 5
                bloom += width * height * (8 if column == 4 else 4)
            cells = [Decimal(row[column]) for row in optical]
            self.assertEqual(cells, [mib(half), mib(bloom), mib(back), mib(half + bloom + back)])
        desktop = 6 * 512**2 * 4
        mobile = 3 * (256 // 4)**2 * 16
        mask, = (row for row in table(CAPACITY, "Selected pools (MiB)") if "O6" in row[0])
        self.assertEqual([Decimal(cell) * MIB for cell in mask[1:]], [desktop, desktop, mobile, mobile])

    def test_signed_prefix_and_rollback(self):
        sizes = re.search(r"Sizes in order are `([\d, ]+) KiB`", CAPACITY)
        segments = [int(n) for n in sizes[1].split(",")]
        self.assertEqual(len(segments), 12)
        self.assertTrue(all(n % 64 == 0 for n in segments))
        self.assertEqual((sum(segments[:9]), sum(segments[9:11]), segments[11]), (2432, 5120, 640))
        self.assertEqual(segments[1:3], [128, 384])
        # Rebalanced NetRollbackRingV3 (96 KiB = 98,304 B): DeltaRingV4 = 81,920 B (8 * 10,240 B)
        # + 8 * 128 B headers + 2,048 B taint block = 84,992 B core; + 12,288 B transport + 1,024 B host.
        # The taint block is 1,536 B for TaintMask64 and the snapshot section headers, and 512 B reserve.
        # Each DeltaSnapshotV2 has a dirty set for all 4,096 slots. It is charged to the pool, not to the
        # 10,240 B that a tick reserves for its gameplay log.
        delta = 8 * 10_240
        core_undo = delta + 8 * 128 + 2048
        self.assertEqual(delta, 81_920)
        dirty_set = 8 + 4096 // 64 * 8
        self.assertEqual((dirty_set, 64 * 64, 10_240 - dirty_set), (520, 4096, 9_720))
        self.assertEqual(core_undo, 84_992)
        self.assertEqual(core_undo + 12_288 + 1_024, 96 * KIB)
        for amount in (delta, core_undo, 12_288, 1_024, 96 * KIB, 74_752):
            self.assert_reported(f"{amount:,} B")
        self.assertGreaterEqual(delta - 65_862, 10_240)


if __name__ == "__main__":
    unittest.main()
