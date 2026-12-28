"""Small synthetic archives exercise the same readers as the pinned Git trees."""
from hashlib import sha256
import os
from pathlib import Path
import struct
import subprocess
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_replays as audit
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_replays as audit


def recording(version=1, ticks=62, actions=b"\x3e\0", actors=1):
    header = struct.pack("<8sIIQIQQIB", b"SREPLAY\0", version, 1, 7, actors, 1000000, 9, ticks, 1)
    commands = struct.pack("<IIBI", 1, ticks, 6, 2) if version == 2 else b""
    return header + b"x" + commands + actions + b"trailer!"


class TerminalCaptureTests(unittest.TestCase):
    data = Path(__file__).with_name("g1_terminal_arm64.txt").read_bytes()

    def test_pinned_probe_and_capture(self):
        audit.check_terminal()
        with patch.object(audit, "TERMINAL_SOURCE", "0" * 64), self.assertRaisesRegex(ValueError, "g1_terminal.rs"):
            audit.check_terminal()
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            audit.validate_terminal(self.data.rstrip(b"\n"))

    def test_require_all_cases_columns_and_terminal_effects(self):
        lines = self.data.splitlines(keepends=True)
        fields = lines[1].split()
        for bad, diagnostic in (
            (lines[1:], "header"), (lines[:-1], "six"), (lines + lines[1:2], "six"),
            ([lines[0], lines[2], *lines[2:]], "v2 at tick 0"),
        ):
            with self.subTest(diagnostic=diagnostic), self.assertRaisesRegex(ValueError, diagnostic):
                audit.validate_terminal(b"".join(bad))
        for row, diagnostic in (
            (fields[:-1], "record"), (fields + [fields[-1]], "record"),
            (fields[:2] + [b"80"] + fields[3:], "record"),
            (fields[:3] + [b"0"] + fields[4:], "record"),
            (fields[:5] + [fields[8]] + fields[6:], "state"),
            (fields[:7] + [fields[6], fields[8]], "state"),
            (fields[:8] + [fields[4]], "state"),
            (fields[:6] + [fields[7], fields[6], fields[8]], "tables"),
        ):
            with self.subTest(row=row), self.assertRaisesRegex(ValueError, diagnostic):
                audit.validate_terminal(self.data.replace(lines[1], b" ".join(row) + b"\n"))


