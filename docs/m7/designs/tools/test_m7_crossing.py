"""Reconcile disjoint stress projections, including self-alignment and rotation."""
from pathlib import Path
from statistics import median
import sys
import unittest

if __package__:
    from .test_m7_memory import CAPACITY, KIB, MIB, PAGE, ROOT, numbers, pages, subsystem, table
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_memory import CAPACITY, KIB, MIB, PAGE, ROOT, numbers, pages, subsystem, table


def aligned(value, unit):
    return ((value + unit - 1) // unit) * unit


def mixer_bytes(primed):
    commands = (primed + 4 + 2) * 2 * 192 + 200 + 4 * 24
    return commands * 128 + 4 * aligned(commands * 4, 128) + 8 * 128


class CrossingTests(unittest.TestCase):
    def test_independent_cue_pages(self):
        cue = 32 + 192 * (16 + 16 + 40)
        batch, slot = 12 * KIB, 24 * KIB
        for granule in (64, 128):
            stride = batch + slot + aligned(cue, granule)
            self.assertIn(f"{stride:,} B", CAPACITY)
            self.assertIn(f"{40 * stride:,} B", CAPACITY)
            self.assertEqual(pages(40 * stride), 124 if granule == 64 else 125)
        reservation = 8 * (batch + aligned(cue, 64))
        left = 240 * KIB - reservation - 14 * 128
        for n in (reservation, left, 3 * aligned(cue, 64) - left):
            self.assertIn(f"{n:,} B", CAPACITY)

    def test_physical_contact_coverage(self):
        d40 = subsystem(40)
        # Canonical Pool 5 (43/348/484p) flat 512 B-stripe stress math verified in D40 L227.
        for i, (p3, p5, nw, slots) in enumerate(((109, 43, 1, 32), (115, 43, 1, 64),
                                                 (427, 348, 4, 96), (427, 484, 4, 96))):
            base = ((p3 + p5) * PAGE + (208 + 384) * KIB) // 512
            whole = base + slots * 160
            overflow = whole // 8 - nw * KIB
            self.assertEqual(overflow, [372, 1036, 1072, 1616][i])
            self.assertLessEqual(base, nw * KIB * 8)
            self.assertIn(f"{overflow:,}", d40)
            if i == 0:
                self.assertEqual((base + 24 * 160) // 8 - nw * KIB, 212)
                self.assertIn("212", d40)
                self.assertIn(f"{whole:,}", d40)
        # Historical 41/342/478p flat-bitmap comparator retained in m7-capacity.md.
        for i, (p3, p5, nw, slots) in enumerate(((109, 41, 1, 32), (115, 41, 1, 64),
                                                 (427, 342, 4, 96), (427, 478, 4, 96))):
            base = ((p3 + p5) * PAGE + (208 + 384) * KIB) // 512
            whole = base + slots * 160
            overflow = whole // 8 - nw * KIB
            self.assertEqual(overflow, [364, 1028, 1048, 1592][i])
            self.assertIn(f"{overflow:,}", CAPACITY)
        # FM-02 DirtyStripeTrackerV3: exact 512 B stripes, one summary bit a word, 8 KiB save
        # pages, u16 spillover slots, four flags and a counter in 1,024 B ML/MH or 4,096 B DA/UC.
        for exact_kib, save_mib, spill, pad, nw_kib in ((3_328, 8, 8, 24, 1), (13_824, 32, 32, 0, 4)):
            stripes = exact_kib * KIB // 512
            words = stripes // 64
            used = (words * 8 + save_mib * MIB // (8 * KIB) // 8 + aligned(words, 64) // 8
                    + spill * 2 + 4 + 4 + pad)
            self.assertEqual(used, nw_kib * KIB)
            for doc in (CAPACITY, d40):
                self.assertIn(f"{used:,} B", doc)
                self.assertIn("DirtyStripeTrackerV3", doc)
        self.assertIn("`3,328 / 13,824 KiB` plus `8/32` `u16`", d40)
        self.assertIn("`27,648` stripes", CAPACITY)

    def test_immediate_save_under_peak_audio(self):
        base = table(CAPACITY, "Additional ML backing in the test")
        self.assertEqual(numbers(base[4][2]), [PAGE])
        callback = int(numbers(base[4][1])[-1]) + 4 * (8 * 128 + 48 * 6 + 16 + 256 * 2)
        queue = mixer_bytes(0)
        self.assertEqual((callback, queue), (18688, 375808))
        projection = (109 + 43 + 13) * PAGE + 4 * 64 * KIB
        added = [(pages(callback) - 1) * PAGE, pages(queue) * PAGE, projection,
                 16 * MIB, 218 * MIB, 200 * MIB]
        rows = table(CAPACITY, "Extension to the ML test")
        self.assertEqual(len(rows), len(added))
        prior = 1_263_899_098 + int(numbers(base[-1][-1])[0])
        conditional = (6 + 4) * MIB + 1280 * 590 * 4 + 192 * KIB
        for row, increment in zip(rows, added):
            prior += increment
            self.assertEqual([numbers(c)[0] for c in row[1:]], [increment, prior, prior - conditional])
        self.assertIn(f"{prior - 1638*MIB:,} B", CAPACITY)
        self.assertGreater(prior - conditional, 1536 * MIB)

    def test_v4_save_with_primed_audio_and_compact_crhi(self):
        # Replace the entire gross CR/HI and mixer terms, preserving the RGBA16F output.
        outside = (30 + 3 + 10) * PAGE
        self.assertLessEqual(outside, 715_264)
        self.assertGreater(outside + PAGE, 715_264)
        crhi_delta = outside - (715_264 + 4 * KIB)
        queue_delta = (pages(mixer_bytes(4)) - pages(mixer_bytes(0))) * PAGE
        self.assertEqual((mixer_bytes(4), queue_delta, crhi_delta), (596_992, 229_376, -14_848))
        gross = table(CAPACITY, "Extension to the ML test")[-3:]
        rows = table(CAPACITY, "V4 ML textures / other")
        self.assertEqual(len(rows), 3)
        hard, guard = 1638 * MIB, 1536 * MIB
        comfort = hard * 17 // 20
        self.assertIn(f"{int(numbers(gross[-1][2])[0]) + queue_delta - hard:,} B", CAPACITY)

        # Rebuild from row 6b with the new queue and one extra callback page.
        base = table(CAPACITY, "ML Unified Crossing Row")[6]
        stress = table(CAPACITY, "Additional ML backing in the test")
        extra = 10 * MIB + 1280 * 590 * 4 + outside - 715_264
        extra += int(numbers(stress[-1][-1])[0]) + PAGE + pages(mixer_bytes(4)) * PAGE
        extra += (109 + 43 + 13) * PAGE + 4 * 64 * KIB + 16 * MIB
        cases = []
        for i, (textures, other) in enumerate(((400, 385), (400, 603), (600, 603))):
            added = extra + (textures - 400 + other - 385) * MIB
            peaks = [int(numbers(base[col])[0]) + added for col in (1, 3)]
            cases.append(peaks)
            self.assertEqual(peaks, [numbers(cell)[0] + crhi_delta + queue_delta
                                     for cell in gross[i][2:]])
            margins = [[limit - p for p in peaks] for limit in (comfort, guard, hard)]
            self.assertEqual([numbers(cell) for cell in rows[i]],
                             [[textures, other], [peaks[0]], [peaks[1]], *margins])
            for scenario, peak in zip(("A", "B"), peaks):
                self.assertEqual((peak > comfort, peak > guard, peak > hard),
                                 (other == 603, textures == 600, textures == 600 and scenario == "A"))

        (normal, _), (loaded, _), (wrong_a, wrong_b) = cases
        acceptance = (ROOT / "m7-acceptance.md").read_text(encoding="utf-8")
        check, = (line for line in acceptance.splitlines()
                  if "m7-capacity.md#save-audio-crossing" in line and "V4" in line and "final H" in line)
        for value in (normal, loaded, guard - loaded, wrong_a - hard, hard - wrong_b):
            self.assertIn(f"{value:,} B", check)

    def test_slot_input_is_a_space_time_tradeoff(self):
        # Use the retained measurements, never a threshold on the local machine.
        data = Path(__file__).resolve().parent / "slot_reads" / "arm64.txt"
        lines = iter(data.read_text().splitlines())
        window, carry, witnesses = 128 * KIB, 72109, 128 * 32
        bounded = window + carry
        for name, size, medians in (
                ("Compact", 122688, (0.209, 0.209, 0.197, 0.193)),
                ("Mixed", 416576, (1.017, 1.457, 0.899, 1.194)),
                ("Stress", 16 * MIB, (20.767, 33.564, 20.921, 33.686))):
            self.assertTrue(next(lines).startswith(f"{name} n={size} digest="))
            for arm in (0, 1):
                stream = arm and size > bounded
                # The prefix, 16 KiB summary and seal are never read twice.
                read = size + (size - 768 - 16*KIB - 64 if stream else 0)
                self.assertEqual(next(lines).split(), [
                    f"arm={arm}", f"buffer={bounded if stream else size}",
                    f"witnesses={witnesses if stream else 0}", "output=65536", f"read={read}"])
            observed = []
            for mode in ("reused", "fresh"):
                self.assertEqual(next(lines).strip(), mode)
                runs = [tuple(map(int, next(lines).split())) for _ in range(12)]
                self.assertEqual([i for i, _, _ in runs], list(range(12)))
                observed.extend(round(median(x) / 1e6, 3) for x in list(zip(*runs))[1:])
                if name == "Stress" and mode == "reused":
                    self.assertEqual(round(median(100*(b/a-1) for _, a, b in runs), 1), 61.5)
            self.assertEqual(tuple(observed), medians)
        self.assertEqual(list(lines), [])
        self.assertEqual(round(100*(1 - (bounded + witnesses) / (16*MIB)), 2), 98.76)
        worst = pages(bounded + PAGE - 1) + pages(witnesses + PAGE - 1)
        self.assertEqual(worst, 16)
        pressure = table(CAPACITY, "Extension to the ML test")
        peak = int(numbers(pressure[-1][2])[0]) - 16 * MIB + worst * PAGE
        self.assertLess(peak, 1638 * MIB)
        self.assertGreater(peak, 1536 * MIB)
        for value in (bounded + 128 * 16, peak, peak - 1536 * MIB):  # arm64.txt is the v4 capture with 32 B witnesses
            self.assertIn(f"{value:,} B", CAPACITY)

    def test_independent_desktop_sensitivity(self):
        for scratch, nav, workers, gpu, ceiling in ((388, 112, 4, 3072, 6144),
                                                     (514, 384, 8, 6144, 10240)):
            network = 6 + (1_490_944 + 1_703_936) // PAGE  # rollback ring, desktop pool extension, restore image
            self.assertEqual(network, 201)
            host = (8 + 24 + 128 + 4 + 2 + 4) * MIB + (scratch + nav + 348 + network + 48 + 40) * PAGE
            validation = (427 + 348 + 13) * PAGE + workers * 64 * KIB
            for n in (host, validation, (ceiling - gpu) * MIB - host - validation):
                self.assertIn(f"{n:,}", CAPACITY)
        self.assertIn(f"{1_510_162_432 + (115 + 43 + 13) * PAGE + 4 * 64 * KIB:,} B", CAPACITY)


if __name__ == "__main__":
    unittest.main()
