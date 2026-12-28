"""Resolve the pressing player's actor in the D35 whistle edit."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

if __package__:
    from . import luau_check, m7_api, m7_edit, m7_needs
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api
    import m7_edit
    import m7_needs


class WhistleEdit(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.path = Path(work.name, "whistle.luau")
        self.original = m7_api.starter("whistle")
        self.assertEqual(self.original.count(":run(function()"), 1)
        self.edit = self.original.replace(":run(function()", """:run(function(ev)
        local actor = Coop.player_actor(ev.slot)
        if actor == nil or not Actor.is_alive(actor) then return end""")

    def require_pilot(self):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            self.skipTest("Luau pilot needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            self.skipTest(str(error))

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_strict_actor_and_slot_types(self):
        def check(source):
            self.path.write_text(source, encoding="utf-8")
            m7_edit.check("sim", "whistle", self.path, os.environ["LUAU_ANALYZER"], m7_api.author_template("whistle"))

        check(self.edit)
        for before, after, reason in (
            ("ev.slot", "1", "PlayerSlotId"),
            ("ev.slot", "ev.key", "PlayerSlotId"),
            ("actor == nil or ", "", r"Actor\?"),
            ("is_alive(actor)", "is_alive(ev.slot)", "PlayerSlotId"),
            ("is_alive(actor)", "is_alive(nil)", "got 'nil'"),
            ("is_alive(actor)", "is_alive(actor, ev.slot)", "Argument count mismatch"),
            ("local actor =", "Actor.is_alive = Actor.is_alive\n        local actor =", "is read-only"),
            ("local actor =", "Coop.player_actor = Coop.player_actor\n        local actor =", "is read-only"),
        ):
            with self.subTest(after=after), self.assertRaisesRegex(ValueError, reason):
                check(self.edit.replace(before, after))

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_combined_grants_only_add_actor_for_liveness(self):
        self.require_pilot()
        for source, mask in (
            (self.original, "0x0A008001"),
            (self.edit.replace(" or not Actor.is_alive(actor)", ""), "0x0A008001"),
            (self.edit, "0x0A008005"),
        ):
            with self.subTest(source=source):
                self.path.write_text(source, encoding="utf-8")
                report = m7_needs.check_example("whistle", self.path, os.environ["LUAU_ANALYZER"])
                self.assertTrue(report["ok"], report)
                self.assertEqual(report["namespace_mask"], mask)
                self.assertEqual(report["sites"], list(m7_api.literal_sites(source)))
        self.path.write_text(self.edit.replace("actor == nil or ", ""), encoding="utf-8")
        report = m7_needs.check_example("whistle", self.path, os.environ["LUAU_ANALYZER"])
        self.assertEqual((report["ok"], report["phase"]), (False, "strict"))
        self.assertEqual(report["diagnostics"][0]["line"], 9)
        self.assertIn("Actor?", report["diagnostics"][0]["message"])
        self.assertNotIn("namespace_mask", report)

    def test_pilot_checks_identity_even_for_structurally_matching_tables(self):
        self.require_pilot()
        runner = luau_check.build()
        for source, error in (
            (self.original, None),
            (self.edit, None),
            (self.edit.replace("ev.slot", '{kind = "PlayerSlotId"}'), "invalid player slot"),
            (self.edit.replace("is_alive(actor)", 'is_alive({kind = "Actor"})'), "invalid actor handle"),
        ):
            with self.subTest(error=error, source=source):
                run = subprocess.run([runner, "pilot", self.path.name], capture_output=True, text=True,
                                     input=m7_api.assemble("whistle", author=source), timeout=30)
                if error:
                    self.assertEqual(run.returncode, 1, run.stderr)
                    self.assertRegex(run.stderr, rf"^whistle\.luau:\d+: {error}$")
                else:
                    self.assertEqual(run.returncode, 0, run.stderr)
                    self.assertEqual(run.stdout, "pilot whistle\t2\n")


if __name__ == "__main__":
    unittest.main()
