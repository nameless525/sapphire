"""Offline allocation study regressions. No engine checkout, Rust or Cargo needed."""
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from .vm_alloc import borrow, check
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from vm_alloc import borrow, check


class VmAllocationTests(unittest.TestCase):
    def test_all_three_arms_are_pinned(self):
        self.assertEqual(check.WRITER, "185b06b484655979c4fe93ca5cab5c281037c3d1")
        self.assertEqual(check.retained(), {"baseline": (8, 0), "warm": (0, 13), "borrowed": (0, 0)})
        self.assertEqual(sum(row[3] for row in check.RUNS), 239)
        self.assertEqual(sum(row[4] for row in check.RUNS), 29918)
        unused = [path for _, _, path, hooks, _, _ in check.RUNS if not hooks]
        self.assertEqual(unused, [check.KNELL] * 5)

    def test_crossed_runners_and_truncated_or_duplicate_rows_fail(self):
        for mode, file in check.CAPTURES.items():
            report = (check.HERE / file).read_bytes()
            for other in check.CAPTURES:
                if other != mode:
                    with self.assertRaisesRegex(ValueError, "observer mismatch"):
                        check.verify(other, report)
            for bad in (report[1:], report[:-1], report + report, report.replace(b"aarch64", b"x86_64"),
                        report.replace(b"host_allocs=0", b"host_allocs=1"),
                        report.replace(b"ticks=90558", b"ticks=90557"),
                        report.replace(b"scenario=ward-run", b"scenario=ward-whole-walk"),
                        report.replace(b"knell_colossus.luau", b"arena-scripted.luau", 1)):
                with self.assertRaisesRegex(ValueError, "observer mismatch"):
                    check.verify(mode, bad)

    def test_same_totals_do_not_cover_wrong_tick_owner_or_hook(self):
        before = (check.HERE / "hook_counts.txt").read_bytes()
        warm = (check.HERE / "warm.txt").read_bytes()
        for old, new in ((b"tick=472", b"tick=471"), (b"tick=92 hooks=2", b"tick=92 hooks=1"),
                         (b"allocation ward-terrace", b"allocation ward-market"),
                         (b"worst=1", b"worst=0")):
            with self.assertRaisesRegex(ValueError, "observer mismatch"):
                check.verify("baseline", before.replace(old, new, 1))
        for bad in (warm.replace(b"hook=on_move", b"hook=on_phase"),
                    warm.replace(b"allocations=1 bytes=16", b"allocations=0 bytes=0", 1),
                    warm.replace(b"=knell_colossus.luau", b"=dialogue-flag.luau", 1)):
            with self.assertRaisesRegex(ValueError, "observer mismatch"):
                check.verify("warm", bad)

    def test_missing_or_different_cached_crate_never_modifies_source(self):
        with TemporaryDirectory() as tmp, patch.dict(os.environ, {"CARGO_HOME": tmp}):
            source = Path(tmp) / "engine"
            source.mkdir()
            crate = Path(tmp) / "registry/cache/local/mlua-0.12.2.crate"
            crate.parent.mkdir(parents=True)
            for contents in (None, b"wrong crate"):
                if contents:
                    crate.write_bytes(contents)
                with self.assertRaisesRegex(ValueError, "mlua-0.12.2"):
                    borrow.prepare_borrowed(source)
            self.assertEqual(list(source.iterdir()), [])
            self.assertFalse((Path(tmp) / "mlua").exists())

    def test_build_ignores_stale_target_and_checkout_overrides(self):
        with patch.dict(os.environ, {"GIT_DIR": "other", "CARGO_TARGET_DIR": "stale",
                                     "RUSTC_WRAPPER": "wrapper", "CARGO_REGISTRY_TOKEN": "dummy"}):
            env = check.environment()
            self.assertEqual(env["CARGO_NET_OFFLINE"], "true")
            self.assertTrue({"GIT_DIR", "CARGO_TARGET_DIR", "RUSTC_WRAPPER",
                             "CARGO_REGISTRY_TOKEN"}.isdisjoint(env))

    def test_borrowed_failure_witnesses_cannot_be_replaced_with_other_failures(self):
        controls = check.controls
        rows = controls.expected()
        self.assertEqual(len(rows), 106)
        self.assertEqual({name for orig, _, name in rows if orig == "FAILED"}, controls.FAILURES.keys())
        self.assertTrue(all(reserved == "ok" for _, reserved, _ in rows))
        original = "".join(f"test {name} ... {orig}\n" for orig, _, name in rows)
        good = "".join(f"test {name} ... {reserved}\n" for _, reserved, name in rows)
        for name, (line, message) in controls.FAILURES.items():
            original += (f"thread '{name}' (1) panicked at "
                         f"crates/sapphire_script/tests/boundaries.rs:{line}:5:\n{message}\n")
        controls.validate(101, original, True)
        controls.validate(0, good, False)
        for status, text, failed in ((0, good, True), (101, original, False),
                                     (101, original.replace(":462:", ":463:"), True),
                                     (101, original.replace("the hook allocated", "other failure"), True),
                                     (0, good + good, False), (0, good.replace("ok", "ignored", 1), False)):
            with self.assertRaises(ValueError):
                controls.validate(status, text, failed)


if __name__ == "__main__":
    unittest.main()