class CrossedTests(unittest.TestCase):
    name = "nature-encounter.sreplay"

    def setUp(self):
        files = {f"case-{n}.sreplay": recording() for n in range(51)}
        files.update({name: name.encode() for name in audit.TRAILS})
        actions = b"".join(struct.pack("<BBIHbb", 1, 1, 1, 1 + i % 2, 0, 0) for i in range(100))
        idle = b"\x01\0"
        data = recording(ticks=103, actions=idle + actions[:500] + idle + actions[500:] + idle)
        self.old, self.new = files.copy(), files.copy()
        for archive, tables, trailer in ((self.old, 0xc97255125cb01568, b"previous"),
                                         (self.new, 0xbf73feacbbc01562, b"new hash")):
            archive[self.name] = data[:36] + struct.pack("<Q", tables) + data[44:-8] + trailer

    def test_only_tables_and_trailer_change_in_one_recording(self):
        audit.check_recordings(self.old, self.new)
        for old, new in ((self.new, self.old), (self.old, self.old),
                         (self.old, dict(self.new, extra=b"")), (self.old, {})):
            with self.assertRaises(ValueError):
                audit.check_recordings(old, new)
        new = self.new[self.name]
        for pos in (0, 35, 36, 43, 44, len(new) - 9):
            changed = new[:pos] + bytes([new[pos] ^ 1]) + new[pos + 1:]
            with self.subTest(pos=pos), self.assertRaises(ValueError):
                audit.check_recordings(self.old, {**self.new, self.name: changed})
        for name, data in (("case-1.sreplay", b"other"), (self.name, new[:-1]),
                           (self.name, new[:-8] + self.old[self.name][-8:])):
            with self.assertRaises(ValueError):
                audit.check_recordings(self.old, {**self.new, name: data})

    def test_line77_tables_need_their_own_revision(self):
        new = self.new[self.name]
        line77 = {**self.new, self.name: new[:36] + struct.pack("<Q", audit.LINE77_TABLES) + new[44:]}
        audit.check_recordings(self.old, line77, audit.LINE77_TABLES)
        for later, tables in ((line77, audit.LATER_TABLES), (self.new, audit.LINE77_TABLES)):
            with self.assertRaises(ValueError):
                audit.check_recordings(self.old, later, tables)

    def test_directional_rejection_only_and_no_mutation(self):
        def run(cmd, **kwargs):
            runner, action, source_flag, source, out_flag, output, only, name = cmd
            self.assertEqual((runner, action, source_flag, out_flag, only, name),
                             ("runner", "check", "--dir", "--out", "--replay", "nature-encounter"))
            self.assertEqual(Path(kwargs["cwd"]), source.parent)
            self.assertEqual(output.parent, source.parent)
            self.assertEqual({p.name: p.read_bytes() for p in source.iterdir()}, files)
            output.mkdir()
            trail = f"checksums.{host}.txt"
            if mode == "linked":
                os.link(source / trail, output / trail)
            else:
                (output / trail).write_bytes(files[trail] if mode != "changed" else b"other")
            if mode == "edited":
                (source / self.name).write_bytes(b"edited")
            old, new = "c97255125cb01568", "bf73feacbbc01562"
            if (files is self.new) != (mode == "swapped"):
                old, new = new, old
            log = (
                "FAILED nature-encounter: the move data, controller setup or collision world changed "
                f"since this replay was recorded (hash {old}, now {new}), so it would run a different "
                "fight: re-record it with `cargo xtask replay --update`, then review what moved\n\n"
                f"This run's values are in {output / trail}, as the whole file should be, and CI uploads that directory.\n"
                "To take them on a machine of this architecture: cargo xtask replay --update\n"
                "To take them from a CI run, as x86-64's come from Linux:\n"
                "    gh run download <run> -n replay-checksums-ubuntu-24.04 -D <dir>\n"
                f"    copy <dir>/{trail} to tests/replays/{trail}, and commit it\n\n"
                f"1 failures on {host}\n")
            log = {"extra": "FAILED other\n" + log, "partial": "ok other\n" + log,
                   "reason": log.replace("collision world", "something else"),
                   "carriage": log.replace("\n", "\r", 1),
                   "count": log.replace("1 failures", "2 failures"),
                   "host": log.replace(f"on {host}", "on other")}.get(mode, log)
            return subprocess.CompletedProcess(cmd, {"success": 0, "crash": -9}.get(mode, 1),
                                               b"extra" if mode == "stdout" else b"", log.encode())

        for host, files in zip(audit.HOSTS, (self.old, self.new)):
            for mode in ("good", "changed", "linked", "edited", "swapped", "extra", "partial", "reason",
                         "count", "host", "success", "crash", "stdout", "carriage"):
                with self.subTest(mode=mode, host=host), patch.object(audit.subprocess, "run", side_effect=run) as proc:
                    if mode == "good":
                        audit.check_crossed(files, "runner", {}, host)
                    else:
                        with self.assertRaises(ValueError):
                            audit.check_crossed(files, "runner", {}, host)
                    self.assertFalse(proc.call_args.args[0][3].parent.exists())


