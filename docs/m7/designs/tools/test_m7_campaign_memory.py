"""Exercise D44's campaign placement, save and ML overlap examples. No device evidence."""

from itertools import combinations
from pathlib import Path
from struct import calcsize
import sys
import unittest

if __package__:
    from . import test_m7_campaign_capacity as campaign
    from . import test_m7_market_dense as market
    from .test_m7_memory import CAPACITY, KIB, MIB, PAGE, numbers, subsystem, table
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_campaign_capacity as campaign
    import test_m7_market_dense as market
    from test_m7_memory import CAPACITY, KIB, MIB, PAGE, numbers, subsystem, table


DOCUMENT = campaign.CAMPAIGN.split("#### State, saves and correction", 1)[1]
SLAB = table(subsystem(25), "Allocation test")
TAIL = table(subsystem(25), "Page tail fixture")
RECORDS = table(DOCUMENT, "Campaign records")
PAYLOAD = market.PAYLOAD
SPAN = PAYLOAD + market.PAGE.size
EXTRA = int(numbers(RECORDS[4][-2])[0])


def minimum_live(charged):
    """The overhead gate is strict, including when the ratio is exactly 8%."""
    return charged * 100 // 108 + 1


def stripes(start, size):
    if any(type(n) is not int or n < 0 for n in (start, size)):
        raise ValueError("invalid byte extent")
    if not size:
        return set()
    return set(range(start // 512, (start + size - 1) // 512 + 1))


class CampaignMemoryTests(unittest.TestCase):
    def test_save_shares_and_input_masks(self):
        total = RECORDS[-1]
        cores, _ = numbers(total[1])
        tags, = numbers(total[3])
        resident, body = numbers(total[-1])
        sides = (cores + tags) * 3  # u24 generation companions
        self.assertEqual(body, resident - market.PAGE.size + sides)
        self.assertIn(f"{sides:,} B for nine contract", DOCUMENT)
        hooks, = numbers(table(campaign.CAMPAIGN, "Campaign probe")[-1][5])
        self.assertIn(f"{128 * hooks:,} B belongs to D36 in Section 9", DOCUMENT)
        self.assertIn(f"{32 * hooks:,} B to D35 in Section 10", DOCUMENT)
        self.assertEqual(EXTRA, 2 * KIB)
        self.assertEqual(campaign.MASKS.size, calcsize("<HH"))
        self.assertIn(f"leaving {KIB - campaign.MASKS.size:,} B", DOCUMENT)
        self.assertEqual(campaign.PAGE_BODY, PAYLOAD)
        self.assertEqual(campaign.PAGE_SPAN, SPAN)

    def test_dense_market_contention(self):
        # Even the densest market that fits beside the cohort leaves zero
        # physical pages for the input and claims banks.
        slots, span = map(int, numbers(TAIL[0][1]))
        self.assertEqual(span, SPAN)
        lease = market.Lease(tuple(range(slots - 1)))
        for exceptions in range(44):
            image = market.pack(market.divergent(exceptions), 0, lease)
            self.assertEqual(len(image), market.HOT + (slots - 1) * SPAN)
        with self.assertRaisesRegex(ValueError, "cold pages"):
            market.pack(market.divergent(44), 0, lease)
        for spill, needed in ((1, 5), (EXTRA, 6)):
            self.assertEqual(slots + (spill + PAYLOAD - 1) // PAYLOAD, needed)
            self.assertGreater(needed, slots)
        self.assertIn("six pages against four", DOCUMENT)

    def test_explicit_prices_and_census_in_unchanged_mc_tail(self):
        rows = table(DOCUMENT, "MC tail offset")
        offsets = [tuple(int(numbers(c)[0]) for c in row[:2]) for row in rows]
        control = sum(numbers(TAIL[1][1]))
        self.assertEqual(offsets, [(i * SPAN, SPAN) for i in range(4)] + [(4 * SPAN, control)])
        self.assertEqual(sum(span for _, span in offsets), numbers(SLAB[-1][1])[0])
        lease = market.Lease((0,))
        prices = market.BASE[:70]
        image = market.pack(prices, 0, lease)
        self.assertEqual(market.restore(image, lease), (prices, 0))
        self.assertEqual(len(image), market.HOT + SPAN)
        with self.assertRaisesRegex(ValueError, "cold pages"):
            market.pack(market.BASE[:71], 0, lease)
        hot_rows = (market.HOT - 32 - market.CONTROL.size) // market.FULL.size
        cold = (len(prices) - hot_rows) * market.FULL.size
        self.assertEqual(cold, PAYLOAD)
        overrides = 64 * calcsize("<i")
        self.assertEqual(KIB + overrides, PAYLOAD)
        before = cold + campaign.PAGE_BODY + EXTRA
        floor = int(numbers(TAIL[3][1])[0])
        self.assertIn(f"{floor - before:,} B short", DOCUMENT)
        self.assertEqual(before + 2 * overrides, 4 * PAYLOAD)
        margin = 4 * PAYLOAD - floor
        self.assertIn(f"{margin} B above", DOCUMENT)
        self.assertEqual(margin // calcsize("<i"), 5)
        self.assertEqual(100 * (sum(span for _, span in offsets) - 4 * PAYLOAD) / (4 * PAYLOAD),
                         7.5)

    def test_tail_and_whole_slab_are_independent(self):
        for col, slab in ((1, 48 * KIB), (2, 318 * KIB)):
            charged, full = map(int, numbers(TAIL[2][col]))
            base = sum(int(numbers(row[col])[0]) for row in SLAB[:5]) - 128  # NV metadata
            floor = minimum_live(charged)
            self.assertEqual(numbers(TAIL[3][col]), [floor])
            self.assertEqual(numbers(TAIL[4][col]), [minimum_live(slab)])
            self.assertLess(base, minimum_live(slab))
            self.assertGreaterEqual(base + full, minimum_live(slab))
            self.assertGreaterEqual(full, floor)
            if col == 1:
                self.assertGreaterEqual(base + full - campaign.GENERATION, minimum_live(slab))
                self.assertLess(full - campaign.GENERATION, floor)
                self.assertIn(f"{base + full:,} B", DOCUMENT)
            else:
                self.assertIn(f"{floor - PAYLOAD - EXTRA:,} B", DOCUMENT)
                self.assertGreaterEqual(16 * PAYLOAD, floor - PAYLOAD - EXTRA)
                self.assertLess(15 * PAYLOAD, floor - PAYLOAD - EXTRA)

    def test_dirty_union_including_shared_boundary_stripes(self):
        for start in (0, 1, 511, 512, 513):
            self.assertFalse(stripes(start, 0))
        for bad in (-1, True, 1.0):
            with self.assertRaises(ValueError):
                stripes(bad, 1)
            with self.assertRaises(ValueError):
                stripes(0, bad)
        one, three = set(), set()
        for col, slab in ((1, 48 * KIB), (2, 318 * KIB)):
            start = slab - int(numbers(SLAB[-1][col])[0])
            pages = int(numbers(TAIL[0][col])[0])
            for origin in range(0, 512, 64):
                sets = [stripes(origin + start + i * SPAN, SPAN) for i in range(pages)]
                one.update(map(len, sets))
                if col == 1:
                    three.update(len(set.union(*group)) for group in combinations(sets, 3))
        self.assertEqual(one, {3, 4})
        self.assertEqual(three, {8, 9, 10})
        for counts in (one, three):
            self.assertIn(f"{min(counts)}–{max(counts)} stripes", DOCUMENT)

    def test_dialogue_saturation(self):
        # Extend the four turns already charged in the concurrent receipt test.
        mc, da = (min(5_120, 10_240 - n * (32 + 40) - 16 * 32) - 128 - 32 - 4 * (64 + 32)
                  - (len(RECORDS) - 1) * 128 for n in (8, 64))
        self.assertEqual(mc, da)
        self.assertIn(f"{mc:,} B on MC and DA", DOCUMENT)
        self.assertIn(f"{da - (32 - 4) * (64 + 32):,} B", DOCUMENT)

    def test_signed_ml_crossings(self):
        extra = 2 * (2 * MIB + MIB)
        self.assertIn(f"{extra // PAGE} pages ({extra:,} B)", DOCUMENT)
        limits = (17 * 1638 * MIB // 20, 1536 * MIB, 1638 * MIB)
        baseline = table(CAPACITY, "V4 ML textures / other")
        rows = table(DOCUMENT, "Campaign ML textures / other")
        self.assertEqual((len(baseline), len(rows)), (3, 6))
        for i, base in enumerate(baseline):
            for j, scenario in enumerate(("A", "B")):
                row = rows[2 * i + j]
                self.assertEqual(row[:2], [base[0], scenario])
                peak = int(numbers(base[1 + j])[0]) + extra
                self.assertEqual(row[2], f"{peak:,} B")
                margins = [limit - peak for limit in limits]
                self.assertEqual(row[3:], [f"{m:+,} B".replace("-", "−") for m in margins])
                self.assertEqual(margins, [numbers(cell)[j] - extra for cell in base[3:]])
                self.assertEqual([m < 0 for m in margins], [i > 0, i == 2, i == 2])


if __name__ == "__main__":
    unittest.main()
