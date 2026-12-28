"""Exercise the opt-in runner with real Python imports and mocked compiler drivers."""
import argparse
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import os
from pathlib import Path
import py_compile
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch

if __name__ == "__main__":
    sys.pycache_prefix = str(Path(__file__).resolve())

if __package__:
    from . import m7_native as native
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_native as native


DRIVER = Path(sys.executable).absolute()
CONTACT = b"\x10\0\0\0Z"
UNDO = b"B\1\0\0"
DENIED = b"invalid trace or replay mismatch\n"


def libtest_log(names):
    rows = [f"test {name} ... ok" for name in names]
    rows.append(f"test result: ok. {len(names)} passed; 0 failed; 0 ignored; "
                "0 measured; 0 filtered out; finished in 1.01s")
    return "\r\n".join(rows).encode()


def success(cmd, *, input, **kwargs):
    if "-o" in cmd:
        return subprocess.CompletedProcess(cmd, 0, b"", b"benign compiler diagnostic")
    if "--native" in cmd:
        rows = ([native.READBACK] if "--reader" in cmd else []) + [native.ORCHARD]
        return subprocess.CompletedProcess(cmd, 0, ("\n".join(rows)+"\n").encode(), b"")
    if "-ISB" in cmd:
        data = CONTACT if cmd[-1].name == "test_m7_contact_dense.py" else UNDO
        return subprocess.CompletedProcess(cmd, 0, data, b"")
    name, tests, _ = cmd[0].stem.partition("-tests-")
    if tests:
        return subprocess.CompletedProcess(cmd, 0, libtest_log(sorted(native.TESTS[name])), b"")
    if name == "D3":
        if input == CONTACT:
            return subprocess.CompletedProcess(cmd, 0, b"parity ok\n", b"")
        return subprocess.CompletedProcess(cmd, 1, b"", DENIED)
    if name == "D25":
        text = b"322 differential traces, 3 layouts + compact control, owner 48 B\n"
        return subprocess.CompletedProcess(cmd, 0, b"", text)
    result = native.RUST[name][2].encode() + b"\n"
    return subprocess.CompletedProcess(cmd, 0, b"" if name == "D24" else result,
                                        result if name == "D24" else b"")


