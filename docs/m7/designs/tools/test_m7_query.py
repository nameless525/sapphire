"""Reference capture integrity, native offsets and D1 nearest ranks."""
from contextlib import redirect_stdout
import gzip
from hashlib import sha256
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_query as query
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_query as query


class PhysicsCapture(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.archive = query._read(query.HERE / "raw.csv.gz")
        cls.raw = query._reference()

    def test_reference_and_all_21_nearest_rank_rows(self):
        self.assertEqual(self.archive[4:8], bytes(4))
        with redirect_stdout(StringIO()) as output:
            query.main([])
        lines = output.getvalue().splitlines(keepends=True)
        ranks = "".join(lines[2:24]).encode("ascii")
        # SHA-256 of the independently retained ranks.csv from the measurement.
        self.assertEqual(sha256(ranks).hexdigest(),
                         "33e9be0ea9b70c8caa50d9993aceccf4da3f6bd7ba0fcd1277a201a8e40600c6")
        self.assertIn("p95 47083..66667  p99 53667..375625  max 87125..46749584", lines[-3])

    def test_recompute_native_console_with_distinct_p99_convention(self):
        rounds = query._rounds(self.raw)
        self.assertEqual(rounds[3, 0][1979], 130875)
        self.assertIn("quietest round, 3: median 24.00, p99 151.96",
                      query._native_summary(rounds, 0))
        with patch.object(query, "_native_summary", return_value="bad"):
            with self.assertRaisesRegex(ValueError, "console summary"):
                query.check()

    def test_new_csv_sorts_each_round_and_skips_archive_pins(self):
        first = b"".join(f"1,0,{tick},{2200-tick}\n".encode() for tick in range(200, 2200))
        raw = self.raw.splitlines(keepends=True)[0] + first + self.raw[self.raw.index(b"1,28,200,"):]
        with TemporaryDirectory() as work, patch.object(query, "HERE", Path(work)):
            csv = Path(work, "raw.csv")
            csv.write_bytes(raw)
            rows = query.check(csv)
            self.assertEqual(rows[1, 0], (1900, 1980, 2000))
            self.assertEqual(rows[1, 28], (47708, 61417, 22176875))
            csv.write_bytes(b"x" * (query.LIMIT + 1))
            with self.assertRaisesRegex(ValueError, "at most"):
                query.check(csv)

    def test_reject_missing_extra_reordered_and_malformed_records(self):
        header, first, second, rest = self.raw.split(b"\n", 3)
        for bad in (second, b"1,0,199,1", b"1,28,200,1", b"2,0,200,1", b"1,0,200,0",
                    b"1,0,200,-1", b"1,0,200,1.0", b"1,0,200,2,3", b"1,0,200," + b"9" * 29):
            with self.subTest(record=bad), self.assertRaises(ValueError):
                query._rounds(b"\n".join((header, bad, second, rest)))
        for raw in (self.raw[1:], self.raw[:-1], self.raw + b"\n"):
            with self.assertRaises(ValueError):
                query._rounds(raw)

    def test_preserve_every_sample_and_both_sidecars(self):
        changed = self.raw.replace(b"1,0,200,53166\n", b"1,0,200,53167\n", 1)
        original = query._read
        for name, data in (("raw.csv.gz", gzip.compress(changed)), ("raw.csv.gz", self.archive[:-1]),
                           ("capture.txt", b""), ("capture.patch", b"")):
            def read(path):
                return data if path.name == name else original(path)

            with self.subTest(name=name), patch.object(query, "_read", read):
                with self.assertRaises(ValueError):
                    query.check()


if __name__ == "__main__":
    unittest.main()
