"""The rehearsal's host log, independent of the tools, game and GPU."""
import io
import types
import unittest

from rehearse import Host, faults


def served(*lines):
    host = Host.__new__(Host)
    host.served = []
    host.process = types.SimpleNamespace(stderr=io.StringIO("\n".join(lines)))
    host.read()
    return host.take()


class Rehearsal(unittest.TestCase):
    def test_table_retries_are_table_traffic(self):
        log = served(
            "GET /packs/a bytes=0-255 206 256 bytes (total 256)",
            "GET /packs/a bytes=256-767 206 100 bytes (total 356)",
            "GET /packs/a bytes=256-767 206 512 bytes (total 868)",
        )
        self.assertEqual((log["tables"], log["blocks"]), (868, 0))

    def test_relaunch_requires_one_successful_manifest(self):
        phases = {"installed_packs": 1, "installed_bytes": 1024}
        patched = {
            "booted": {"updated": "true"},
            "served": {"blocks": 512, "refused": 0},
            "installed": {"packs": 1, "bytes": 1024},
            "warnings": [],
        }
        manifest = "GET /release.smanifest 200 600 bytes (total 600)"
        again = {"booted": {"updated": "false"}, "content": {"patched": "true"}, "warnings": []}
        for lines in [
            [manifest],
            [],
            [manifest, manifest],
            [manifest, "GET /files/a 206 9 bytes (total 609)"],
            ["GET /release.smanifest 404 0 bytes (total 0)"],
            ["GET /release.smanifest 200 0 bytes (total 0)"],
        ]:
            with self.subTest(lines=lines):
                again["served"] = served(*lines)
                self.assertEqual(not faults(phases, patched, again), lines == [manifest])


if __name__ == "__main__":
    unittest.main()
