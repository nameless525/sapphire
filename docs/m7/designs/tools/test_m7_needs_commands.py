"""Compare expression-level pilot checks with the trusted Knell and Ward hosts."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import luau_check, m7_api as api, m7_edit, m7_needs as needs
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api as api
    import m7_edit
    import m7_needs as needs


MOVE = 'Combat.force_move(ev.actor, "phase_shift")'
ORDER = 'Combat.force_move(guard, "overhead")'
ANSWER = 'World.set_flag("ward_answered", 1)'
GUARD = 'if not guard or not Actor.is_alive(guard) then return end'


class CommandExpressions(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            raise unittest.SkipTest("Luau preview needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            raise unittest.SkipTest(str(error))
        work = tempfile.TemporaryDirectory()
        cls.addClassCleanup(work.cleanup)
        cls.path = Path(work.name, "command expression.luau")
        cls.session, cls.runner = needs.EditSession(), luau_check.build()
        cls.knell, cls.ward = map(api.starter, ("atomic", "ward_order"))

    def verify(self, name, source, error=None, denied=None, at=None):
        self.path.write_text(source, encoding="utf-8")
        if error or not os.environ.get("LUAU_ANALYZER"):
            with patch.object(m7_edit, "analyze") as analyze:
                row = needs.check_example(name, self.path, "unused", session=self.session)
                if error:
                    analyze.assert_not_called()
        else:
            row = needs.check_example(name, self.path, os.environ["LUAU_ANALYZER"], session=self.session)
        self.assertEqual(row["ok"], not error, row)
        if error:
            self.assertFalse({"namespace_mask", "sites", "subscriptions"} & row.keys())
            issue, = row["diagnostics"]
            self.assertIn(error, issue["message"])
            if at:
                prefix = source[:source.rindex(at)]
                self.assertEqual(issue["line"], prefix.count("\n") + 1)
                self.assertEqual(issue["column"], len(prefix.split("\n")[-1].encode()) + 1)
        run = subprocess.run([self.runner, "pilot", self.path.name], capture_output=True, text=True,
                             input=api.assemble(name, author=source), timeout=10)
        self.assertEqual(run.returncode, int(denied is not None), run.stderr)
        if denied:
            self.assertIn(denied, run.stderr)

    def test_wrapped_results_keep_the_command_site_and_live_guard(self):
        for condition in ("if {} ~= nil then return end", "if nil ~= {} then return end",
                          "if not ({} == nil) then return end", "local failed = {} ~= nil; if failed then return end",
                          "if not {} then else return end", "if {} == nil then else return end",
                          "if type({}) ~= 'nil' then return end", "if ({{result = {}}}).result then return end"):
            with self.subTest(condition=condition):
                extra = self.knell.replace(MOVE, MOVE + "\n        " + condition.format(MOVE))
                self.verify("atomic", extra, "only two command records", "group exceeded its reservation", MOVE)
                valid = self.ward.replace(ORDER, condition.format(ORDER))
                self.verify("ward_order", valid)
                unsafe = valid.replace(" or not Actor.is_alive(guard)", "").replace(
                    ANSWER, condition.format(ANSWER).replace("failed", "another"))
                self.verify("ward_order", unsafe, "check Actor.is_alive", "order for defeated guard", ORDER)

    def test_only_evaluated_arms_establish_the_order(self):
        for expr in (
            "if not guard or not Actor.is_alive(guard) or @ then return end; #",
            "if guard and Actor.is_alive(guard) and @ == nil then # end",
            "if not guard then return end; "
            'if (Actor.is_alive(guard) and World.flag("ward_lit") ~= 0) == false then return end; @; #',
        ):
            with self.subTest(expr=expr):
                src = self.ward.replace(GUARD, "").replace(ANSWER, "")
                self.verify("ward_order", src.replace(ORDER, expr.replace("@", ORDER).replace("#", ANSWER)))
        for replacement in (
            "if @ ~= nil or # ~= nil then return end",
            "for i=2,1,0 do @; break end; #",
            "while 0 do @; break end; #",
            'local failed = if World.flag("ward_lit") == 1 then @ else @; if failed then return end; #',
            'if ({ok=false})[@ or "ok"] then return end; #',
        ):
            with self.subTest(replacement=replacement):
                src = self.ward.replace(ANSWER, "").replace(ORDER, replacement.replace("@", ORDER).replace("#", ANSWER))
                self.verify("ward_order", src)
        for before in ("if false and @ then return end; #", "if # ~= nil or @ ~= nil then return end",
                       "for i=1,2,0 do @ end; #",
                       'if World.flag("ward_lit") < 0 and @ then return end; #'):
            with self.subTest(before=before):
                src = self.ward.replace(ANSWER, "").replace(ORDER, before.replace("@", ORDER).replace("#", ANSWER))
                self.verify("ward_order", src, "before World.set_flag", "answer without ward order", ANSWER)

    def test_paths_and_forwarded_commands_use_the_selected_reservation(self):
        choice = f"local result = if ev.phase == 1 then {MOVE} else {MOVE}; if result then return end"
        self.verify("atomic", self.knell.replace(MOVE, choice))
        self.verify("atomic", self.knell.replace(MOVE, f"{MOVE}; if false and {MOVE} then return end"))
        forward = "local function issue() return {} end; local apply = issue; if apply() then return end"
        self.verify("ward_order", self.ward.replace(ORDER, forward.format(ORDER)))
        for extra, error in (
            (choice, "only two command records"),
            (forward.format(MOVE), "only two command records"),
            (f"local cb = {{apply=function() return {MOVE} end}}; if cb.apply() then return end",
             "call the command directly"),
            ('if Combat["force_move"](ev.actor, "phase_shift") then return end', "direct host call"),
            ('local other = Combat.force_move; if other(ev.actor, "phase_shift") then return end', "direct host call"),
        ):
            with self.subTest(extra=extra):
                self.verify("atomic", self.knell.replace(MOVE, MOVE + "; " + extra), error,
                            "group exceeded its reservation")

    def test_repeat_continue_evaluates_until_but_break_and_return_skip_it(self):
        for body in (
            "@; repeat continue until @ == nil",
            "@; repeat if ev.phase == 1 then continue end; break until @ == nil",
            "for i=1,2 do repeat continue until @ == nil end",
            "for i=1,2 do local skip=false; if skip then break end; @ end",
            "@; while @ == nil do break end",
        ):
            with self.subTest(body=body):
                self.verify("atomic", self.knell.replace(MOVE, body.replace("@", MOVE)),
                            "only two command records", "group exceeded its reservation", MOVE)
        for body in (
            "repeat continue until @ == nil",
            "repeat @; break until @ == nil",
            "repeat @; return until @ == nil",
            "repeat while true do break end; continue until @ == nil",
            "while @ == nil do break end",
        ):
            with self.subTest(body=body):
                self.verify("atomic", self.knell.replace(MOVE, body.replace("@", MOVE)))

    def test_ward_order_only_uses_paths_that_exit_the_loop(self):
        for body in (
            "repeat continue until @ == nil",
            "local i=0; while true do i+=1; if i<2 then continue end; @; break end",
            "local i=0; repeat i+=1; if i==2 then @; break end until false",
            "local i=0; repeat i+=1; while true do break end; if i<2 then continue end; @; break until false",
        ):
            with self.subTest(body=body):
                self.verify("ward_order", self.ward.replace(ORDER, body.replace("@", ORDER)))
        for body in (
            "repeat break until @ == nil",
            'while true do if World.flag("ward_lit") >= 1 then break end; @; break end',
            'repeat if World.flag("ward_lit") >= 1 then continue end; @ until true',
            'repeat if World.flag("ward_lit") >= 1 then continue end; @ until World.flag("ward_lit") >= 1',
        ):
            with self.subTest(body=body):
                self.verify("ward_order", self.ward.replace(ORDER, body.replace("@", ORDER)),
                            "before World.set_flag", "answer without ward order", ANSWER)

    def test_nested_return_stops_a_second_transaction_only_on_a_forced_trip(self):
        source = api.starter("sim")
        start = source.index("local err = Tx.run")
        end = source.index("if err then return end") + len("if err then return end")
        transaction = source[start:end]
        for tail, allowed in (
            ("for j=1,1 do return end", True),
            ("local go=true; while go do return end", True),
            ("repeat repeat break until true; return until false", True),
            ("repeat if i==1 then return end until false", True),
            ("for j=1,1 do break end", False),
            ("while ev.phase==2 do return end", False),
            ("if ev.phase==2 then repeat return until true end", False),
        ):
            with self.subTest(tail=tail):
                edit = source.replace(transaction, f"for i=1,2 do {transaction}; {tail} end")
                if allowed:
                    self.verify("sim", edit)
                else:
                    self.verify("sim", edit, "Tx.run can repeat", "only one transaction", "Tx.run")

    def test_pending_fault_must_be_checked_on_every_loop_exit(self):
        source = api.starter("sim")
        for body, allowed in (
            ("for i=1,1 do tx:check(m) end", True),
            ("while true do tx:check(m); break end", True),
            ("local i=0; repeat i+=1; if i<2 then continue end; tx:check(m); break until false", True),
            ("while ev.phase==2 do tx:check(m); break end", False),
            ("if ev.phase==2 then repeat tx:check(m) until true end", False),
        ):
            with self.subTest(body=body):
                edit = source.replace(f"tx:check({MOVE})", f"local m={MOVE}; {body}")
                if allowed:
                    self.verify("sim", edit)
                else:
                    self.verify("sim", edit, "check Combat.force_move", "move denial must abort", MOVE)

    def test_continue_can_reach_a_failed_installation_test(self):
        source = api.starter("saddle")
        listener = "Rule.when(Events.mount_result"
        for loop, denied in (
            ('repeat continue until error("halt")', "halt"),
            ("repeat for i=1,1 do break end; continue until assert(false)", "assertion failed"),
            ('repeat break until error("halt")', None),
        ):
            with self.subTest(loop=loop):
                edit = source.replace(listener, loop + "\n" + listener)
                self.verify("saddle", edit, "skip Events.mount_result" if denied else None, denied)

    def test_installation_if_expressions_only_stop_on_forced_exits(self):
        source = api.starter("saddle")
        listener = "Rule.when(Events.mount_result"
        for expr, denied, at in (
            ('if false then true else error("stop")', "stop", 'error("stop")'),
            ('if true then assert(false) else true', "assertion failed", 'assert(false)'),
            ('if true then (if false then true else error("stop")) else true', "stop", 'error("stop")'),
            ('if (if true then false else true) then true else error("stop")', "stop", 'error("stop")'),
            ('if math.abs(1) > 0 then error("stop") else assert(false)', "stop", "if math.abs"),
            ('if math.abs(1) > 0 then true else error("stop")', None, None),
            ('if math.abs(1) < 0 then error("stop") else true', None, None),
            ('if false then error("stop") else true', None, None),
            ('if true then true else error("stop")', None, None),
        ):
            with self.subTest(expr=expr):
                edit = source.replace(listener, "local _ = " + expr + "\n" + listener)
                self.verify("saddle", edit, "skip Events.mount_result" if denied else None, denied, at)
                if denied:
                    with self.assertRaisesRegex(ValueError, r"skip Events\.mount_result"):
                        needs.preview(self.path, session=self.session)
                else:
                    needs.preview(self.path, session=self.session)


if __name__ == "__main__":
    unittest.main()
