"""Analyze Knell scheduling edits with the real solver, without executing them."""
from itertools import combinations, combinations_with_replacement
import os
from pathlib import Path
import sys
import tempfile
import unittest

if __package__:
    from . import m7_api, m7_edit, m7_needs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api
    import m7_edit
    import m7_needs


MODIFIERS = (":where(function(ev) return ev.phase == 1 end)", ":cooldown(0xffffffff)",
             ":priority(2)", ":confirmed_only()", ":atomic()")


def source(chain):
    return ("--!strict\n--@sim\nRule.when(Events.phase)" + chain +
            ":run(function(ev) assert(ev.health > 0) end)\n")


def ordered():
    for n in range(len(MODIFIERS) + 1):
        for steps in combinations(MODIFIERS, n):
            yield "".join(steps)


def out_of_order():
    for earlier, later in combinations_with_replacement(MODIFIERS, 2):
        yield later + earlier


class PreviewScheduling(unittest.TestCase):
    def test_every_step_subset_and_each_illegal_pair(self):
        self.assertEqual((len(set(ordered())), len(set(out_of_order()))), (32, 15))
        with tempfile.TemporaryDirectory() as work:
            path = Path(work, "knell.luau")
            session = m7_needs.EditSession()
            for chain in ordered():
                with self.subTest(valid=chain):
                    path.write_text(source(chain), encoding="utf-8")
                    sites = m7_needs.preview(path, session=session)["sites"]
                    self.assertEqual([site["member"] for site in sites],
                                     ["Rule.when", "Events.phase",
                                      *(step.partition("(")[0] for step in MODIFIERS if step in chain), ":run"])
            for chain in out_of_order():
                with self.subTest(invalid=chain), self.assertRaisesRegex(ValueError, "repeated step|SAP011"):
                    path.write_text(source(chain), encoding="utf-8")
                    m7_needs.preview(path, session=session)


@unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
class SchedulingEdit(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.path = Path(work.name, "knell.luau")

    def check(self, name, text):
        self.path.write_text(text, encoding="utf-8")
        m7_edit.check("sim", "sim", self.path, os.environ["LUAU_ANALYZER"], m7_api.author_template(name))

    def test_guide_chain_on_both_knell_handlers(self):
        for name, terminal in (("atomic", ":atomic()"), ("sim", ":run(")):
            with self.subTest(name=name):
                source = m7_api.starter(name)
                self.assertIn(terminal, source)
                self.check(name, source.replace(terminal, ":cooldown(3):priority(1):confirmed_only()" + terminal))

    def test_optional_steps_preserve_payload_inference(self):
        for chain in ordered():
            with self.subTest(chain=chain):
                self.check("sim", source(chain))

    def test_repeated_or_reordered_steps_and_bad_arguments(self):
        for chain in (*out_of_order(), ':cooldown("3")', ":priority(false)", ":confirmed_only(1)"):
            with self.subTest(chain=chain), self.assertRaisesRegex(ValueError, r"knell\.luau:3:\d+: TypeError:"):
                self.check("sim", source(chain))


if __name__ == "__main__":
    unittest.main()
