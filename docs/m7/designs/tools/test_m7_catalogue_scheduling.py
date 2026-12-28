"""Check scheduling on the full 256-key catalogue with the Luau 0.740 solver."""
from hashlib import sha256
import os
from pathlib import Path
import shutil
import sys
import unittest

if __package__:
    from . import luau_check, m7_api, m7_edit, m7_needs, test_m7_scheduling_edit as scheduling
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api
    import m7_edit
    import m7_needs
    import test_m7_scheduling_edit as scheduling


DOT_CALL = "Rule.when(Events.phase).cooldown(3):run(function() end)"
BORROWED = """local b = Rule.when(Events.phase)
local q = Rule.when(Events.quest_started)
b.cooldown(q, 1):run(function(ev) local _id: QuestId = ev.quest end)"""


class CatalogueScheduling(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.inputs = m7_api.examples(), m7_api.inventory()[1]
        cls.catalogue, _ = m7_api.signal_fixture(*cls.inputs)
        # Keep the original examples and all synthetic payload checks in
        # scope. Insert the probes immediately before the one Knell call.
        phase = "\nRule.when(Events.phase)"
        before, after = cls.catalogue.split(phase)
        cls.template = before + "\n", phase + after

    def test_historical_timing_input_is_byte_identical(self):
        timing, _ = m7_api.signal_fixture(*self.inputs, benchmark=True)
        self.assertEqual(sha256(timing.encode("utf-8")).hexdigest(),
                         "f85dc403bd85dadc2077fb08a1953df3edf291f8da8cbc52ec4efeeeacbb1b1f")
        self.assertNotIn("read cooldown:", timing)
        for step in ("where", "cooldown", "priority", "confirmed_only", "atomic", "run"):
            self.assertIn(f"read {step}:", self.catalogue)

    def analyze(self, body):
        analyzer = os.environ.get("LUAU_ANALYZER")
        if not analyzer:
            self.skipTest("set LUAU_ANALYZER for strict analysis")
        m7_edit.analyze(body, "signals", "signals.luau", analyzer, self.template)

    def test_all_subsets_and_the_sim_context_example(self):
        calls = [scheduling.source(chain).split("\n", 2)[2] for chain in scheduling.ordered()]
        self.assertEqual(len(set(calls)), 32)
        probe = (m7_api.m7.D / "tools/luau_types/sim.d.luau").read_text(encoding="utf-8")
        start = probe.index("-- Rule.when(Events.phase)")
        example = probe[start:].split("\n\n", 1)[0]
        self.assertIn(":cooldown(3):priority(1):confirmed_only():atomic()", example)
        self.analyze("".join(calls) + "\n".join(line.removeprefix("-- ") for line in example.splitlines()))

    def test_every_reordered_or_repeated_pair_fails_at_the_second_step(self):
        chains = list(scheduling.out_of_order())
        self.assertEqual(len(set(chains)), 15)
        calls = "".join(scheduling.source(chain).split("\n", 2)[2] for chain in chains)
        with self.assertRaises(ValueError) as caught:
            self.analyze(calls)
        *errors, version = str(caught.exception).splitlines()
        self.assertEqual(version, m7_edit.CONFIRM_ANALYZER.strip())
        self.assertEqual(len(errors), len(chains))
        for line, (chain, error) in enumerate(zip(chains, errors), 3):
            step = chain.rsplit(":", 1)[1].split("(")[0]
            self.assertIn(f"signals.luau:{line}:1: TypeError: Key '{step}' not found in table", error)
            self.assertIn("<Phase>", error)

    def test_detached_methods_still_require_the_step_and_infer_the_actual_receiver(self):
        phase = "local b = Rule.when(Events.phase)\n"
        for code, problem in [
            (DOT_CALL, "Argument count mismatch"),
            (phase + "b.cooldown(b:atomic(), 1):run(function() end)", "Atomic<Phase>"),
            (phase + "local schedule = b.priority\nschedule(b:confirmed_only(), 1):run(function() end)",
             "Confirmed<Phase>"),
            (BORROWED.replace("ev.quest", "ev.health"), "Key 'health' not found in table 'QuestEvent'"),
        ]:
            with self.assertRaises(ValueError, msg=code) as caught:
                self.analyze(code)
            diagnostic = str(caught.exception)
            self.assertEqual(diagnostic.count("TypeError:"), 1, code)
            self.assertIn(problem, diagnostic, code)

    def test_direct_chain_check_rejects_dot_calls_and_borrowed_methods(self):
        # A borrowed generic method with a matching callback can type-check.
        # The semantic pass requires a single direct colon chain regardless.
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            self.skipTest("Luau preview needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            self.skipTest(str(error))
        binary, index = m7_needs.parser_binary(), m7_api.inventory()
        for code in (DOT_CALL, BORROWED):
            root = m7_needs.parse("--!strict\n--@sim\n" + code, binary=binary)
            with self.subTest(code=code), self.assertRaisesRegex(ValueError, "finish a Rule or Query chain directly"):
                m7_needs.infer(root, "sim", index)

    def test_arguments_and_inferred_payloads_after_scheduling(self):
        phase = scheduling.source("".join(scheduling.MODIFIERS)).split("\n", 2)[2]
        quest = ('Rule.when(Events.quest_started, {key = "harbor_watch"})'
                 ':cooldown(1):priority(2):confirmed_only():atomic()'
                 ':run(function(ev) local _id: QuestId = ev.quest end)')
        self.analyze(phase + quest)
        errors = [
            (phase.replace("0xffffffff", '"3"'), "but got 'string'"),
            (phase.replace(":priority(2)", ":priority(false)"), "but got 'boolean'"),
            (phase.replace(":confirmed_only()", ":confirmed_only(1)"), "Argument count mismatch"),
            (phase.replace("ev.phase", "ev.phaze"), "'phaze'"),
            (phase.replace("ev.health", "ev.heath"), "'heath'"),
            (phase.replace("assert(ev.health > 0)", "ev.health = 0"), "is read-only"),
            (quest.replace("ev.quest", "ev.health"), "'health'"),
        ]
        with self.assertRaises(ValueError) as caught:
            self.analyze("\n".join(call.strip() for call, _ in errors))
        *diagnostics, version = str(caught.exception).splitlines()
        self.assertEqual(version, m7_edit.CONFIRM_ANALYZER.strip())
        self.assertEqual(len(diagnostics), len(errors), diagnostics)
        for line, ((_, token), error) in enumerate(zip(errors, diagnostics), 3):
            self.assertRegex(error, rf"^signals\.luau:{line}:\d+: TypeError:")
            self.assertIn(token, error)


if __name__ == "__main__":
    unittest.main()
