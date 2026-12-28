"""Keep the S28 native handoff and its optional gameplay probes attributable to each pin."""
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from .zone import check
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from zone import check


def output(version):
    return f"{version} proving_ground a718805421f1f279\n{version} proving_hub f86cfde088b0ae1b\n"


class ZoneRunnerTests(unittest.TestCase):
    def test_reports_require_both_digests_and_exact_revision(self):
        rows = output(30)
        with redirect_stdout(StringIO()):
            check.verify_output(30, rows)
        for version in (28, 32, "30", 30.0):
            with self.assertRaisesRegex(ValueError, "unregistered"):
                check.verify_output(version, output(version))
        for bad in ("", output(29), rows + rows, rows.splitlines()[0], rows.replace("a718", "a719"),
                    rows.replace("proving_ground", "proving_hub")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                check.verify_output(30, bad)

    def test_six_unique_observations_and_exact_tests(self):
        record = (check.HERE / "zone_arm64.txt").read_text()
        names = "".join(f"test cooked::tests::{name} ... ok\n" for name in check.REQUIRED[:2])
        names += "".join(f"test {name} ... ok\n" for name in check.REQUIRED[2:])
        totals = "".join(f"test result: ok. {n} passed; 0 failed; 0 ignored;\n" for n in (232, 1, 2, 2))
        good = names + totals + record.split("PASS")[0]
        self.assertEqual(check.verify_report(good), record)
        # Cargo --nocapture appends the first observation to the test name.
        live = names.replace("retained_zone_cooks ... ok\n",
                             "retained_zone_cooks ... " + record.split("PASS")[0] + "ok\n")
        live += totals.replace("ignored;\n", "ignored; 0 measured; 0 filtered out; finished in 0.01s\n")
        self.assertEqual(check.verify_report(live), record)
        for name in check.REQUIRED:
            for status in ("", "FAILED", "ignored", "ok-extra"):
                with self.assertRaises(ValueError):
                    check.verify_report(good.replace(name + " ... ok", name + " ... " + status))
        for bad in (good.replace("v29", "v30"), good.replace("38868", "38869"),
                    good.replace("232 passed", "231 passed"), good.replace("retained_", "other_retained_"),
                    good + names, good.replace("0 ignored", "1 ignored"),
                    good.replace("cooked::tests::", "unrelated::tests::"),
                    good.replace("identical=true", "identical=true-ish"),
                    good + "test result: FAILED. 1 failed\n",
                    live.replace("0 filtered", "1 filtered"),
                    live.replace("\nok\n", "\nFAILED\n"), live.replace("\nok\n", "\n"),
                    live + "v31 proving_hub 6652 B digest=bad identical=false\n"):
            with self.assertRaises(ValueError):
                check.verify_report(bad)

    def test_build_uses_a_separate_temporary_target_for_each_pin(self):
        targets = set()
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            for version, pin in enumerate(check.PINS, 29):
                case = root / "cases" / str(version)
                case.mkdir(parents=True)
                (case / "input").write_text(pin)

                def run(args, **opts):
                    self.assertTrue(opts["check"])
                    if args[0] == "git":
                        self.assertEqual(args[-1], pin)
                        Path(args[-2]).touch()
                    elif args[0] == "tar":
                        (opts["cwd"] / "crates/sapphire_gameplay/src").mkdir(parents=True)
                    else:
                        self.assertEqual(args[0], "cargo")
                        self.assertIn("--frozen", args)
                        self.assertEqual(args[-1], str(version))
                        tree = opts["cwd"]
                        self.assertEqual((tree / "cases" / str(version) / "input").read_text(), pin)
                        self.assertEqual((tree / "crates/sapphire_gameplay/src/bin/m7_zone_probe.rs").read_bytes(),
                                         (check.HERE / "verify_gameplay.rs").read_bytes())
                        self.assertEqual(Path(opts["env"]["CARGO_TARGET_DIR"]), tree / "target")
                        targets.add(tree)
                        return subprocess.CompletedProcess(args, 0, stdout=output(version))

                with patch.object(check.subprocess, "run", side_effect=run), redirect_stdout(StringIO()):
                    check.build_probe(["git"], {"CARGO_TARGET_DIR": "old"}, root, case, pin, version)
                self.assertTrue(all(not path.exists() for path in targets))
        self.assertEqual(len(targets), 3)


if __name__ == "__main__":
    unittest.main()
