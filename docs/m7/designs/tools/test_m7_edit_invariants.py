"""The combined edit pilot checks syntax-level invariants without running a script."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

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


class EditInvariants(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            raise unittest.SkipTest("Luau preview needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            raise unittest.SkipTest(str(error))
        cls.session = m7_needs.EditSession()

    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.path = Path(work.name, "my edit.luau")

    def reject(self, name, source, at, message):
        self.path.write_text(source, encoding="utf-8")
        with patch.object(m7_edit, "analyze") as analyze:
            report = m7_needs.check_example(name, self.path, "unused", session=self.session)
            analyze.assert_not_called()
        self.assertEqual((report["ok"], report["phase"]), (False, "pilot"), report)
        self.assertEqual(set(report), {"ok", "phase", "starter", "source", "mode", "diagnostics"})
        diagnostic, = report["diagnostics"]
        before = source[:source.index(at)]
        self.assertEqual(diagnostic["source"], str(self.path))
        self.assertEqual(diagnostic["line"], before.count("\n") + 1)
        self.assertEqual(diagnostic["column"], len(before.split("\n")[-1].encode()) + 1)
        self.assertIn(message, diagnostic["message"])

    def test_literal_limits_on_parsed_values_and_original_byte_columns(self):
        for name, old, label, maximum in [
            ("surge", "max_hits = 8", "max_hits", 64),
            ("beacon", '"light_beacon", 1', "delta", 4294967295),
        ]:
            for bad in ["0", "-1", "1.5", "1e999", str(maximum + 1), hex(maximum + 1)]:
                with self.subTest(name=name, bad=bad):
                    value = "--[[é]] (" + bad + " :: number)"
                    source = m7_api.starter(name).replace(old, old[:-1] + value)
                    self.reject(name, source, bad + " :: number", f"{label} must be a whole number in 1..{maximum}")

    def test_scene_submissions_require_an_immediate_result_test(self):
        scene = m7_api.starter("scene")
        for command in ("Stage.anim.start_scene", "Stage.anim.set_scene_tempo"):
            before, after = scene.split("local err = " + command)
            arguments, _, guard = after.partition("\n")
            tail = guard[guard.index("\nend)"):]
            for prefix, branch in [("", ""), ("local _ = ", ""), ("local err = ", ""),
                                   ("local err = ", "\n    if err then end"),
                                   ("local err = ", "\n    err = nil\n    if err then return end")]:
                with self.subTest(command=command, prefix=prefix, branch=branch):
                    edit = before + prefix + command + arguments + branch + tail
                    self.reject("scene", edit, command, "SAP013 pilot: check the outer " + command)
        # The wrapper exposes two of the four D2 controls. Diagnose discarded
        # submissions for the other two before the wrapper's type check.
        for command in ("Stage.anim.stop_scene", "Stage.anim.set_scene_intensity"):
            self.reject("scene", scene + command + "()\n", command, "SAP013 pilot")

    def test_draw_literal_bounds_are_signed_and_inclusive(self):
        surge = m7_api.starter("surge")
        for lo, hi, error, message in [
            ("-2147483649", "6", "-2147483649", "lo must be a whole number"),
            ("state.charges", "0x80000000", "0x80000000", "hi must be a whole number"),
            ("1.25", "state.charges", "1.25", "lo must be a whole number"),
            ("0", "1e999", "1e999", "hi must be a whole number"),
            ("6", "-3 :: number", "-3 :: number", "hi must be greater than or equal"),
        ]:
            with self.subTest(lo=lo, hi=hi):
                self.reject("surge", surge.replace("stream, 0, 6", f"stream, {lo}, {hi}"), error, message)

    def test_module_bindings_and_handler_commands_have_distinct_lifetimes(self):
        for call in ('Save.state("beacon_log", { watches = 0 })', 'Rng.fork("rift_surge_arc")',
                     'StateMachine.define("patrol", {})', 'Timeline.define("patrol", {})'):
            for block in ("do {} end", "if false then {} end", "local function f() {} end",
                          "Rule.when(Events.phase):run(function() {} end)"):
                source = "--!strict\n--@sim\n" + block.format("local value = " + call)
                with self.subTest(source=source):
                    self.reject("sim", source, call, "local at module scope")
        whistle = m7_api.starter("whistle")
        command = 'World.set_flag("signal_heard", true)'
        for use in ("local err = " + command, "if " + command + " then return end"):
            source = whistle.replace("Rule.when", use + "\nRule.when")
            self.reject("whistle", source, command, "into a :run handler")

    def test_ward_requires_signed_values_and_a_live_snapshot(self):
        ward = m7_api.starter("ward")
        for value in ("-2147483649", "2147483648", "0x80000000", "1.25", "1e999", "true", '"1"'):
            with self.subTest(value=value):
                edit = ward.replace('"ward_answered", 1', f'"ward_answered", ({value} :: number)')
                self.reject("ward", edit, value + " :: number", "whole number in -2147483648..2147483647")
        read = 'World.flag("ward_lit")'
        for guard in (read, "not " + read, read + " ~= nil", read + " and true",
                      'World.flag("ward_answered") == 0 and ' + read,
                      'World.flag("ward_answered") == 0 or not (' + read + ' :: number)'):
            self.reject("ward", ward.replace(read + " < 1", guard), read, "Zero is truthy")
        source = ward.replace("Rule.when", "local lit = " + read + "\nRule.when")
        self.reject("ward", source, read, "into a :run handler")
        unchecked = ward.replace("local err = ", "").replace("if err then return end", "")
        self.reject("ward", unchecked, "World.set_flag", "SAP013 pilot: discarded")

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_ward_signed_edges_and_boolean_starters_use_separate_schemas(self):
        ward = m7_api.starter("ward")
        for value in ("-2147483648", "-4", "0", "2147483647", 'World.flag("ward_lit")',
                      'World.flag("ward_lit") > 1 and World.flag("ward_lit") or 0',
                      'if World.flag("ward_lit") > 1 then 2 else World.flag("ward_lit")'):
            with self.subTest(value=value):
                self.path.write_text(ward.replace('"ward_answered", 1', f'"ward_answered", {value}'),
                                     encoding="utf-8")
                row = m7_needs.check_example("ward", self.path, os.environ["LUAU_ANALYZER"], session=self.session)
                self.assertTrue(row["ok"], row)
                self.assertEqual(row["namespace_mask"], "0x08008001")
        whistle = m7_api.starter("whistle")
        for value in ("true", "false"):
            self.path.write_text(whistle.replace("true", value), encoding="utf-8")
            row = m7_needs.check_example("whistle", self.path, os.environ["LUAU_ANALYZER"], session=self.session)
            self.assertTrue(row["ok"], row)

    def test_beacon_journal_is_declared_once_at_installation(self):
        beacon = m7_api.starter("beacon")
        declaration = 'local journal = Save.state("beacon_log", { watches = 0 })'
        moved = beacon.replace(declaration, "").replace(":run(function()", ":run(function()\n        " + declaration)
        self.reject("beacon", moved, "Save.state", "local at module scope")
        runner = luau_check.build()
        duplicate = declaration.replace("journal", "copy")
        self.reject("beacon", beacon + duplicate.replace('"beacon_log"', r'"beacon\x5flog"'),
                    r'"beacon\x5flog"', "duplicate Save.state declaration")
        for source, expected in [
            (beacon, None),
            (moved, "missing beacon_log declaration at installation"),
            (beacon + duplicate, "declare beacon_log once during installation"),
            (beacon.replace(":run(function()", ":run(function()\n        " + duplicate),
             "declare beacon_log once during installation"),
        ]:
            with self.subTest(source=source):
                run = subprocess.run([runner, "pilot", self.path.name], capture_output=True, text=True,
                                     input=m7_api.assemble("beacon", author=source), timeout=30)
                self.assertEqual(run.returncode, 1 if expected else 0, run.stderr)
                if expected:
                    self.assertIn(expected, run.stderr)

    def test_state_writes_cannot_run_at_installation(self):
        beacon = m7_api.starter("beacon")
        for stmt in ('journal["watches"] += 1', 'journal.watches = 1',
                     '(journal :: Log).watches += 1', 'journal[key] = 1'):
            source = beacon.replace("Rule.when", f"do --[[é]] {stmt} end\nRule.when", 1)
            with self.subTest(stmt=stmt):
                self.reject("beacon", source, stmt, "move Save.state writes")
        source = beacon.replace("local journal =", "local _, journal = 0,")
        self.reject("beacon", source + 'journal["watches"] = 2', 'journal["watches"]', "move Save.state writes")

    def test_state_access_keys_and_defaults(self):
        beacon = m7_api.starter("beacon")
        for stmt in ("local copy = journal; copy.watches += 1", "local holder = {save=journal}",
                     "assert(journal.watches == 0)"):
            source = beacon.replace("Rule.when", stmt + "\nRule.when", 1)
            with self.subTest(stmt=stmt):
                self.reject("beacon", source, stmt[stmt.index("journal"):], "access Save.state")
        self.reject("beacon", beacon + "journal = {watches=0}", "journal = {", "keep the Save.state binding")
        for default, message in [("1e999", "finite"), ("0 / 0", "finite"), ("math.huge", "finite"),
                                 ("math.nan", "finite"), ("nil", "annotate nil")]:
            with self.subTest(default=default):
                self.reject("beacon", beacon.replace("watches = 0", "watches = " + default), default, message)
        for key in ('""', "name"):
            source = beacon + "local _ = Save.state(" + key + ", {watches=0})"
            with self.subTest(key=key):
                self.reject("beacon", source, key, "literal Save.state key")

    def test_transaction_return_does_not_abort_staged_commands(self):
        sim = m7_api.starter("sim")
        move = 'Combat.force_move(ev.actor, "phase_shift")'
        runner = luau_check.build()
        for body in ("local _ = {}", "local fault = {}",
                     "if {} then return end", "if nil ~= ({}) then return end",
                     "local fault = {}; if fault then return end",
                     "local fault = {}; if fault then return end; tx:check(fault)",
                     "local fault = {}; if not fault then tx:check(fault) end",
                     "local fault = {}; if fault then return else tx:check(fault) end",
                     "local fault = {}; if ev.health == 0 then tx:check(fault) end",
                     "local fault = {}; do local fault = nil; tx:check(fault) end",
                     "local fault = {}; fault = nil; tx:check(fault)",
                     "local fault = {}; tx:check(nil)"):
            source = sim.replace("tx:check(" + move + ")", body.format(move))
            with self.subTest(body=body):
                self.reject("sim", source, move, "SAP013 pilot: check Combat.force_move with tx:check")
                run = subprocess.run([runner, "pilot", self.path.name], capture_output=True, text=True,
                                     input=m7_api.assemble("sim", author=source), timeout=30)
                self.assertEqual(run.returncode, 1, run.stderr)
                self.assertIn("move denial must abort the group", run.stderr)
        whistle = m7_api.starter("whistle").replace("local err =", "local _ =").replace("if err then return end", "")
        self.reject("whistle", whistle, "World.set_flag", "SAP013 pilot: unused World.set_flag")
        overwritten = m7_api.starter("whistle").replace("if err then", "err = nil; if err then")
        self.reject("whistle", overwritten, "World.set_flag", "overwritten World.set_flag")

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_checked_results_can_be_guarded_or_reused_after_check(self):
        sim = m7_api.starter("sim")
        move = 'Combat.force_move(ev.actor, "phase_shift")'
        runner = luau_check.build()
        for use in ("local fault = {}; if fault then tx:check(fault) end",
                    "local fault = {}; if nil ~= fault then tx:check(fault) end",
                    "local fault = {}; if not fault then return end; tx:check(fault)",
                    "local fault = {}; tx:check(fault); fault = nil",
                    "local fault: Fault? = nil; fault = {}; tx:check(fault)",
                    "local fault = {}; for i=1,1 do assert(i==1) end; tx:check(fault)",
                    "local fault = {}; for i=1,2 do if i==1 then continue else break end end; tx:check(fault)",
                    "local fault: Fault? = nil; for i=1,2 do fault = {}; break end; tx:check(fault)",
                    "local fault = if ev.phase == 1 then {} else nil; tx:check(fault)"):
            source = sim.replace("tx:check(" + move + ")", use.format(move))
            with self.subTest(use=use):
                self.path.write_text(source, encoding="utf-8")
                report = m7_needs.check_example("sim", self.path, os.environ["LUAU_ANALYZER"], session=self.session)
                self.assertTrue(report["ok"], report)
                run = subprocess.run([runner, "pilot", self.path.name], capture_output=True, text=True,
                                     input=m7_api.assemble("sim", author=source), timeout=30)
                self.assertEqual(run.returncode, 0, run.stderr)

    def test_explicit_query_uses_the_outer_transaction_parameter(self):
        # These are SDK-level shapes. The Surge fixture exposes only the
        # implicit form, so exercise the command pass on the actual parse.
        source = ("Rule.when(Events.field_reaction):run(function() "
                  "if Tx.run(function(scope) Query.actors_near():each(function(hit) "
                  "local fault = Combat.damage(hit.actor) CHECK end) end) then return end end)")
        for use in ("scope:check(fault)", "scope:require(nil == fault, 'denied')",
                    "scope:require(not fault, 'denied')"):
            with self.subTest(use=use):
                root = m7_needs.parse(source.replace("CHECK", use), binary=self.session.binary, edit=True)
                m7_needs.check_commands(root)
        for use in ("if fault then return end", "other:check(fault)", "scope:require(fault ~= nil, 'denied')"):
            with self.subTest(use=use), self.assertRaisesRegex(ValueError, "check Combat.damage with tx:check"):
                root = m7_needs.parse(source.replace("CHECK", use), binary=self.session.binary, edit=True)
                m7_needs.check_commands(root)

    def test_knell_two_record_reservation_is_per_group_and_per_path(self):
        runner = luau_check.build()
        move = 'Combat.force_move(ev.actor, "phase_shift")'
        for name, wrapper in [("sim", "tx:check({})"), ("atomic", "{}")]:
            first = wrapper.format(move)
            extra = wrapper.format(move.replace("(ev.", "( ev."))
            source = m7_api.starter(name)
            over = source.replace(first, first + "; " + extra)
            branched = source.replace(first, f"if ev.phase == 1 then {first} else {extra} end")
            with self.subTest(name=name):
                self.reject(name, over, "Combat.force_move( ev.", "Knell pilot reserves only two")
                with patch.object(m7_edit, "analyze"):
                    self.path.write_text(branched, encoding="utf-8")
                    report = m7_needs.check_example(name, self.path, "unused", session=self.session)
                    self.assertTrue(report["ok"], report)
                for edit, ok in ((over, False), (branched, True)):
                    run = subprocess.run([runner, "pilot", self.path.name], capture_output=True, text=True,
                                         input=m7_api.assemble(name, author=edit), timeout=30)
                    self.assertEqual(run.returncode, 0 if ok else 1, run.stderr)
                    if not ok:
                        self.assertIn("group exceeded its reservation", run.stderr)

    def test_knell_reservation_in_numeric_loops_respects_exits(self):
        runner = luau_check.build()
        move = 'Combat.force_move(ev.actor, "phase_shift")'
        for name in ("sim", "atomic"):
            call = f"tx:check({move})" if name == "sim" else move
            for loop, ok in (("for i=1,2 do {} end", False),
                             ("for i=2,1,-1 do {} end", False),
                             ("for i=0,0.5,0.5 do {} end", False),
                             ("for i=1,3 do {}; continue end", False),
                             ("for i=1,2 do for j=1,1 do {} end end", False),
                             # The VM takes the descending test for either sign of zero.
                             # Every nonterminating case below hits the host reservation.
                             ("for i=1,1,0 do {} end", False),
                             ("for i=2,1,(-0 :: number) do {}; continue end", False),
                             ("for i=1,2,0 do {0} end; {0}", True),
                             ("for i=1,1,0 do {}; break end", True),
                             ("for i=1,1,0 do {}; return end", True),
                             ("for i=1,1,0 do {0}; return end; {0}; {0}", True),
                             ("while true do {} end", False),
                             ("while (0 :: number) do if false then break end; {} end", False),
                             ("while -1 do {} end", False),
                             ("local go = true; while go do {} end", False),
                             ("local go = true; while go do {}; go = false end", True),
                             ("local stop = false; repeat {} until stop", False),
                             ("repeat {}; continue until false", False),
                             ("repeat {} until not true", False),
                             ("while true do {}; break end", True),
                             ("repeat {}; return until false", True),
                             ("repeat {} until 0", True),
                             ("for i=1,0 do {0} end; {0}", True),
                             ("for i=1,1 do {} end", True),
                             ("for i=2,1,-2 do {} end", True),
                             ("for i=1,2 do {}; break end", True),
                             ("for i=1,2 do {}; return end", True),
                             ("for i=1,2 do for j=1,1 do if i==j then {} end end end", True),
                             ("for i=1,2 do if i == 1 then {} end end", True)):
                with self.subTest(name=name, loop=loop):
                    source = m7_api.starter(name).replace(call, loop.format(call))
                    if not ok:
                        self.reject(name, source, move, "Knell pilot reserves only two")
                    else:
                        self.path.write_text(source, encoding="utf-8")
                        with patch.object(m7_edit, "analyze"):
                            report = m7_needs.check_example(name, self.path, "unused", session=self.session)
                        self.assertTrue(report["ok"], report)
                    run = subprocess.run([runner, "pilot", self.path.name], capture_output=True, text=True,
                                         input=m7_api.assemble(name, author=source), timeout=30)
                    self.assertEqual(run.returncode, 0 if ok else 1, run.stderr)
                    if not ok:
                        self.assertIn("group exceeded its reservation", run.stderr)

    def test_pending_fault_cannot_escape_the_loop_or_be_overwritten_on_the_back_edge(self):
        move = 'Combat.force_move(ev.actor, "phase_shift")'
        for use in ("local m = {}; for i=1,1 do if m then return end end; tx:check(m)",
                    "local m: Fault? = nil; for i=1,2 do m = {} end; tx:check(m)",
                    "local m: Fault? = nil; for i=1,2 do m = {}; continue end; tx:check(m)"):
            with self.subTest(use=use):
                source = m7_api.starter("sim").replace("tx:check(" + move + ")", use.format(move))
                self.reject("sim", source, move, "SAP013 pilot: check Combat.force_move")

    def test_plain_handlers_transactions_and_shared_locals(self):
        sim = m7_api.starter("sim")
        surge = m7_api.starter("surge").replace(":atomic()", "")
        beacon = m7_api.starter("beacon")
        quest = m7_api.starter("quest")
        saddle = m7_api.starter("saddle")
        witness = m7_api.starter("witness").replace("local err = ", "").replace("if err then return end", "")
        for name, source, command in [
            ("sim", sim.replace("tx:check(Ai.set_brain", "Ai.set_brain").replace('"tolling"))', '"tolling")'),
             "Ai.set_brain"),
            ("sim", sim.replace('"tolling"))', '"tolling"));').replace("tx:check(Combat.force_move",
             "(Combat.force_move)").replace('"phase_shift"))', '"phase_shift")'), "(Combat.force_move)"),
            ("witness", witness, "World.set_flag"),
            ("saddle", saddle.replace("local mountErr = ", "").replace("if mountErr then return end", ""),
             "Mounts.mount"),
            ("saddle", saddle.replace("local flagErr = ", "").replace("if flagErr then return end", ""),
             "World.set_flag"),
            ("quest", quest.replace(":atomic()", "", 1), "StateMachine.start"),
            ("quest", quest.replace(":atomic():run(finish)", ":run(finish)", 1), "StateMachine.transition"),
            ("surge", surge, "Combat.damage"),
            ("surge", surge.replace("Combat.damage", "local err = Combat.damage"), "Fields.apply_gauge"),
            ("beacon", beacon.replace(":atomic()", "", 1), "Quest.advance"),
            ("beacon", beacon.replace(":atomic()\n    :run(function()", ":run(function()"), "Codex.discover"),
        ]:
            with self.subTest(command=command):
                self.reject(name, source, command, "SAP013 pilot: discarded " + command.strip("()"))

    def test_nested_functions_do_not_inherit_implicit_checks(self):
        atomic = m7_api.starter("atomic")
        for opening in ("local function inner()", "local inner = function()", "if Tx.run(function(tx)"):
            with self.subTest(opening=opening):
                close = "end) then return end" if opening.startswith("if") else "end"
                source = atomic.replace("Ai.set_brain", opening + "\n            Ai.set_brain")
                source = source.replace("Combat.force_move", close + "\n        Combat.force_move")
                self.reject("atomic", source, "Ai.set_brain", "SAP013 pilot: discarded Ai.set_brain")

    def test_grant_only_still_reports_unchecked_commands_and_out_of_range_literals(self):
        source = m7_api.starter("surge").replace(":atomic()", "").replace("max_hits = 8", "max_hits = 0")
        self.path.write_text(source, encoding="utf-8")
        report = m7_needs.preview(self.path, session=self.session)
        self.assertEqual(report["sites"], list(m7_api.literal_sites(source)))

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_event_payloads_and_optional_filter_across_edit_and_pilot(self):
        quest = m7_api.starter("quest") + (
            'Rule.when(Events.objective_changed, { key = "harbor_watch" })\n'
            '    :atomic():run(function(ev)\n'
            '        assert(ev.objective == "recover_lens" and ev.outcome == "failed", "wrong change")\n'
            '    end)\n'
        )
        surge = m7_api.starter("surge").replace(', { reaction = "arcane_overload" }', "")
        runner = luau_check.build()
        for name, source, failure in [
            ("quest", quest, None),
            ("quest", quest.replace("recover_lens", "light_beacon"), "wrong change"),
            ("surge", surge, "B2 surge fixture requires the arcane_overload filter"),
        ]:
            with self.subTest(name=name, failure=failure):
                self.path.write_text(source, encoding="utf-8")
                report = m7_needs.check_example(name, self.path, os.environ["LUAU_ANALYZER"], session=self.session)
                self.assertTrue(report["ok"], report)
                run = subprocess.run([runner, "pilot", self.path.name], capture_output=True, text=True,
                                     input=m7_api.assemble(name, author=source), timeout=30)
                self.assertEqual(run.returncode, 1 if failure else 0, run.stderr)
                if failure:
                    self.assertIn(failure, run.stderr)
        for name, source, message in [
            ("quest", quest.replace("assert(ev.objective", 'ev.outcome = "failed"\n        assert(ev.objective'),
             "read-only"),
            ("quest", quest.replace("Events.objective_changed", "Events.quest_completed"), "Key 'objective'"),
            ("surge", surge.replace("Events.field_reaction", 'Events.field_reaction, { reaction = "other" }'),
             '"other"'),
        ]:
            with self.subTest(name=name, expected=message):
                self.path.write_text(source, encoding="utf-8")
                report = m7_needs.check_example(name, self.path, os.environ["LUAU_ANALYZER"], session=self.session)
                self.assertEqual((report["ok"], report["phase"]), (False, "strict"), report)
                self.assertIn(message, report["diagnostics"][0]["message"])

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_accepted_literals_computed_values_and_result_uses(self):
        sim = m7_api.starter("sim")
        surge = m7_api.starter("surge")
        beacon = m7_api.starter("beacon")
        brain = 'Ai.set_brain(ev.actor, "tolling")'
        returned = sim.replace("tx:check(" + brain + ")", "local function apply() return " + brain +
                               " end\n            tx:check(apply())")
        bound = sim.replace("tx:check(" + brain + ")", "local fault = " + brain + "\n            tx:check(fault)")
        shadow = m7_api.starter("witness") + "local Ai = {set_brain = function() end}\nAi.set_brain()\n"
        scene = m7_api.starter("scene")
        direct = scene.replace("local err = Stage.anim", "if Stage.anim").replace(")\n    if err ~= nil", ") ~= nil")
        saddle = m7_api.starter("saddle")
        for name, source in [
            ("scene", direct),
            ("scene", scene.replace("local err =", "local fault =").replace("if err ~= nil", "if nil ~= fault")),
            ("saddle", saddle.replace(', 1, "take_saddle"', ', 0, "take_saddle"')),
            ("saddle", saddle.replace(', 1, "take_saddle"', ', 65535, "take_saddle"')),
            ("surge", surge.replace("max_hits = 8", '["max_hits"] = 0b1')),
            ("surge", surge.replace("max_hits = 8", "max_hits = 6.4e1")),
            ("surge", surge.replace("max_hits = 8", "max_hits = 1 + state.charges")),
            ("surge", surge.replace("stream, 0, 6", "stream, -0x80000000, 0x7fffffff")),
            ("surge", surge.replace("stream, 0, 6", "stream, -9, -9")),
            ("surge", surge.replace("stream, 0, 6", "stream, state.charges, 1 + state.charges")),
            ("beacon", beacon.replace('"light_beacon", 1', '"light_beacon", 0xffff_ffff')),
            ("beacon", beacon.replace('"light_beacon", 1', '"light_beacon", journal.watches')),
            ("beacon", beacon.replace("local journal = Save.state",
                                      'do local journal = {watches=0}; journal["watches"] += 1 end\n'
                                      'local journal = Save.state')),
            ("beacon", beacon.replace('journal.watches += 1', 'journal["watches"] += 1')),
            ("sim", returned), ("sim", bound), ("witness", shadow),
            ("sim", bound.replace("tx", "scope").replace("scope:check(fault)", "scope:check((fault :: Fault?))")),
            ("quest", m7_api.starter("quest").replace("local function finish(", "local finish = function(")),
        ]:
            with self.subTest(name=name, source=source):
                self.path.write_text(source, encoding="utf-8")
                report = m7_needs.check_example(name, self.path, os.environ["LUAU_ANALYZER"], session=self.session)
                self.assertTrue(report["ok"], report)


if __name__ == "__main__":
    unittest.main()
