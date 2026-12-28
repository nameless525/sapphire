"""Offline evidence accounting. The optional ARM64 rerun lives under archive/."""
from pathlib import Path
from struct import pack
import sys
import unittest
from unittest.mock import patch

if __package__:
    from .archive import m7_archive as probe
    from . import test_m7_handoff as replay
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from archive import m7_archive as probe
    import test_m7_handoff as replay


class ArchiveTests(unittest.TestCase):
    def test_capture_and_inputs(self):
        reports = probe.check()
        vectors = probe.vectors()
        self.assertEqual(len(vectors), 761)
        # Cross-check native BLAKE3 against the independent one-chunk implementation.
        framed = b"".join(pack("<Q", b - a) + vectors[a:b]
                          for a, b in ((0, 293), (293, 561), (561, 761)))
        root = replay.short_root(framed).hex()
        legacy = {}
        for name, data in reports.items():
            lines = data.decode("ascii").splitlines()
            self.assertEqual(lines[0].split()[:4], ["incompressible", "65550", "bound", "65824"])
            self.assertEqual(lines[3], "M6 aarch64 52 files 163192 compressed 40375 actors 41855 commands 23")
            rows = {line.split()[0]: line.split()[1:] for line in lines[2:] if not line.startswith("M6 ")}
            self.assertEqual(rows["handoff"][-1], root)
            for label, count, size, frames, level1 in [
                    ("handoff", 3, 761, 3, 636),
                    ("G1-model", 90558, 43*90558 + 15*41855 + 10*23, 96,
                     1145958 if name == "historical" else 1146086),
                    ("neutral", replay.LIMIT, 200 + replay.LIMIT*43, 567, 9423974),
                    ("event", 65536, 200 + 65536*107, 108, 4568562)]:
                self.assertEqual(list(map(int, rows[label][:4])), [count, size, frames, level1])
            legacy[name] = rows.pop("G1-model")
            if name == "historical":
                common = rows
            else:
                self.assertEqual(rows, common)
        self.assertNotEqual(legacy["historical"][-1], legacy["development"][-1])
        for key in ("SOURCE", "CAPTURE"):
            with patch.object(probe, key, "0"*64), self.assertRaisesRegex(ValueError, "SHA-256"):
                probe.check()

    def test_resealed_changed_high_digest(self):
        first = replay.segment(0, replay.TRACE[:2], 4)
        self.assertEqual(len(first), 293)
        row = bytearray(first[:-32])
        digest_end = 148 + 4 + len(replay.batch(replay.TRACE[0])) + 8
        self.assertEqual(digest_end, 206)
        row[digest_end-1] ^= 128
        bad = replay.seal(bytes(row))
        tail = replay.segment(2, replay.TRACE[2:], 15, bad[-32:], replay.TERMINAL)
        with self.assertRaisesRegex(ValueError, "closing digest"):
            replay.verify((bad, tail), replay.Manifest(tail[-32:]))

    def test_exact_boundaries(self):
        for raw, bound in ((1, 64), (65535, 65822), (65536, 65824), (65537, 65888),
                           (131072, 131648), (37152188, 37315460), (37152200, 37315472)):
            self.assertEqual(probe.framed_bound(raw), bound)
        self.assertEqual(probe.reservation([0], 31, 0)[0], 200)
        self.assertEqual(probe.reservation([replay.LIMIT, 432000], 31, 0)[0], 55728388)
        # Extra membership cut, same number of controls and terminal bytes.
        full = probe.reservation([replay.LIMIT], 95, 64)
        cut = probe.reservation([1, replay.LIMIT - 1], 95, 64)
        self.assertEqual(cut[0] - full[0], 188)
        self.assertEqual(cut[1], probe.framed_bound(188 + 107)
                         + probe.framed_bound(264 + 107*(replay.LIMIT - 1)))

    def test_soak_payloads(self):
        spans = [replay.LIMIT] * 87600
        self.assertEqual(probe.reservation(spans, 31, 0), (3254531668812, 3268834296012))
        self.assertEqual(probe.reservation(spans, 95, 0), (8098461268812, 8134052097612))
        with self.assertRaises(OverflowError):
            probe.reservation(spans, probe.U32_MAX, probe.U32_MAX)

    def test_reject_missing_caps_and_bad_extents(self):
        for counts in ([], [0, 1], [5, 0], [-1], [True], [replay.LIMIT + 1]):
            self.assertRaises(ValueError, probe.reservation, counts, 31, 0)
        for batch, terminal in ((None, 0), (30, 0), (31, None), (31, -1), (2**32, 0), (31, 2**32)):
            self.assertRaises(ValueError, probe.reservation, [1], batch, terminal)
        self.assertRaises(OverflowError, probe.framed_bound, probe.U64_MAX)

    def test_arbitrary_cut_budget(self):
        # Exhaust all 128 partitions of eight controls across frame boundaries.
        for mask in range(128):
            cuts = [0] + [i for i in range(1, 8) if mask & (1 << (i-1))] + [8]
            counts = [b-a for a, b in zip(cuts, cuts[1:])]
            for batch in (31, 16324, 65536, probe.U32_MAX):
                raw, coded = probe.reservation(counts, batch, 64)
                cap, stored = probe.cut_reservation(8, len(counts), batch, 64)
                self.assertEqual(cap, raw)
                self.assertLessEqual(coded, stored)
        for total, segments in [(0, 2), (8, 9), (864001, 1), (-1, 1)]:
            self.assertRaises(ValueError, probe.cut_reservation, total, segments, 31, 0)
        self.assertRaises(OverflowError, probe.cut_reservation, 75686400000, 87600,
                          probe.U32_MAX, probe.U32_MAX)


if __name__ == "__main__":
    unittest.main()
