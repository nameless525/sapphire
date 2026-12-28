"""Offline evidence and refusal checks. The two native builds remain opt-in."""
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from .zone import current
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from zone import current


class CurrentZoneTests(unittest.TestCase):
    def test_builds_use_separate_temporary_archives_and_frozen_targets(self):
        targets = set()
        stage, _, rows = current.recorded().partition("\n")
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            for pin, program, report in zip(current.history()[-2:], ("stage32.rs", "current.rs"),
                                            (stage + "\n", rows)):
                def run(args, **opts):
                    if args[0] == "git":
                        self.assertEqual(args[1:3], ["archive", "-o"])
                        self.assertEqual(args[4], pin.revision)
                        Path(args[3]).touch()
                    elif args[0] == "tar":
                        self.assertTrue(Path(args[-1]).is_file())
                    else:
                        tree = opts["cwd"]
                        target = Path(opts["env"]["CARGO_TARGET_DIR"])
                        self.assertEqual(target, tree / "target")
                        self.assertEqual(tree.parent, root)
                        self.assertIn("--frozen", args)
                        self.assertEqual(args[args.index("-j") + 1], "2")
                        probe = tree / "crates/sapphire_zone/examples/m7_zone"
                        self.assertEqual((probe / "main.rs").read_bytes(), (current.HERE / program).read_bytes())
                        self.assertEqual((probe / "shared.rs").read_bytes(), (current.HERE / "shared.rs").read_bytes())
                        targets.add(tree)
                        return subprocess.CompletedProcess(args, 0, stdout=report if "run" in args else "suite")

                with patch.object(current.subprocess, "run", side_effect=run), patch.object(
                        current, "verify_tests") as suite:
                    actual = current.build(["git"], {"CARGO_TARGET_DIR": "other"}, root, pin, False, False)
                self.assertEqual(actual, report)
                if pin.version == 33:
                    suite.assert_called_once_with("suite")
                self.assertTrue(all(not tree.exists() for tree in targets))
        self.assertEqual(len(targets), 2)

    def test_complete_history_and_observations(self):
        pins = current.history()
        self.assertEqual([p.version for p in pins], list(range(8, 34)))
        self.assertEqual(len({p.revision for p in pins}), 26)
        self.assertEqual(sum(sum(p.sizes) for p in pins), 1167624)
        self.assertEqual([p.sizes for p in pins[-2:]], [(38892, 6660), (38912, 6680)])
        rows = current.recorded().splitlines()
        self.assertEqual(len(rows), 55)
        self.assertEqual(sum(row.endswith("exact=true") for row in rows), 7)
        self.assertEqual(sum("digest=34602b016e602c03" in row for row in rows), 10)
        self.assertEqual(sum("digest=adcd56133553f37f" in row for row in rows), 10)
        self.assertIn("v32 proving_hub bytes=6660 digest=f86cfde088b0ae1b fixed=f86cfde088b0ae1b "
                      "exact=false", rows)

    def test_reject_incomplete_or_relabelled_native_output(self):
        first, _, rows = current.recorded().partition("\n")
        for broken in (first, first.replace("50", "49") + "\n", rows):
            with self.assertRaises(ValueError):
                current.verify_report(32, broken)
        for broken in (rows + rows, rows[:-1], rows.replace("v8 ", "v9 "), rows.replace("6660", "6680"),
                       rows.replace("fixed=f86c", "fixed=adcd"), rows.replace("3460", "3461"),
                       rows.replace("exact=false", "exact=true"), rows.replace("invalid=18", "invalid=17"),
                       rows.replace("trees=4", "trees=3"), rows.replace("rejected=true", "rejected=false")):
            with self.assertRaises(ValueError):
                current.verify_report(33, broken)
        for version in (31, 34, "33", 33.0):
            with self.assertRaises(ValueError):
                current.verify_report(version, rows)

    def test_input_guards_cover_payloads_and_dependencies(self):
        # A synthetic header and fingerprint exercise the Python preflight.
        # Only M6's native reader checks the actual archives.
        files = {Path(p).name: b"source" for p in current.PATHS}
        for stem, payload in zip(current.STEMS, (b"ground", b"hub")):
            header = struct.pack("<4sIQIIQ", b"SPCK", 1, 0x8eb76912d5a66c2b, 33, 0, len(payload))
            files[stem + ".szone"] = header + payload
        pin = current.Pin(33, current.LINE78, (38, 35), current.fingerprint(files))
        current.verify_inputs(pin, files)
        for name, data in files.items():
            wrong = files.copy()
            del wrong[name]
            with self.subTest(missing=name), self.assertRaises(ValueError):
                current.verify_inputs(pin, wrong)
            wrong[name] = data[:-1] + bytes([data[-1] ^ 1])
            with self.subTest(changed=name), self.assertRaisesRegex(ValueError, "pinned bytes"):
                current.verify_inputs(pin, wrong)
        name = "proving_hub.szone"
        for offset in (0, 4, 8, 16, 20, 24):
            data = bytearray(files[name])
            data[offset] ^= 1
            with self.subTest(offset=offset), self.assertRaisesRegex(ValueError, "envelope"):
                current.verify_inputs(pin, {**files, name: bytes(data)})
        for data in (b"", files[name][:-1], files[name] + b"x"):
            with self.assertRaisesRegex(ValueError, "envelope"):
                current.verify_inputs(pin, {**files, name: data})

    def test_native_tests_require_all_named_cases(self):
        def group(names, filtered=0):
            n = len(names)
            return (f"running {n} tests\n" + "".join(f"test {name} ... ok\n" for name in names) +
                    f"test result: ok. {n} passed; 0 failed; 0 ignored; 0 measured; "
                    f"{filtered} filtered out; finished in 0.01s\n")

        filtered = group(current.PIPELINE, 900)
        current.verify_tests(filtered, pipeline=True)
        for broken in (filtered + filtered, filtered.replace("ok\n", "ignored\n", 1),
                       filtered.replace("mobile_low", "other"), filtered.replace("3 passed", "4 passed"),
                       filtered.replace("0 failed", "1 failed"), filtered.replace("0 ignored", "1 ignored")):
            with self.assertRaises(ValueError):
                current.verify_tests(broken, pipeline=True)
        names = [f"native_{i}" for i in range(248)]
        suite = group(names[:245]) + group(names[245:246]) + group(names[246:])
        digest = current.sha256("\n".join(sorted(names)).encode()).hexdigest()
        with patch.object(current, "UPSTREAM_NAMES", digest):
            current.verify_tests(suite)
            for broken in (suite[:-10], suite.replace("native_1 ", "native_0 "),
                           suite.replace("0 filtered", "1 filtered"), suite.replace("245 tests", "246 tests")):
                with self.assertRaises(ValueError):
                    current.verify_tests(broken)

    def test_gameplay_is_version_specific(self):
        for version in (32, 33):
            rows = (f"{version} proving_ground a718805421f1f279\n"
                    f"{version} proving_hub f86cfde088b0ae1b\n")
            current.verify_gameplay(version, rows)
            for broken in (rows + rows, rows.replace("a718", "a719"), rows.replace(str(version), "31"),
                           rows.splitlines()[0] + "\n", rows.replace("ground", "hub")):
                with self.assertRaises(ValueError):
                    current.verify_gameplay(version, broken)
        nav = ("proving_ground stale_nav=10 own_nav=16 fixed=a718805421f1f279\n"
               "proving_hub stale_nav=10 own_nav=16 fixed=f86cfde088b0ae1b\n")
        current.verify_navigation(nav)
        for bad in (nav + nav, nav.replace("10", "0"), nav.replace("16", "26"), nav.replace("f86c", "f86d")):
            with self.assertRaises(ValueError):
                current.verify_navigation(bad)

    def test_rebake_requires_both_real_digests(self):
        rows = ("ZONE-DIGEST aarch64 proving_ground 0xa718805421f1f279\n"
                "ZONE-DIGEST aarch64 proving_hub 0xf86cfde088b0ae1b\n")
        summary = ("test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; "
                   "0 filtered out; finished in 0.04s")
        live = ("running 1 test\ntest the_simulations_copies_of_the_zones_are_what_their_documents_cook_to "
                f"... {rows}ok\n\n{summary}\n")
        current.verify_rebake(live)
        for bad in (live.replace(rows, ""), live.replace(rows, rows * 2),
                    live.replace("aarch64", "x86_64", 1), live.replace("ground", "hub"),
                    live.replace("0xa718", "0xa719"), live.replace("ok\n", "FAILED\n"),
                    live.replace(rows, rows + "ZONE-DIGEST bogus\n"), live.replace("1 passed", "0 passed")):
            with self.assertRaises(ValueError):
                current.verify_rebake(bad)


if __name__ == "__main__":
    unittest.main()
