"""The rehearsal's host log, independent of the tools, game and GPU."""
import io
import subprocess
import sys
import threading
import types
import unittest

from unittest import mock

import prepare
from rehearse import Host, faults


def served(*lines):
    host = Host.__new__(Host)
    host.served = []
    host.process = types.SimpleNamespace(stderr=io.StringIO("\n".join(lines)))
    host.read()
    return host.take()


class Rehearsal(unittest.TestCase):
    def test_nonpositive_cap_refused_before_touching_the_output(self):
        for cap in ["0", "-1"]:
            with mock.patch.object(sys, "argv", ["prepare.py", "--cap", cap]), mock.patch.object(
                sys, "stderr", io.StringIO()
            ) as error, self.assertRaises(SystemExit):
                prepare.main()
            self.assertIn("--cap must be positive", error.getvalue())

    @staticmethod
    def host_at_shutdown(after_eof):
        host = Host.__new__(Host)
        host.served = []
        host.process = subprocess.Popen(
            [sys.executable, "-c", "import sys, time; sys.stdin.read(); " + after_eof],
            stdin=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        host.reader = threading.Thread(target=host.read, daemon=True)
        host.reader.start()
        return host

    def test_shutdown_waits_for_the_last_reply_before_the_next_launch(self):
        response = "GET /packs/a bytes=1024-3071 206 2048 bytes (total 2048)"
        host = self.host_at_shutdown(f"time.sleep(0.05); print({response!r}, file=sys.stderr)")
        host.stop()
        self.assertEqual(host.take()["blocks"], 2048)
        self.assertEqual(host.take()["requests"], 0)

    @mock.patch("rehearse.STOP_LIMIT", 0.25)
    def test_shutdown_kills_and_reports_a_stuck_host(self):
        host = self.host_at_shutdown("time.sleep(15)")
        with self.assertRaisesRegex(SystemExit, "timed out at shutdown"):
            host.stop()
        self.assertIsNotNone(host.process.poll())
        self.assertFalse(host.reader.is_alive())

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
