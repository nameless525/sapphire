"""Independent regression controls for Metal pages and placement captures."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from . import m7_metal as metal
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_metal as metal


class MetalEvidence(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.result = metal.verify()
        cls.raw = metal.checked(metal.HERE / "apple_m5.csv")
        cls.samples = metal.survey(cls.raw)
        cls.heap = metal.checked(metal.HERE / "placement.csv")

    def test_units(self):
        self.assertEqual(self.samples["rf1_cube"].logical, 24 * 1365 * 4)
        self.assertEqual(self.samples["rf1_bank32"].logical, 24 * 1365 * 4 + 32)
        self.assertEqual(self.samples["wl1b_astc"].logical, 4 * 34240)
        self.assertEqual(self.samples["hi57_astc"].logical, 4 * 20480)
        self.assertEqual(self.samples["bloom_r11_chain"].logical, 1001600)
        self.assertEqual(self.samples["dh_tie_depth"].logical, 5 * 2560 * 1440)
        self.assertEqual(self.samples["ml_rgba16_tile"].logical, 8 * 1280 * 590 * 4)
        self.assertEqual(self.samples["ml_rgba16_tile"].allocated, 0)
        self.assertEqual(metal.payload("3D", "R8Unorm", 17, 9, 3, 1, 5, 1),
                         17 * 9 * 3 + 8 * 4 + 4 * 2 + 2 + 1)

    def test_shared_resource_selection(self):
        results = self.result["crhi"]
        for target, baseline, shared, bins in (
                ("rf1_r11", 829824, 698752, 665984), ("rf1_rgba16", 833920, 702848, 670080)):
            original = results[f"baseline/hi57_astc/{target}"]
            self.assertEqual((original["bytes"], original["pages"]), (baseline, 53))
            self.assertGreater(original["delta"], 0)
            for color in ("hi57_mip5", "hi57_trial8"):
                native = results[f"shared/{color}/{target}"]
                strip = results[f"bins/{color}/{target}"]
                self.assertEqual((native["bytes"], native["pages"]), (shared, 45))
                self.assertEqual((strip["bytes"], strip["pages"]), (bins, 43))
                self.assertLess(native["delta"], 0)
                self.assertEqual(native["page_delta"], 22016)
                self.assertEqual(strip["page_delta"], -10752)
                padded = results[f"strips/{color}/{target}"]
                self.assertEqual(padded, dict(bytes=704512, delta=-10752, pages=43, page_delta=-10752))

    def test_hardened_set_takes_42_pages(self):
        row = self.result["hardened"]
        self.assertEqual(row["texture_pages"], dict(gi1=2, rf1=6, rf1_refresh=5, hi5_heights=4, hi57=5, hi8_snow=4))
        # 26 texture pages, then the creature bank, the host arena and the device buffer.
        self.assertEqual(row["pages"], 26 + 3 + 3 + 10)
        self.assertEqual((row["bytes"], row["spare"]), (688128, 27136))
        self.assertEqual(metal.CREATURE_BANK, self.samples["cr3_shared"].logical)

        def pages(*names):
            return sum(-(-self.samples[n].allocated // metal.PAGE) for n in names)

        # Each pair has the same logical bytes.
        for chosen, rejected, more in (
                (("gi1_v4_rgb", "gi1_v4_dir"), ("gi1_v4_cube_rgb", "gi1_v4_cube_dir"), 4),
                (("gi1_v4_rgb", "gi1_v4_dir"), ("gi1_v4_wide_rgb", "gi1_v4_wide_dir"), 2),
                (("rf1_oct",), ("rf1_oct_array",), 3), (("hi8_snow_strips",), ("hi8_snow_read",), 1)):
            self.assertEqual(sum(self.samples[n].logical for n in chosen),
                             sum(self.samples[n].logical for n in rejected))
            self.assertEqual(pages(*rejected) - pages(*chosen), more)
        # One more page fits, and two do not.
        self.assertGreater((row["pages"] + 2) * metal.PAGE, metal.CEILING)
        self.assertLess((row["pages"] + 1) * metal.PAGE, metal.CEILING)

    def test_distinct_backing_controls(self):
        self.assertEqual(self.result["placement"], {
            "rf1_r11": dict(end=483456, charged=704512),
            "rf1_rgba16": dict(end=487552, charged=704512),
        })
        self.assertEqual(self.result["ui"], [540672, 540672, 524288])
        self.assertEqual(self.result["l31"], [1081344, 819200, 540672, 540672])
        self.assertEqual(self.result["gi_pair"], [557056, 327680, 393216])
        for pair in self.result["shadow_pages"].values():
            self.assertLessEqual(pair["candidate"], pair["limit"])
            self.assertGreater(pair["reference"], pair["limit"])
        self.assertEqual(self.result["shadow_pages"]["mh"]["candidate"], 213)
        self.assertEqual(self.result["map_fog"], [180224, 147456])

    def test_renderer_pressure(self):
        for mode, msaa, bloom, delta, named in (
                ("r11", 25427968, 1294336, 32768, 14352384),
                ("rgba16", 37224448, 2342912, 16384, 18350080)):
            row = self.result["main"][mode]
            self.assertEqual(row["msaa_margin"], 37224448 - msaa)
            self.assertEqual(row["bloom_chain"], bloom)
            self.assertEqual(row["bloom_split"], bloom - delta)
            self.assertEqual(row["bloom_ceil"], bloom - delta)
            self.assertEqual(row["aux_with_compact_shadows"], named)
            self.assertEqual(row["aux_with_reference_shadows"], named + 22 * 16384)

    def test_bloom_return_targets_are_priced_outside_the_survey(self):
        # M1' and M2' of the ML bloom: 376,320 + 93,440 B of RGBA16F, 188,160 + 46,720 B of R11.
        for mode, whole_pages in (("rgba16", 23 + 6), ("r11", 12 + 3)):
            self.assertEqual(self.result["main"][mode]["bloom_return"], whole_pages * 16384)
        self.assertEqual(sum(w * h * 8 for w, h in metal.BLOOM_RETURN), 469760)
        self.assertEqual(metal.BLOOM_RETURN, tuple((1280 >> n, 590 >> n) for n in (2, 3)))
        self.assertFalse([name for name in self.samples if "return" in name])
        with self.assertRaises(KeyError):
            metal.bloom_return("r8")

    def test_survey_mutations_fail(self):
        header, row, rest = self.raw.split("\n", 2)
        for changed in (row + "\n" + row, row.replace("cr3_vat", "moved"),
                        row.replace("ShaderRead", "RenderTarget"),
                        row.replace("128,48", "48,128"), row.replace("24576", "24577"),
                        row.replace("24576,1", "24576,0"), row.replace("2048", "2047"),
                        row.replace("49152", "049152"), row.replace("49152", "0")):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                metal.survey("\n".join((header, changed, rest)), self.samples)
        for mutated in (self.raw[:-1], header + "\n" + rest, self.raw.replace(",0,0,0\n", ",0,1,1\n")):
            with self.assertRaises(ValueError):
                metal.survey(mutated, self.samples)

    def test_subpage_shadow_padding_does_not_mix_units(self):
        # Add a few bytes to the standalone allocation, leave heap queries
        # untouched. Each affected texture now needs another rounded page.
        raw = self.raw.replace("1,1114112,1114112", "1,1114128,1114112")
        raw = raw.replace("1,802816,802816", "1,802848,802816")
        raw = raw.replace("1,1064960,1064960", "1,1065024,1064960")
        fresh = metal.account(metal.survey(raw, self.samples))
        self.assertEqual(fresh["shadow_pages"]["ml"], dict(reference=138, candidate=116, limit=128))
        for mode, row in fresh["main"].items():
            for key, delta in (("aux_with_reference_shadows", 32), ("aux_with_compact_shadows", 96)):
                self.assertEqual(row[key], self.result["main"][mode][key] + delta)

    def test_placement_mutations_fail(self):
        for before, after in (
            ("rf1_cube,67584", "rf1_cube,65536"), ("rf1_cube,67584", "rf1_cube,67585"),
            ("hi8_snow,0,2048", "hi8_snow,0,128"), ("67584,67584,67584", "67584,67585,67584"),
            ("rf1_r11,heap", "rf1_rgba16,heap"), ("heap,491520", "heap,507904"),
            ("163840,483456", "180224,483456"), ("163840,483456", "163840,483455"),
        ):
            self.assertIn(before, self.heap)
            with self.subTest(before=before), self.assertRaises(ValueError):
                metal.placed(self.heap.replace(before, after, 1), self.samples)
        with self.assertRaises(ValueError):
            metal.placed(self.heap + self.heap.splitlines()[1] + "\n", self.samples)

    def test_no_fresh_survey_inherits_placement(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "sample.csv"
            path.write_text(self.raw.replace("49152,33024", "65536,33024", 1), encoding="utf-8")
            new = metal.verify(path)
            self.assertNotIn("placement", new)
            self.assertEqual(new["crhi"]["baseline/hi57_astc/rf1_r11"]["bytes"], 829824 + 16384)
            with self.assertRaises(ValueError):
                metal.verify(placement=metal.HERE / "placement.csv")
            path.write_bytes(b"x" * 65537)
            with self.assertRaises(ValueError):
                metal.verify(path)


if __name__ == "__main__":
    unittest.main()