class ArchiveTests(unittest.TestCase):
    def setUp(self):
        names = sorted(audit.DIFFERENCES | {f"test-{n}" for n in range(48)})
        self.files = {f"{name}.sreplay": recording(1 if i < 39 else 2) for i, name in enumerate(names)}
        for host in audit.HOSTS:
            lines = [f"architecture {host}"]
            for name in names:
                # The four trails differ at an intermediate tick alone.
                low = "ffff" if host == "aarch64" and name in audit.DIFFERENCES else "0000"
                lines.extend((f"replay {name} 62", "0 0000000000000000",
                              "60 1111111111111111 " + "1234" * 59, f"62 2222222222222222 {low}"))
            self.files[f"checksums.{host}.txt"] = "\n".join(lines).encode()
        self.digest = sha256(b"".join(name.encode() + b"\0" + sha256(data).digest()
                                      for name, data in sorted(self.files.items()))).hexdigest()

    def test_archived_names_are_not_scenario_ids(self):
        self.assertEqual(audit.validate(self.files, self.digest, scenario_count=1), 52 * 62)
        with self.assertRaisesRegex(ValueError, "52 distinct scenario IDs, found 1"):
            audit.validate(self.files, self.digest, scenario_count=52)

    def test_exact_inputs_and_both_trails_include_all_bytes(self):
        self.assertEqual(audit.validate(self.files, self.digest), 52 * 62)
        for name, old, new in (
            ("arena-waves.sreplay", b"trailer!", b"trailer?"),
            ("arena-waves.sreplay", b"\x07", b"\x08"),
            ("checksums.aarch64.txt", b"ffff", b"fffe"),
            ("checksums.x86_64.txt", b"1111111111111111", b"1111111111111110"),
        ):
            bad = self.files.copy()
            bad[name] = bad[name].replace(old, new, 1)
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "SHA-256"):
                audit.validate(bad, self.digest)

    def test_names_and_architecture_differences(self):
        bad = self.files.copy()
        bad["renamed.sreplay"] = bad.pop("test-1.sreplay")
        with self.assertRaisesRegex(ValueError, "expected aarch64 trail"):
            audit.validate(bad, self.digest)
        bad = self.files.copy()
        key = "checksums.aarch64.txt"
        bad[key] = bad[key].replace(b"ffff", b"0000", 1)
        with self.assertRaisesRegex(ValueError, "architecture differences"):
            audit.validate(bad, self.digest)

    def playback_log(self, host):
        return "".join(f"ok {name[:-8]}: 62 ticks, ends at 2222222222222222, "
                       "0 allocations in the step, mean step 0.1 µs, longest 0.2 µs\n"
                       for name in sorted(self.files) if name.endswith(".sreplay")) + (
                           f"52 replays reach their checksums on {host}\n")

    def test_playback_requires_each_result_and_the_actual_trail(self):
        for host in audit.HOSTS:
            data = self.files[f"checksums.{host}.txt"]
            log = self.playback_log(host)
            audit.check_playback(self.files, host, data, log)
            for before, after in (("ok arena-waves", "ok arena-captain"), ("62 ticks", "61 ticks"),
                                  ("2222222222222222", "2222222222222220"), ("0 alloc", "1 alloc"),
                                  ("52 replays", "51 replays"), ("mean step", "mean"), (host, "other")):
                with self.subTest(before=before, host=host), self.assertRaises(ValueError):
                    audit.check_playback(self.files, host, data, log.replace(before, after, 1))
            with self.assertRaises(ValueError):
                audit.check_playback(self.files, host, data.replace(b"1234", b"1230", 1), log)
            with self.assertRaises(ValueError):
                audit.check_playback(self.files, host, data, "".join(log.splitlines(True)[1:]))

    def test_native_report_lines_and_step_duration_consistency(self):
        host = "aarch64"
        data = self.files[f"checksums.{host}.txt"]
        log = self.playback_log(host)
        # Equal rounded durations are valid. No performance threshold applies.
        audit.check_playback(self.files, host, data, log.replace("0.1", "0.2"))
        audit.check_playback(self.files, host, data, log.replace("0.1", "99999.9").replace("0.2", "100000.0"))
        for old, new in (("0.1", "0.3"), ("0.2", "00.2"), ("\n", "\v"), ("\n", "\u2028"), ("aarch64\n", host)):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                audit.check_playback(self.files, host, data, log.replace(old, new, 1))
        empty = b"architecture aarch64\n"
        with self.assertRaisesRegex(ValueError, "summary"):
            audit.check_playback({"checksums.aarch64.txt": empty}, host, empty,
                                 "0 replays reach their checksums on aarch64\n")

    def test_playback_isolated_disjoint_and_fails_on_mutation_or_incomplete_output(self):
        host = "aarch64"
        trail = f"checksums.{host}.txt"
        for mode in ("good", "no output", "wrong trail", "linked", "edited", "directory", "failure", "extra",
                     "crlf", "carriage"):
            def run(cmd, **kwargs):
                runner, action, source_flag, source, out_flag, output = cmd
                self.assertEqual((runner, action, source_flag, out_flag), ("runner", "check", "--dir", "--out"))
                self.assertTrue(source.is_dir() and source.parent == output.parent)
                self.assertEqual(self.files, {f.name: f.read_bytes() for f in source.iterdir()})
                if mode != "no output":
                    output.mkdir()
                    if mode == "linked":
                        os.link(source / trail, output / trail)
                    else:
                        (output / trail).write_bytes(self.files[trail] if mode != "wrong trail" else b"bad")
                if mode == "edited":
                    (source / "test-1.sreplay").write_bytes(b"changed")
                if mode == "directory":
                    (source / "test-1.sreplay").unlink()
                    (source / "test-1.sreplay").mkdir()
                if mode == "extra":
                    (output / "extra").touch()
                ending = {"crlf": "\r\n", "carriage": "\r"}.get(mode, "\n")
                log = self.playback_log(host).replace("\n", ending)
                return subprocess.CompletedProcess(cmd, int(mode == "failure"), b"", log.encode())

            with self.subTest(mode=mode), patch.object(audit.subprocess, "run", side_effect=run) as process:
                if mode in ("good", "crlf"):
                    self.assertEqual(audit.playback(self.files, "runner", {}),
                                     (host, sha256(self.files[trail]).hexdigest()))
                else:
                    with self.assertRaises(ValueError):
                        audit.playback(self.files, "runner", {})
                self.assertFalse(process.call_args.args[0][3].parent.exists())

    def test_checkpoint_cadence_width_and_final_tick(self):
        source = self.files["checksums.aarch64.txt"].split(b"replay arena-waves")[0]
        ticks = {"arena-captain": 62}
        self.assertEqual(len(audit.trails(source, "aarch64", ticks)["arena-captain"]), 3)
        self.assertEqual(audit.trails(source.replace(b"\n", b"\r\n"), "aarch64", ticks),
                         audit.trails(source, "aarch64", ticks))
        for old, new in ((b"aarch64", b"x86_64"), (b"\n60 ", b"\n59 "), (b"1234", b"123"),
                         (b"\n", b"\v"), (b"\n", b"\r"),
                         (b"1111111111111111", b"FFFFFFFFFFFFFFFF"), (b" 62\n", b" 63\n"),
                         (b"62 2222222222222222 ffff", b""), (b" ffff", b" ffff0000")):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                audit.trails(source.replace(old, new, 1), "aarch64", ticks)

    def test_header_command_and_canonical_actions(self):
        command = recording(2)
        self.assertEqual(audit.replay(command), (2, 62))
        for bad in (recording(3), recording(actors=4097), recording(ticks=864001),
                    command[:54] + b"\x3f" + command[55:], command[:58] + b"\x07" + command[59:],
                    command[:59] + b"\x03" + command[60:]):
            with self.assertRaises(ValueError):
                audit.replay(bad)
        for body in (b"", b"\0\0", b"\xbe\0\0", b"\x3e\0\0", b"\x1f\0\x1f\0", b"\x3e\x09",
                     b"\x3e\x01" + struct.pack("<IHbb", 1, 1, 0, -128)):
            with self.subTest(body=body), self.assertRaises(ValueError):
                audit.replay(recording(actions=body))

    def test_git_tree_rejects_nonfiles_and_incomplete_batches(self):
        oid = b"a" * 40
        listing = b"".join(b"100644 blob %s %d\t%s\0" % (oid, len(data), name.encode())
                           for name, data in self.files.items())
        batch = b"".join(b"%s blob %d\n%s\n" % (oid, len(data), data) for data in self.files.values())
        for tree, payload in ((listing.replace(b"100644", b"120000", 1), batch),
                              (listing.replace(b"arena-waves.sreplay", b"extra.txt"), batch),
                              (listing, batch[:-1]), (listing, batch + b"junk")):
            with patch.object(audit.subprocess, "check_output", side_effect=[tree, payload]), \
                    self.assertRaises(ValueError):
                audit.archive(".", "b" * 40)


if __name__ == "__main__":
    unittest.main()
