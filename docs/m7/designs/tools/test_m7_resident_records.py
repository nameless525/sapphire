"""Offline checks of resident restore captures. No Rust or benchmark required."""
import csv
from hashlib import sha256
from pathlib import Path
import shutil
from statistics import median
import subprocess
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from .residents import summarize as resident
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from residents import summarize as resident


PINS = {
    "samples.csv": "5c09058bb53baa3db7d6db7db5353cea828023860afa1a83431dc214b86e33fd",
    "stress.csv": "0b57ea682ee82c138337b062aee9e2d371bcc7889db349bab667422f9a4f3ebc",
    "repeat/samples.csv": "a4e45dc118ac95360b5d5a11385dc348650b0675981b6b2e19eaa99e60a1f1b3",
    "repeat/stress.csv": "ad7be5d53cfb664772b606d91956d2700f82be69cf5b4934035098e5d6c696e7",
}


class ResidentRecords(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = {name: (resident.ROOT / name).read_bytes() for name in PINS}
        cls.runs = {name: resident.parse(data.decode("ascii"), name.endswith("stress.csv"))
                    for name, data in cls.data.items()}

    def test_frozen_inputs_and_repeated_work(self):
        for name, digest in PINS.items():
            with self.subTest(name=name):
                self.assertEqual(sha256(self.data[name]).hexdigest(), digest)
        for name, size in (("samples.csv", 16), ("stress.csv", 2)):
            groups, repeat = self.runs[name], self.runs["repeat/" + name]
            self.assertEqual(len(groups), size)
            self.assertEqual(list(groups), list(repeat))
            for key, rows in groups.items():
                self.assertEqual(len(rows), 32)
                self.assertEqual(len(repeat[key]), 32)
                for row, other in zip(rows, repeat[key]):
                    for field, value in row.items():
                        if not field.endswith("_ns"):
                            self.assertEqual(value, other[field], (key, row["pair"], field))

    def test_statistics_from_raw_nanoseconds(self):
        # Independent CSV reader, middle two observations and second largest of 32.
        for name, data in self.data.items():
            groups = {}
            for r in csv.DictReader(data.decode("ascii").splitlines()):
                cap = {"30208": 25000, "120832": 100000}[r["m"]]
                groups.setdefault((cap, r.get("case")), []).append(r)
            for key, raw in groups.items():
                rows = self.runs[name][key]
                stats = {}
                for field in raw[0]:
                    if field.endswith("_ns"):
                        values = sorted(int(r[field]) for r in raw)
                        stats[field] = ((values[15]+values[16])/2000, values[-2]/1000)
                        self.assertEqual(resident.times(rows, field[:-3]), stats[field], (name, key, field))
                if key[1]:
                    for i, gain in enumerate(resident.gains(rows)):
                        scalar = min(stats["direct_ns"][i], stats["by_id_ns"][i])
                        self.assertAlmostEqual(gain, 100 - 100*stats["adaptive_ns"][i]/scalar)
                    hits = sum(
                        all(100*int(r["adaptive_ns"]) <= 30*int(r[k]) for k in ("by_id_ns", "direct_ns"))
                        for r in raw)
                    self.assertEqual(resident.hits(rows), hits)

    def test_full_random_savings_and_regression_controls(self):
        hits = 0
        for name, reductions in (("samples.csv", ((74.4, 75.1), (74.4, 74.3))),
                                 ("repeat/samples.csv", ((74.3, 74.5), (74.5, 71.9)))):
            for cap, expected in zip((25000, 100000), reductions):
                rows = self.runs[name][cap, "random"]
                self.assertEqual(tuple(round(g, 1) for g in resident.gains(rows)), expected)
                hits += resident.hits(rows)
                self.assertLess(resident.gains(self.runs[name][cap, "sequential"])[0], 0)
        self.assertEqual(hits, 127)
        for cap, denial in ((25000, 289.1), (100000, 2833.7)):
            self.assertLess(resident.gains(self.runs["repeat/samples.csv"][cap, "dense"])[0], 70)
            rows = self.runs["stress.csv"][cap, None]
            self.assertEqual(round(resident.times(rows, "adaptive_deny")[1], 1), denial)

    def test_full_random_against_radix_and_fastest_control(self):
        controls = ("direct_ns", "by_id_ns", "radix_ns", "heap_ns")
        hits, regressions = [], []
        for name, reductions in (("samples.csv", ((59.64, 59.92), (58.50, 65.80))),
                                 ("repeat/samples.csv", ((60.06, 61.31), (60.59, 53.91)))):
            for cap, expected in zip((25000, 100000), reductions):
                rows = self.runs[name][cap, "random"]
                adaptive = resident.times(rows, "adaptive")
                radix = resident.times(rows, "radix")
                gains = tuple(round(100*(1-a/b), 2) for a, b in zip(adaptive, radix))
                self.assertEqual(gains, expected, (name, cap))
                for row in rows:
                    pair = (name, cap, row["pair"])
                    elapsed, baseline = row["adaptive_ns"], row["radix_ns"]
                    self.assertEqual(baseline, min(row[k] for k in controls), pair)
                    if 10*elapsed <= 3*baseline:
                        hits.append(pair)
                    if elapsed > baseline:
                        regressions.append((pair, round(100*(elapsed/baseline-1), 2)))
        self.assertEqual(hits, [("samples.csv", 25000, 6)])
        self.assertEqual(regressions, [(("repeat/samples.csv", 100000, 20), 57.84)])

    def test_incomplete_duplicate_or_reordered_without_digest_guard(self):
        for name in ("samples.csv", "stress.csv"):
            text = self.data[name].decode("ascii")
            header, first, second, rest = text.split("\n", 3)
            for bad in ("", text[:-1], text + "\n", text + first + "\n", text.replace(first+"\n", "", 1),
                        text.replace(header, header.replace("pair", "m")), text.replace(first, first+",0"),
                        text.replace(first, first.rsplit(",", 1)[0]), text.replace(second, first),
                        "\n".join((header, second, first, rest))):
                with self.subTest(name=name, start=bad[:150]), self.assertRaises(ValueError):
                    resident.parse(bad, name == "stress.csv")

    def reject(self, case, field, value):
        lines = self.data["samples.csv" if case else "stress.csv"].decode("ascii").splitlines()
        index = next(i for i, line in enumerate(lines[1:], 1) if not case or line.split(",")[1] == case)
        row = lines[index].split(",")
        column = lines[0].split(",").index(field)
        self.assertNotEqual(row[column], str(value))
        row[column] = str(value)
        lines[index] = ",".join(row)
        with self.subTest(case=case, field=field, value=value), self.assertRaises(ValueError):
            resident.parse("\n".join(lines) + "\n", case is None)

    def test_labels_controls_and_counter_bounds(self):
        for key, bad in (("case", "dense"), ("m", 120832), ("pair", 32), ("seed", 1),
                         ("route", "direct"), ("n", 24999), ("probes", 400001), ("wrap", 4096),
                         ("direct_moves", -1), ("direct_moves", 62380), ("adaptive_moves", 62380),
                         ("prefix_probes", 1), ("prefix_probes", 782)):
            self.reject("random", key, bad)
        for case, key, bad in (
                ("ascending", "adaptive_moves", 1), ("ascending", "probes", 87380),
                ("wrapped", "wrap", 19), ("wrapped", "adaptive_moves", 12501),
                ("injective", "probes", 25001), ("sequential", "direct_moves", 0),
                ("sequential", "probes", 28279), ("half", "prefix_probes", 1),
                ("sparse", "n", 1563), (None, "n", 25001), (None, "probes", 312512499)):
            self.reject(case, key, bad)

    def test_timing_domain_and_unused_phases(self):
        for value in ("", "NaN", "inf", "1.0", "1_000", "+1", -1, 2**64):
            self.reject("random", "adaptive_ns", value)
        for method in ("direct", "adaptive", "by_id", "radix", "heap", "select", "count", "sweep", "place"):
            self.reject("random", method + "_ns", 0)
        for method in ("adaptive_accept", "adaptive_deny", "heap", "direct_stop"):
            self.reject(None, method + "_ns", 0)
        for phase in ("select", "count", "sweep", "place"):
            self.reject("injective", phase + "_ns", 1)


class CurrentSelectorRecords(unittest.TestCase):
    """Rows the present resident.rs writes: mixed routes, probes on both, a columnar arm."""

    @classmethod
    def setUpClass(cls):
        text = (resident.ROOT / "samples.csv").read_text(encoding="ascii")
        cls.header, *cls.lines = text.splitlines()

    def parse(self, case, soa=False, **changes):
        fields = self.header.split(",")
        rows = [dict(zip(fields, line.split(","))) for line in self.lines]
        index = next(i for i, row in enumerate(rows) if row["case"] == case)
        rows[index].update({k: str(v) for k, v in changes.items()})
        if soa:
            fields.insert(fields.index("select_ns"), "soa_ns")
            for row in rows:
                row["soa_ns"] = "7"
        text = "\n".join([",".join(fields)] + [",".join(row[k] for k in fields) for row in rows]) + "\n"
        return resident.parse(text)[25000, case]

    def test_route_comes_from_the_row(self):
        phases = dict(select_ns=1, count_ns=2, sweep_ns=3, place_ns=4)
        rows = self.parse("half", route="cursor", prefix_probes=24, adaptive_moves=5, **phases)
        self.assertEqual([r["route"] for r in rows], ["cursor"] + ["direct"] * 31)
        for prefix in (0, 781):
            self.assertEqual(self.parse("half", prefix_probes=prefix)[0]["prefix_probes"], prefix)
        self.assertEqual(self.parse("sparse", prefix_probes=256)[0]["prefix_probes"], 256)
        self.parse("sparse", route="cursor", prefix_probes=66, adaptive_moves=0, **phases)
        for case, bad in (("half", dict(route="radix")), ("half", dict(route="")),
                          ("half", dict(prefix_probes=256)), ("sparse", dict(prefix_probes=781)),
                          ("half", dict(route="cursor", prefix_probes=24, adaptive_moves=5)),
                          ("sparse", dict(route="cursor", prefix_probes=65, adaptive_moves=0, **phases))):
            with self.subTest(case=case, bad=bad), self.assertRaises(ValueError):
                self.parse(case, **bad)

    def test_columnar_arm_is_optional(self):
        self.assertEqual(resident.times(self.parse("random", soa=True), "soa"), (0.007, 0.007))
        self.assertNotIn("soa_ns", self.parse("random")[0])


class SourcePatches(unittest.TestCase):
    """The access tally and the heap trial must still apply to the present sources without fuzz."""

    @unittest.skipUnless(shutil.which("patch"), "patch is not installed")
    def test_patches_apply_to_the_present_sources(self):
        for name in ("count.patch", "sift.patch"):
            with self.subTest(name=name), TemporaryDirectory() as tmp:
                for source in ("resident.rs", "radix.rs"):
                    shutil.copyfile(resident.ROOT / source, Path(tmp) / source)
                run = subprocess.run(["patch", "-s", "-F", "0"], input=(resident.ROOT / name).read_bytes(),
                                     cwd=tmp, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
                self.assertEqual(run.returncode, 0, run.stdout)


class FourQuarterRecords(unittest.TestCase):
    pins = {
        "paired.csv": "f99655ef62276f6e2942dcfcce0ece4a44a20badbf78f3068a25170d78bec8f8",
        "repeat.csv": "b11045fb1fb67684d02bdd9c34f212bf466771fd8faa85fa7dd28de1587a9450",
    }

    @classmethod
    def setUpClass(cls):
        cls.data = {name: (resident.ROOT / "candidate" / name).read_bytes() for name in cls.pins}
        cls.groups = {}
        for name, data in cls.data.items():
            header, *lines = data.decode("ascii").splitlines()
            fields = header.split(",")
            for line in lines:
                row = resident.decode(line, fields)
                cls.groups.setdefault((name, row["m"], row["case"]), []).append(row)

    def test_frozen_inputs_and_repeated_work(self):
        for name, digest in self.pins.items():
            self.assertEqual(sha256(self.data[name]).hexdigest(), digest, name)
        self.assertEqual(len(self.groups), 32)
        seeds = [0x12345678 ^ ((i * 0x7f4a7c15) & 0xffffffff) for i in range(6, 42)]
        work = ("pair", "seed", "n", "route", "probes", "wrap", "moves", "prefix")
        for m, _, _ in resident.PROFILES:
            for case in resident.CASES:
                first, repeat = (self.groups[name, m, case] for name in self.pins)
                self.assertEqual([r["pair"] for r in first], list(range(36)))
                self.assertEqual([r["seed"] for r in first], seeds)
                for field in work:
                    self.assertEqual([r[field] for r in first], [r[field] for r in repeat], (m, case, field))

    @staticmethod
    def savings(rows, baseline):
        split = median(r["split_ns"] for r in rows)
        return round(100 * (1 - split / median(r[baseline] for r in rows)), 2)

    @staticmethod
    def hits(rows):
        return [r for r in rows if 10 * r["split_ns"] <= 3 * r["radix_ns"]]

    def test_full_random_medians_and_paired_outcomes(self):
        pairs, hits, losses = [], [], []
        for name, m, original, radix, count in (
                ("paired.csv", 30208, 22.36, 68.63, 6), ("repeat.csv", 30208, 21.80, 69.03, 5),
                ("paired.csv", 120832, 24.45, 68.50, 17), ("repeat.csv", 120832, 24.39, 68.52, 17)):
            rows = self.groups[name, m, "random"]
            self.assertEqual(self.savings(rows, "original_ns"), original, (name, m))
            self.assertEqual(self.savings(rows, "radix_ns"), radix, (name, m))
            reached = self.hits(rows)
            self.assertEqual(len(reached), count, (name, m))
            pairs.extend(rows)
            hits.extend(reached)
            losses.extend((name, m, r["pair"], r["split_ns"], r["original_ns"])
                          for r in rows if r["split_ns"] > r["original_ns"])
        self.assertEqual(len(pairs), 144)
        self.assertTrue(all(r["split_ns"] < r["radix_ns"] for r in pairs))
        self.assertEqual(len(hits), 45)
        self.assertEqual(sum(r["wrap"] > 0 for r in hits), 44)
        self.assertEqual(losses, [("paired.csv", 30208, 12, 108208, 103875)])

    def test_da_full_random_by_wrap(self):
        for name, zero, nonzero in (("paired.csv", 67.71, 74.58), ("repeat.csv", 67.98, 74.53)):
            rows = self.groups[name, 120832, "random"]
            for wrapped, expected in ((False, (19, 0, zero)), (True, (17, 17, nonzero))):
                group = [r for r in rows if bool(r["wrap"]) == wrapped]
                self.assertEqual((len(group), len(self.hits(group)), self.savings(group, "radix_ns")),
                                 expected, (name, wrapped))


if __name__ == "__main__":
    unittest.main()