class NativeRunner(unittest.TestCase):
    def test_scalar_helpers_use_source_even_with_valid_old_timestamp_cache(self):
        # Exercise the actual import paths in both Python entry points. Their
        # scalar helpers have a previous version with equal size and timestamp.
        cases = [
            ("D3", "test_m7_contact_dense.py", "experiments/contact.py",
             "VALUE = b'cached'\n", "oracle['contact'].VALUE"),
            ("D25", "undo/control.py", "test_m7_dirty_writer.py",
             "RING, CANONICAL_RING, STRIPE = 74752, 81920, 512\ndef reference(): return b'cached'\n",
             "oracle['reference']()"),
        ]
        for label, entry, relative, old, expression in cases:
            with self.subTest(label=label), tempfile.TemporaryDirectory() as tmp:
                work = Path(tmp)
                source, helper = work / entry, work / relative
                for parent in (source.parent, helper.parent):
                    parent.mkdir(exist_ok=True)
                source.write_bytes((native.TOOLS / entry).read_bytes())
                helper.write_bytes(old.encode())
                stat = helper.stat()
                with patch.object(sys, "pycache_prefix", None):
                    cache = Path(py_compile.compile(
                        str(helper), doraise=True, optimize=0,
                        invalidation_mode=py_compile.PycInvalidationMode.TIMESTAMP))
                previous = cache.read_bytes()
                helper.write_bytes(old.replace("cached", "source").encode())
                os.utime(helper, ns=(stat.st_atime_ns, stat.st_mtime_ns))
                self.assertEqual(stat.st_size, helper.stat().st_size)
                with patch.object(native, "TOOLS", work):
                    actual = native.fixture(work, label, entry,
                                            f"sys.stdout.buffer.write({expression})")
                self.assertEqual(actual, b"source")
                self.assertEqual(cache.read_bytes(), previous)
                self.assertEqual(list(work.rglob("*.pyc")), [cache])

    def test_orphan_bytecode_does_not_replace_a_missing_scalar_source(self):
        if os.name != "posix" or sys.byteorder != "little":
            return
        with tempfile.TemporaryDirectory() as tmp, patch.object(subprocess, "run") as run:
            work = Path(tmp)
            (work / "experiments").mkdir()
            (work / "experiments/contact.py").touch()
            (work / "test_m7_dirty_writer.pyc").touch()
            with patch.object(native, "TOOLS", work), self.assertRaisesRegex(
                    ValueError, "missing oracle source test_m7_dirty_writer"):
                native.cxx(work, DRIVER)
            with patch.object(native, "TOOLS", work), redirect_stderr(StringIO()) as err:
                self.assertEqual(native.main(["--cxx", str(DRIVER), "--jobs", "2"]), 1)
            self.assertEqual(err.getvalue(), "Native check failed. missing oracle source test_m7_dirty_writer.py\n")
            run.assert_not_called()

    def test_explicit_compilers_only(self):
        with patch.object(subprocess, "run", side_effect=AssertionError), redirect_stderr(StringIO()):
            for args in ([], ["--rustc", str(native.TOOLS)], ["--cxx", "nonexistent-compiler"],
                         ["--rust", str(DRIVER)], ["--cxx", str(DRIVER), "--cross"]):
                with self.assertRaises(SystemExit) as failure:
                    native.main(args)
                self.assertEqual(failure.exception.code, 2)
        self.assertEqual(native.executable(str(DRIVER)), DRIVER)
        with patch.object(Path, "expanduser", side_effect=RuntimeError("unknown user")):
            self.assertRaises(argparse.ArgumentTypeError, native.executable, "~absent/cc")
        if os.name == "posix":
            with tempfile.TemporaryDirectory() as tmp:
                driver = Path(tmp) / "test clang++"
                driver.symlink_to(DRIVER)
                self.assertEqual(native.executable(str(driver)), driver)

    def test_jobs_bounds_and_serial_stop(self):
        args = ["--rustc", str(DRIVER)]
        with patch.object(subprocess, "run", side_effect=OSError("gone")) as run, \
                redirect_stderr(StringIO()):
            for options in (["--jobs", "0"], ["--jobs", "9"], ["--jobs", "1.5"], ["--job", "2"]):
                with self.assertRaises(SystemExit) as failure:
                    native.main(args + options)
                self.assertEqual(failure.exception.code, 2)
            run.assert_not_called()
            for options in ([], ["--jobs", "1"]):
                self.assertEqual(native.main(args + options), 1)
                run.assert_called_once()
                run.reset_mock()

    def test_cross_checks_reuse_exact_binary_and_require_complete_readback(self):
        def log(n, case):
            rows = [case] + [f"test_other{i}" for i in range(1, n)]
            return ("".join(f"{name} (pilot.Check) ... ok\n" for name in rows)
                    + f"Ran {n} tests in 1.002s\n\nOK\n").encode()

        runs = [
            ("D30-recollection", b"", log(14, "test_recollection_readback")),
            ("D5-garment", b"", log(6, "test_readback")),
            ("D26-field", b"", log(14, "test_field_readback")),
            ("D44-silence", b"", log(20, "test_schedule_frontiers")),
            ("D14-clock", b"", log(15, "test_clock_readback")),
            ("D44-menu", b"", log(11, "test_menu_readback")),
            ("D16-fixation", b"", log(9, "test_readback")),
            ("D44-bells", b"", log(11, "test_bells_readback")),
            ("D31-age", b"", log(3, "test_day_seven_resident_map")),
            ("D34-bylaw", b"", log(15, "test_readback")),
            ("D14-gangway", b"{'cases': 75, 'labels': 2625, 'traces': 2281, 'actor_samples': 33634}", b""),
            ("D14-gangway", b"{'requests': 853, 'orders': 6, 'native': True}", b""),
            ("D42-readable", b"D42 matched 30 pose bands, 395 exposures and adversaries, "
             b"95 interruption profiles and 8 two-tide replays.", b""),
        ]
        for parallel in (False, True):
            for bad in (-1, *range(len(runs))):
                messages = []

                def result(work, label, cmd):
                    i = len(messages)
                    expected, data, err = runs[i]
                    self.assertEqual(work, Path("root") / expected if parallel else Path("root"))
                    self.assertEqual(cmd[-1].parent, work)
                    self.assertEqual(cmd[-1].stem, expected)
                    self.assertIn("-ISB", cmd)
                    if bad == i:
                        data = data.replace(b"3", b"0")
                        err = err.replace(b"test_", b"omit_", 1)
                    return subprocess.CompletedProcess(cmd, 0, data, err)

                with patch.object(native, "invoke", result):
                    if bad == -1:
                        native.cross_readers(Path("root"), parallel, emit=messages.append)
                        self.assertEqual(len(messages), len(runs))
                    else:
                        with self.assertRaisesRegex(ValueError, "incomplete"):
                            native.cross_readers(Path("root"), parallel, emit=messages.append)
                        self.assertEqual(len(messages), bad)

    def test_parallel_controls_match_serial_commands_and_output(self):
        args = ["--rustc", str(DRIVER)]
        names = list(native.RUST)
        if os.name == "posix" and sys.byteorder == "little":
            args.extend(["--cxx", str(DRIVER)])
            names.extend(["D3", "D25", "D44"])

        def exercise(options):
            calls = {name: [] for name in names}
            roots = {}
            wave = set(sorted(names, key=lambda n: -native._LPT_WEIGHT[n])[:8])
            first_builds = threading.Barrier(len(wave), timeout=10)

            def record(cmd, **opts):
                work = opts["cwd"]
                if "--native" in cmd or Path(cmd[-1]).name == "D44-reader":
                    name = "D44"
                elif "-ISB" in cmd:
                    name = "D3" if cmd[-1].name == "test_m7_contact_dense.py" else "D25"
                else:
                    path = cmd[-1] if "-o" in cmd else cmd[0]
                    self.assertEqual(path.parent, work)
                    name = path.stem.partition("-tests-")[0]
                self.assertEqual(roots.setdefault(name, work), work)
                for key in ("TMPDIR", "TEMP", "TMP"):
                    self.assertEqual(opts["env"][key], str(work))
                self.assertTrue(work.is_dir())
                if options and not calls[name] and name in wave:
                    first_builds.wait()
                normalized = [arg.name if isinstance(arg, Path) and arg.parent == work else arg
                              for arg in cmd]
                calls[name].append((normalized, opts["input"], opts["timeout"]))
                return success(cmd, **opts)

            with patch.object(subprocess, "run", record), redirect_stdout(StringIO()) as out:
                self.assertEqual(native.main(args + options), 0)
            self.assertEqual(set(roots), set(names))
            self.assertFalse(any(root.exists() for root in roots.values()))
            if options:
                self.assertEqual(len(set(roots.values())), len(names))
            return calls, out.getvalue()

        self.assertEqual(exercise([]), exercise(["--jobs", "8"]))

    def test_parallel_drains_failures_and_reports_partial_progress_in_order(self):
        # Block D15 until the other worker has built the lowest-weight control.
        # D19 fails first in wall time, but its error must follow D15's.
        last = threading.Event()
        threads = set()

        def fail(cmd, **opts):
            threads.add(threading.get_ident())
            if "-o" in cmd:
                name = cmd[-1].stem
                if name == "D19-tests-yes":
                    raise subprocess.TimeoutExpired("cmd", 120)
                if name == "D15-tests-no":
                    self.assertTrue(last.wait(10))
                    raise OSError("gone")
                if name == "D33-shade":
                    last.set()
            return success(cmd, **opts)

        with patch.object(subprocess, "run", fail), redirect_stdout(StringIO()) as out, \
                redirect_stderr(StringIO()) as err:
            self.assertEqual(native.main(["--rustc", str(DRIVER), "--jobs", "2"]), 1)
        self.assertEqual(len(threads), 2)
        self.assertEqual(err.getvalue().splitlines(), [
            "Native check failed. D15 spatial_blocks tests overflow-checks=no build could not start (gone)",
            "Native check failed. D19 pack tests overflow-checks=yes build timed out after 120s",
        ])
        self.assertEqual([line.split()[0] for line in out.getvalue().splitlines()],
                         ["D15", "D21", "D24", "D28", "D28", "D28", "D33", "D33", "D33",
                          "D33-shade", "D44-stock", "D44-stock", "D44-stock"] +
                         ["D1-swivel"] * 3 + ["D24-alarms"] * 3 + ["D27-expiry"] * 3 +
                         ["D27-recall"] * 3 + ["D31-age"] * 3 + ["D33-watch"] + ["D38-gait"] * 3 +
                         ["D14-gangway"] * 3 + ["D34-bylaw"] * 3 + ["D42-readable"] * 3 +
                         ["D5-garment"] * 3 + ["D26-field"] * 3 + ["D44-silence"] * 3 +
                         ["D14-clock"] * 3 + ["D44-menu"] * 3 +
                         ["D30-recollection"] + ["D16-fixation"] * 3 + ["D44-bells"] * 3)

    @unittest.skipUnless(os.name == "posix" and sys.byteorder == "little", "requires C++ controls")
    def test_parallel_cxx_checks_both_oracles_and_rejections(self):
        def broken(cmd, **opts):
            result = success(cmd, **opts)
            if result.returncode == 1:
                result.returncode = 0
            if result.stdout == UNDO or "--native" in cmd:
                result.stdout = b""
            return result

        with patch.object(subprocess, "run", broken), redirect_stdout(StringIO()) as out, \
                redirect_stderr(StringIO()) as err:
            self.assertEqual(native.main(["--cxx", str(DRIVER), "--jobs", "8"]), 1)
        self.assertEqual(out.getvalue(), "")
        self.assertEqual(err.getvalue().splitlines(), [
            "Native check failed. D3 last bit exited 0, expected 1",
            "invalid trace or replay mismatch",
            "Native check failed. D25 expected 322 undo traces",
            "Native check failed. D44 incomplete orchard comparison",
        ])

    @unittest.skipUnless(os.name == "posix" and sys.byteorder == "little", "requires C++ controls")
    def test_orchard_rejects_missing_reader_stale_totals_and_errors(self):
        for rust in (None, DRIVER):
            expected = ([native.READBACK] if rust else []) + [native.ORCHARD]
            lines = []
            with patch.object(subprocess, "run", side_effect=success) as run:
                native.orchard(native.TOOLS, (DRIVER, rust), emit=lines.append)
                self.assertEqual(lines, expected)
                call = run.call_args_list[-1].args[0]
                self.assertEqual("--reader" in call, bool(rust))
                self.assertIn("-ISB", call)
                self.assertIn(f"pycache_prefix={native.CACHE_PREFIX}", call)
            for bad in ("duplicate", "reader", "truncated", "warning"):
                def incomplete(cmd, **kwargs):
                    result = success(cmd, **kwargs)
                    if "--native" in cmd:
                        if bad == "duplicate":
                            result.stdout *= 2
                        elif bad == "reader":
                            result.stdout = (native.ORCHARD if rust else native.READBACK).encode()
                        elif bad == "warning":
                            result.stderr = b"partial"
                        else:
                            result.stdout = result.stdout.replace(b"4096", b"4095")
                    return result
                with patch.object(subprocess, "run", side_effect=incomplete), self.assertRaisesRegex(
                        ValueError, "D44 incomplete"):
                    native.orchard(native.TOOLS, (DRIVER, rust), emit=self.fail)

    def test_rust_has_all_checks_and_both_arithmetic_modes(self):
        with patch.object(subprocess, "run", side_effect=success) as run, redirect_stdout(StringIO()):
            self.assertEqual(native.main(["--rustc", str(DRIVER)]), 0)
        builds = []
        for call in run.call_args_list:
            cmd, = call.args
            opts = call.kwargs
            self.assertFalse(opts["cwd"].exists())
            self.assertEqual(opts["env"]["TMPDIR"], str(opts["cwd"]))
            self.assertEqual(opts["env"]["RUSTUP_AUTO_INSTALL"], "0")
            self.assertTrue(opts["capture_output"])
            self.assertGreater(opts["timeout"], 0)
            self.assertNotIn("--bench", cmd)
            self.assertNotIn("--close", cmd)
            if "-o" in cmd:
                self.assertEqual(cmd[0], DRIVER)
                self.assertTrue(cmd[3].is_file())
                self.assertEqual(cmd[-1].parent, opts["cwd"])
                builds.append((cmd[3].stem, "--test" in cmd,
                               next(x for x in cmd if str(x).startswith("overflow-checks="))))
        main = ["spatial_blocks", "policy_packet", "resident", "dense_planes", "society_dates",
                "check", "capacity", "check", "main", "expiry", "recall", "main", "main", "main",
                "main", "main", "main", "main", "main", "silence", "clock_filter", "menu", "main", "main", "bells"]
        controls = ["spatial_blocks", "dense_planes", "society_dates", "capacity",
                    "check", "main", "expiry", "recall", "main", "main",
                    "main", "main", "main", "main", "main", "silence", "clock_filter", "menu", "main", "bells"]
        self.assertCountEqual(builds,
                              [(s, False, "overflow-checks=yes") for s in main] +
                              [(s, True, "overflow-checks="+v) for s in controls for v in ("no", "yes")] +
                              [("pack", True, "overflow-checks=yes")])
        self.assertEqual(len(run.call_args_list), 2 * len(builds))

    def test_no_vacuous_tests_or_removed_panics(self):
        self.assertEqual([len(native.TESTS[key]) for key in ("D15", "D28", "D33", "D44-stock")],
                         [3, 4, 7, 4])
        for key, count in (("D1-swivel", 11), ("D24-alarms", 12), ("D27-expiry", 6),
                           ("D27-recall", 7), ("D31-age", 30), ("D38-gait", 12),
                           ("D14-gangway", 14), ("D34-bylaw", 11), ("D42-readable", 15),
                           ("D5-garment", 15), ("D26-field", 13), ("D44-menu", 8),
                           ("D44-silence", 7), ("D14-clock", 7),
                           ("D16-fixation", 12), ("D44-bells", 8)):
            self.assertGreaterEqual(len(native.TESTS[key]), count)
        names = sorted(native.TESTS["D33"])
        output = libtest_log(names)
        self.assertIn(b"reject_terminal_successor_before_close - should panic", output)
        self.assertEqual(native.check_cases("D33", "dates", libtest_log(names+["extra"])), 8)
        for bad in (b"", libtest_log([]), libtest_log(names[1:]), libtest_log(names + names[:1]),
                    b"test lost ... ignored\n" + output, b"test lost ... FAILED\n" + output,
                    b"running 8 tests\n" + output, b"test result: FAILED\n" + output,
                    output + b"\ntest result: FAILED", output + b"\n" + output.splitlines()[-1],
                    output.replace(b" - should panic", b"", 1),
                    output.replace(b"7 passed", b"6 passed"), output.replace(b"0 ignored", b"1 ignored")):
            self.assertRaises(ValueError, native.check_cases, "D33", "dates", bad)

    def test_nonzero_timeout_and_quiet_stale_counts(self):
        def stale(cmd, **opts):
            result = success(cmd, **opts)
            result.stdout = result.stdout.replace(b"quay-jump 41610", b"quay-jump 41609")
            return result

        def failed(*args, **kwargs):
            return subprocess.CompletedProcess([], 1, b"", b"A"*4096 + b"bad compiler")

        for effect, needle in ((stale, "D33 society_dates unexpected"),
                               (failed, "bad compiler"), (OSError("gone"), "could not start"),
                               (subprocess.TimeoutExpired("cmd", 120), "timed out")):
            with patch.object(subprocess, "run", side_effect=effect), \
                    redirect_stderr(StringIO()) as err, redirect_stdout(StringIO()):
                self.assertEqual(native.main(["--rustc", str(DRIVER)]), 1)
                self.assertIn(needle, err.getvalue())
                self.assertLess(len(err.getvalue()), 2400)

    def test_child_errors_show_test_names_but_never_dump_fixture_bytes(self):
        failure = subprocess.CompletedProcess([], 101, b"failed_case", b"bad input")
        with patch.object(subprocess, "run", return_value=failure):
            with self.assertRaisesRegex(ValueError, "failed_case"):
                native.invoke(native.TOOLS, "libtest", [DRIVER])
            with self.assertRaisesRegex(ValueError, "bad input") as exc:
                native.fixture(native.TOOLS, "D25", "undo/control.py", "")
            self.assertNotIn("failed_case", str(exc.exception))

    def test_cxx_needs_actual_rejections_and_a_complete_oracle(self):
        with patch.object(subprocess, "run", side_effect=success) as run, \
                redirect_stderr(StringIO()), redirect_stdout(StringIO()) as out:
            code = native.main(["--cxx", str(DRIVER)])
        if native.os.name != "posix" or sys.byteorder != "little":
            self.assertEqual(code, 1)
            run.assert_not_called()
            return
        self.assertEqual(code, 0)
        self.assertIn("D3 contact replay passed 16 cases and 3 rejections", out.getvalue())
        self.assertEqual([call.kwargs["input"] for call in run.call_args_list if call.kwargs["input"]],
                         [CONTACT, CONTACT[:-1]+b"[", CONTACT[:-1], CONTACT+b"\0", UNDO])
        for broken in ("D3 accepts", "wrong error", "embedded error", "empty census", "missing split cases",
                       "short census", "short writer", "stale writer", "duplicate writer"):
            def altered(cmd, **opts):
                result = success(cmd, **opts)
                if result.returncode == 1:
                    if broken == "D3 accepts":
                        result.returncode = 0
                    if broken == "wrong error":
                        result.stderr = b"unrelated failure"
                    if broken == "embedded error":
                        result.stderr = b"other error before " + DENIED
                if broken == "empty census" and result.stdout == CONTACT:
                    result.stdout = b""
                if broken == "missing split cases" and result.stdout == CONTACT:
                    result.stdout = (13).to_bytes(4, "little") + CONTACT[4:]
                if broken == "short census" and result.stdout == CONTACT:
                    result.stdout = CONTACT[:1]
                if broken == "short writer" and result.stdout == UNDO:
                    result.stdout = UNDO[:2]
                if broken == "stale writer":
                    result.stderr = result.stderr.replace(b"322", b"321")
                if broken == "duplicate writer" and result.stderr.startswith(b"322"):
                    result.stderr *= 2
                return result

            with patch.object(subprocess, "run", side_effect=altered), \
                    redirect_stdout(StringIO()), redirect_stderr(StringIO()) as err:
                self.assertEqual(native.main(["--cxx", str(DRIVER)]), 1)
            if broken == "missing split cases":
                self.assertIn("D3 expected 16 contact cases", err.getvalue())


if __name__ == "__main__":
    unittest.main()
