"""D7 native mirror evidence. All tests are offline and skip native builds."""
from contextlib import redirect_stderr, redirect_stdout
import gzip
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from .jolt import mirror
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from jolt import mirror


class MirrorCapture(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.raw = mirror.read_samples()

    def test_two_capture_report(self):
        captures = []
        for path in (None, mirror.HERE / "mirror-repeat.csv.gz"):
            with redirect_stdout(StringIO()) as out:
                mirror.summarize(mirror.read_samples(path))
            captures.append([line.split() for line in out.getvalue().splitlines()[1:]])
        report = (mirror.HERE.parents[1] / "m7-optimization.md").read_text(encoding="utf-8")
        section = report.split('<a id="mirror-timing"></a>', 1)[1].split('<a id=', 1)[0]
        rows = [line for line in section.splitlines() if line.startswith("|")][2:]
        self.assertEqual(len(rows), len(mirror.PROFILES))
        for row, first, second in zip(rows, *captures):
            def elapsed(item):
                return " → ".join(f"{int(t):,}" for t in item[2].split("/"))
            change = f"{first[5]}% / {second[5]}%".replace("-", "−")
            self.assertTrue(row.endswith(f"| {elapsed(first)} | {elapsed(second)} | {change} |"), row)

    def test_offline_ranks_include_losses(self):
        with patch.object(mirror, "capture") as build, redirect_stdout(StringIO()) as out:
            mirror.main([])
            build.assert_not_called()
        *lines, note = out.getvalue().splitlines()[1:]
        self.assertIn("current sample4 writes 4 of 64 actors", note)
        rows = [line.split() for line in lines]
        self.assertEqual([row[0] for row in rows], list(mirror.PROFILES))
        self.assertEqual(rows[1][1:6], ["1917/334", "2084/417", "2125/458", "3125/500", "80.0"])
        self.assertEqual(rows[5][2], "4000/4042")
        self.assertEqual(rows[5][5], "-1.0")
        self.assertEqual(mirror.quantile(range(1, 8193), 95), 7783)

    def test_current_work_differs_only_in_sample4(self):
        current = mirror.retained_work().splitlines()
        for path in (None, mirror.HERE / "mirror-repeat.csv.gz"):
            retired = mirror.work(mirror.read_samples(path)).splitlines()
            self.assertEqual(len(retired), len(current))
            changed = [(old, new) for old, new in zip(retired, current) if old != new]
            self.assertEqual([(old[:19], new[:18]) for old, new in changed], [("sample4,64,64,64,10", "sample4,64,64,4,10")])
            self.assertEqual(changed[0][0].split(",")[4:], changed[0][1].split(",")[4:])
        moved = {row.split(",")[0]: int(row.split(",")[3]) for row in current[1:]}
        self.assertEqual(moved, {**{name: writes for name, (_, writes) in mirror.PROFILES.items()}, "sample4": 4})
        with patch.object(mirror, "WRITES", "0" * 64), self.assertRaisesRegex(ValueError, "mirror-writes.csv"):
            mirror.retained_work()

    def test_reject_noncanonical_records_and_inconsistent_counts(self):
        first = b"stationary24,0,0,1209,334,24,0,3\n"
        for old, bad in ((b"24,0,0,", b"24,0,1,"), (b"1209", b"0"), (b"334", b"+1"),
                         (b"334", b"1_1"), (b"334", b"9223372036854775808"),
                         (b",24,0,3", b",24,1,3"), (b",24,0,3", b",24,0,25")):
            with self.subTest(value=bad), self.assertRaisesRegex(ValueError, "stationary24,0,0"):
                mirror.summarize(mirror.HEADER + first.replace(old, bad))
        with self.assertRaisesRegex(ValueError, "stationary24,1,0"):
            mirror.summarize(self.raw.replace(first, first[:-2] + b"4\n", 1))
        for data in (self.raw[1:], self.raw[:-1], self.raw + b"\n"):
            with self.assertRaises(ValueError):
                mirror.summarize(data)

    def test_dirty_mask_sample4_accepted_and_mixed_rejected(self):
        # Live mirror.cpp with DirtyMask128 writes 4/64 actors on sample4 instead of 64/64.
        lines = []
        for line in self.raw.splitlines(keepends=True):
            if line.startswith(b"sample4,"):
                lines.append(line.replace(b",64,64,", b",64,4,", 1))
            else:
                lines.append(line)
        dirty_sample4 = b"".join(lines)
        with redirect_stdout(StringIO()) as out:
            mirror.summarize(dirty_sample4)
        self.assertIn("sample4", out.getvalue())
        with redirect_stdout(StringIO()):
            mirror.summarize(dirty_sample4, dirty_mask=True)
        with self.assertRaisesRegex(ValueError, "sample4,0,0"):
            mirror.summarize(dirty_sample4, dirty_mask=False)
        # Mixing 4 and 64 writes within sample4 must still be rejected.
        mixed = dirty_sample4.replace(b"sample4,0,1,", b"sample4,0,1,", 1)
        idx = mixed.index(b"sample4,0,1,")
        end = mixed.index(b"\n", idx) + 1
        bad_row = mixed[idx:end].replace(b",64,4,", b",64,64,", 1)
        with self.assertRaisesRegex(ValueError, "sample4,0,1"):
            mirror.summarize(mixed[:idx] + bad_row + mixed[end:])

    def test_corrupt_archive_or_changed_reference(self):
        with TemporaryDirectory() as work, patch.object(mirror, "HERE", Path(work)):
            ref = Path(work, "mirror.csv.gz")
            ref.write_bytes(gzip.compress(b"test")[:-1])
            with self.assertRaisesRegex(ValueError, "gzip"):
                mirror.read_samples()
            ref.write_bytes(gzip.compress(self.raw.replace(b"1209", b"1210", 1), mtime=0))
            with self.assertRaisesRegex(ValueError, "mirror.csv SHA-256"):
                mirror.read_samples(ref)
            ref.write_bytes(gzip.compress(self.raw, mtime=0))
            Path(work, "mirror.cpp").touch()
            with self.assertRaisesRegex(ValueError, "mirror.cpp SHA-256"):
                mirror.read_samples()

    def test_fail_before_build_and_never_clobber(self):
        with patch.object(mirror.platform, "system", return_value="Darwin"), \
                patch.object(mirror.platform, "machine", return_value="arm64"), \
                patch.object(mirror.subprocess, "run") as launch:
            with self.assertRaisesRegex(ValueError, "source archive SHA-256"):
                mirror.capture(mirror.HERE / "mirror.csv.gz")
            launch.assert_not_called()
        with TemporaryDirectory() as work, patch.object(mirror, "capture") as build:
            source = Path(work, "archive")
            source.write_bytes(b"original")
            target = Path(work, "new.csv.gz")
            capture = ["--archive", str(source)]
            for args in (capture, [str(source), *capture], ["--probe", str(source)]):
                with redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                    mirror.main(args)
            build.assert_not_called()
            self.assertEqual(source.read_bytes(), b"original")
            build.return_value = b"invalid"
            with redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                mirror.main([str(target), *capture])
            self.assertFalse(target.exists())

            def concurrent_write(_):
                target.write_bytes(b"other capture")
                return self.raw

            build.side_effect = concurrent_write
            with redirect_stdout(StringIO()), redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                mirror.main([str(target), *capture])
            self.assertEqual(target.read_bytes(), b"other capture")


if __name__ == "__main__":
    unittest.main()
