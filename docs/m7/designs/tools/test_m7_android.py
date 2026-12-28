"""Offline controls for the D20 APK fixture. No SDK or Java required."""
from pathlib import Path
import os
import struct
import sys
import tempfile
import unittest
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile, ZipInfo

if __package__:
    from .android import split_alignment as probe
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from android import split_alignment as probe


class AndroidSplitTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name) / "fixture.apk"

    def fixture(self, offset=812, payload=bytes(65536), method=ZIP_STORED):
        info = ZipInfo(probe.CAMPAIGN)
        pad = offset - 30 - len(info.filename) - 4
        info.extra = struct.pack("<HH", 0xFFDE, pad) + bytes(pad)
        with ZipFile(self.path, "w") as apk:
            apk.writestr(info, payload, compress_type=method)
            info.extra = b""  # Local padding absent from the central directory.

    def test_local_data_start(self):
        for offset in (812, 16384):
            self.fixture(offset)
            expected = {probe.CAMPAIGN: offset}
            self.assertEqual(probe.inspect(self.path, expected), expected)
            with self.assertRaisesRegex(ValueError, "measured"):
                probe.inspect(self.path, {probe.CAMPAIGN: offset + 4})

    def test_payload_identity_and_presence(self):
        for payload in (bytes(65535), bytes(65535) + b"\x01"):
            self.fixture(payload=payload)
            with self.assertRaisesRegex(ValueError, "payload changed"):
                probe.inspect(self.path, {probe.CAMPAIGN: 812})
        self.fixture()
        with self.assertRaisesRegex(ValueError, "measured"):
            probe.inspect(self.path, {probe.BASE: 760, probe.CAMPAIGN: 812})

    def test_compression_and_local_method(self):
        self.fixture(method=ZIP_DEFLATED)
        with self.assertRaisesRegex(ValueError, "STORED"):
            probe.inspect(self.path, {probe.CAMPAIGN: 812})
        self.fixture()
        with self.path.open("r+b") as raw:
            raw.seek(8)
            raw.write(struct.pack("<H", ZIP_DEFLATED))
        with self.assertRaisesRegex(ValueError, "STORED"):
            probe.inspect(self.path, {probe.CAMPAIGN: 812})

    def test_aligned_module_and_split_control(self):
        module = self.path.with_suffix(".zip")
        with ZipFile(self.path, "w") as proto:
            proto.writestr("AndroidManifest.xml", b"manifest")
            proto.writestr("resources.pb", b"resources")
        probe.build_module(self.path, module)
        offsets = probe.inspect(module, probe.MODULE)
        self.assertTrue(all(value % 16384 == 0 for value in offsets.values()))
        self.assertEqual(len(probe.SPLITS), 4)
        for name, entries in probe.SPLITS.items():
            residues = {key: value % 16384 for key, value in entries.items()}
            if "master" in name:
                self.assertEqual(residues, {probe.BASE: 760, probe.CAMPAIGN: 812})
            else:
                self.assertEqual(residues, {probe.LIB: 0})
            self.assertTrue(all(value % 4 == 0 for value in entries.values()))

    def test_only_explicit_runtime_jars(self):
        jar = self.path.with_suffix(".jar")
        jar.touch()
        self.assertEqual(probe.bundletool_args(None, str(jar))[1], str(jar.resolve()))
        for entry in ("", str(jar.parent), str(jar.parent / "*")):
            with self.assertRaises((ValueError, OSError)):
                probe.bundletool_args(None, str(jar) + os.pathsep + entry)


if __name__ == "__main__":
    unittest.main()
