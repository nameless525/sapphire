"""Direct-call previews use a pinned real AST when the offline pilot is available."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import luau_check, m7_api, m7_edit, m7_needs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api
    import m7_edit
    import m7_needs


class PreviewFile(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.path = Path(work.name, "edited pilot.luau")


class PreviewTests(PreviewFile):
    def test_ambiguous_or_incomplete_edit_options_never_run(self):
        command = [sys.executable, "-ISB", m7_needs.__file__, "--source", self.path]
        for flags in (["--check-example", "sim"], ["--analyzer", "tool"], ["--source", "other"],
                      ["--check-example", "sim", "--check-example", "atomic", "--analyzer", "tool"]):
            with self.subTest(flags=flags):
                result = subprocess.run([*command, *flags], capture_output=True)
                self.assertEqual((result.returncode, result.stdout), (2, b""))

    def test_invalid_file_rejected_before_build(self):
        for data in (b"", b"--!strict\n--@test\n", b"\xff", b"\0", b"\r", b" " * (m7_edit.LIMIT + 1)):
            self.path.write_bytes(data)
            with self.subTest(data=data[:20]), self.assertRaises(ValueError):
                m7_needs.preview(self.path)


class OfflinePreviewTests(PreviewFile):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            raise unittest.SkipTest("Luau preview needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            raise unittest.SkipTest(str(error))
        cls.session = m7_needs.EditSession()

    def preview(self, body, mode="sim"):
        self.path.write_text("--!strict\n--@" + mode + "\n" + body, encoding="utf-8")
        return m7_needs.preview(self.path, session=self.session)

    def edit(self, name, source, analyzer="unused"):
        self.path.write_text(source, encoding="utf-8")
        return m7_needs.check_example(name, self.path, analyzer, session=self.session)

    def test_syntax_errors_keep_parser_advice_and_source_positions(self):
        for name, before, after, line, column, hint in (
            ("atomic", "and ev.health", "&& ev.health", 5, 30, "did you mean 'and'?"),
            ("stage", 'hp_ratio",', 'hp_ratio"', 5, 5, "Expected ','"),
            ("ward_order", "end)", "end", 7, 5, "to close '(' at line 4"),
        ):
            with self.subTest(name=name):
                source = m7_api.starter(name).replace(before, after, 1)
                report = self.edit(name, source)
                self.assertEqual((report["ok"], report["phase"]), (False, "pilot"))
                self.assertFalse(report.keys() & {"sites", "grants", "namespace_mask"})
                issue, = report["diagnostics"]
                self.assertEqual((issue["source"], issue["line"], issue["column"]), (str(self.path), line, column))
                self.assertIn(hint, issue["message"])
                for declarations in (True, False):
                    with self.assertRaises(ValueError) as raised:
                        m7_needs.parse(source, binary=self.session.binary, declarations_only=declarations)
                    self.assertEqual(str(raised.exception), f"{line}:{column}: " + issue["message"])

    def test_a_quoted_token_cannot_add_a_diagnostic_or_a_control_character(self):
        value = "Été 茶 💙\n9:9: second line\x1b[31m\x85\u2028\u202e"
        for extra in ("", "💙" * 500):
            source = "--!strict\n--@sim\n--[[é]] local [=[" + value + extra + "]=] = 1\n"
            issue, = self.edit("sim", source)["diagnostics"]
            self.assertEqual((issue["line"], issue["column"]), (3, 16))
            text = issue["message"]
            self.assertIn("Été 茶 💙", text)
            self.assertTrue(text.isprintable(), text)
            self.assertLessEqual(len(text), len("Luau syntax error: ") + 201)
            self.assertEqual(text.endswith("…"), bool(extra))
            self.assertNotIn("�", text)
        plain = subprocess.run([sys.executable, "-ISB", m7_needs.__file__, "--source", self.path],
                               capture_output=True, text=True)
        self.assertEqual((plain.returncode, plain.stdout, plain.stderr), (1, "", f"3:16: {text}\n"))

    def test_malformed_syntax_records_do_not_reach_the_caller(self):
        prefix = b"3:4: Luau syntax error: "
        for data in (b"", b"xyz", b"a", b"41\n2:5: extra", b"41" * 1025):
            run = subprocess.CompletedProcess([], 1, b"", prefix + data + b"\n")
            with patch.object(subprocess, "run", return_value=run), self.assertRaisesRegex(
                    ValueError, "^Luau parser failed$"):
                m7_needs.parse("ignored", binary=self.session.binary)

    def test_edit_spans_follow_original_literal_bytes_and_exclude_the_next_token(self):
        key = r'"ward_\x61nswer"'
        number = "- --[[sign]]\n    0x7"
        source = f'World.set_flag(--[[é]] {key}, ({number} :: number))'
        lines = source.encode().splitlines(keepends=True)

        def offset(line, column):
            return sum(map(len, lines[:line - 1])) + column - 1

        for declarations in (True, False):
            root = m7_needs.parse(source, edit=True, declarations_only=declarations, binary=self.session.binary)
            _, flag, minus = root.children[0].children
            self.assertEqual(flag.token, "ward_answer")
            cast, = minus.children
            self.assertEqual((minus.kind, cast.kind), ("minus", "cast"))
            for node, text in ((flag, key), (minus, number + " :: number"), (cast, "0x7 :: number"),
                               (cast.children[0], "0x7")):
                start = offset(node.line, node.column)
                end = offset(node.end_line, node.end_column)
                self.assertEqual(source.encode()[start:end], text.encode())

    def test_ward_signed_guards_across_statement_and_expression_forms(self):
        ward = m7_api.starter("ward")
        read = 'World.flag("ward_lit")'
        before = f"if {read} < 1 then return end"
        cases = (
            "if @ :: number then return end",
            "if true then return elseif (@ :: number) then return end",
            "while @ do return end",
            "repeat local _ = 1 until (@ :: number)",
            "local _ = if @ then 1 else 0",
            "if (if true then @ else 0) then return end",
            "local _ = (@ :: number) and 1 or 0",
            "local _ = @ or 1",
            "local _ = (@ and true) == true",
            "local _ = (if true then @ else 0) and true",
            "local can = true\n    local _ = can and @ and 1 or 0",
            "local can = true\n    local _ = (can and (@ :: number)) and 1 or 0",
            "if (@ :: number?) == nil then return end",
            "assert(@)",
            "local lit = @\n    local n = 1\n    if not lit or n ~= 0 then return end",
            "local lit = @\n    local function read() return not lit end\n    if read() then return end",
            "local lit = @\n    if lit then return end\n    lit = 0",
        )
        for template in cases:
            with self.subTest(template=template):
                body = template.replace("@", read)
                source = ward.replace(before, body)
                with patch.object(m7_edit, "analyze") as analyze:
                    row = self.edit("ward", source)
                    analyze.assert_not_called()
                self.assertEqual(row["phase"], "pilot", row)
                self.assertNotIn("namespace_mask", row)
                diagnostic, = row["diagnostics"]
                self.assertIn("Zero is truthy", diagnostic["message"])
                line = source.splitlines()[diagnostic["line"] - 1]
                self.assertTrue(line[diagnostic["column"] - 1:].startswith((read, "lit")), diagnostic)
        # An isolated grant estimate reports uses even in semantically bad edits.
        self.assertEqual(m7_needs.preview(self.path, session=self.session)["namespace_mask"], "0x08008001")

    def test_nonfinite_pilot_parameters_are_rejected_before_analysis(self):
        cases = (
            ("scene", "sequence, 1.0", "sequence, 1e999", "set_scene_tempo scale"),
            ("scene", "sequence, 1.0", "sequence, ((1 / (-0 :: number)))", "set_scene_tempo scale"),
            ("sim", ":run(", ":cooldown(math.huge):run(", ":cooldown"),
            ("sim", ":run(", ":priority(math.nan):run(", ":priority"),
            ("surge", "max_hits = 8", "max_hits = ((math.huge :: number))", "max_hits"),
            ("surge", "ev.origin, 12", "ev.origin, -math.huge", "radius"),
            ("surge", '"arcane", 1', '"arcane", 1e999', "apply_gauge amount"),
            ("surge", "18 + Rng.int(stream, 0, 6)", "math.huge", "damage amount"),
            ("surge", "0, 6", "0, 1 / (0)", "Rng.int hi"),
            ("beacon", '"light_beacon", 1', '"light_beacon", 0/0', "Quest.advance delta"),
            ("saddle", ', 1, "take_saddle"', ', math.huge, "take_saddle"', "seat"),
            ("receipts", "max_dist_m = 20", "max_dist_m = math.huge", "max_dist_m"),
            ("receipts", "chatter_ms = 60", "chatter_ms = ((0/0))", "chatter_ms"),
        )
        for name, before, after, parameter in cases:
            with self.subTest(name=name, parameter=parameter):
                starter = m7_api.starter(name)
                self.assertIn(before, starter)
                with patch.object(m7_edit, "analyze") as analyze:
                    row = self.edit(name, starter.replace(before, after, 1))
                    analyze.assert_not_called()
                self.assertFalse(row["ok"])
                self.assertNotIn("namespace_mask", row)
                phase = "grants" if parameter in (":cooldown", ":priority", "seat") else "pilot"
                self.assertEqual(row["phase"], phase, row)
                diagnostic, = row["diagnostics"]
                self.assertIn(parameter + " must be finite", diagnostic["message"])

    def test_finite_guards_respect_locals_and_dynamic_operands(self):
        for expr in ("((1 / 2) :: number)", "4 / denominator", "math.huge"):
            with self.subTest(expr=expr):
                # A local named math does not refer to the built-in library.
                parsed = m7_needs.parse(
                    "local math = {huge=3} local denominator = 4 local value = " + expr,
                    binary=self.session.binary, edit=True)
                number = parsed.children[-1]
                m7_needs.check_finite(number, "scale")
                self.assertIsNone(m7_needs.check_literal(number, "edits", 64))

    def test_ward_rejects_explicit_nonfinite_writes(self):
        for value in ("math.huge", "-(math.huge :: number)", "0 / 0", "1 / -0", "1 / (0 :: number)"):
            with self.subTest(value=value):
                source = m7_api.starter("ward").replace('"ward_answered", 1', f'"ward_answered", {value}')
                row = self.edit("ward", source)
                self.assertEqual(row["phase"], "pilot", row)
                self.assertIn("signed value must be finite", row["diagnostics"][0]["message"])

    def test_edit_parser_distinguishes_ward_gate_operator_from_its_inverse(self):
        for op in (">=", "<=", ">", "<"):
            source = f'local lit = World.flag("ward_lit") {op} 1'
            expr, = m7_needs.parse(source, binary=self.session.binary, edit=True).children
            self.assertEqual(expr.kind, "other")
            self.assertEqual(expr.token == ">=", op == ">=")
        string, = m7_needs.parse('local op = ">="', binary=self.session.binary, edit=True).children
        self.assertEqual((string.kind, string.token), ("string", ""))

    def test_ward_order_checks_the_actual_guard_and_two_record_budget(self):
        source = m7_api.starter("ward_order")
        role = 'local guard = Actor.by_role("ward_guard")'
        guard = 'if not guard or not Actor.is_alive(guard) then return end'
        move = 'Combat.force_move(guard, "overhead")'
        flag = 'World.set_flag("ward_answered", 1)'
        for before, after, error in (
            ('World.flag("ward_lit") >= 1', 'World.flag("ward_lit")', "truthy"),
            ("return World.flag", "return Actor.by_role('ward_guard') and World.flag", "SAP011"),
            ("Rule.when", role + "\nRule.when", "module initialization"),
            ("Actor.by_role(\"ward_guard\")", "Actor.by_role(key)", "literal scenario role"),
            (role, 'local guard = {kind="Actor" :: "Actor"}', "unchanged local"),
            (guard, "", "optional Actor.by_role"),
            (guard, "if not guard then return end", "Actor.is_alive"),
            (guard, "if not guard or Actor.is_alive(guard) then return end", "Actor.is_alive"),
            (guard, "if not guard or Actor.is_alive(guard) == nil then return end", "Actor.is_alive"),
            (guard, "if not guard and not Actor.is_alive(guard) then return end", "optional Actor.by_role"),
            (move, role.replace("guard =", "other =") + "\n        if not other then return end\n        "
             + move.replace("(guard,", "(other,"), "Actor.is_alive"),
            (move, "", "before World.set_flag"),
            (move, "for i=2,1 do " + move + " end", "before World.set_flag"),
            (move, "for i=1,1 do if i == 1 then break end; " + move + " end", "before World.set_flag"),
            (move, move + "; " + move, "Ward Order pilot reserves only two"),
            (move, "for i=1,2 do " + move + " end", "Ward Order pilot reserves only two"),
            (flag, flag.replace(", 1", ", 2147483648"), "whole number"),
            (flag, flag.replace(", 1", ", 0 / 0"), "finite"),
            (":atomic()", "", "discarded Combat.force_move"),
        ):
            with self.subTest(before=before, after=after), patch.object(m7_edit, "analyze") as analyze:
                row = self.edit("ward_order", source.replace(before, after))
                analyze.assert_not_called()
                self.assertFalse(row["ok"], row)
                self.assertNotIn("namespace_mask", row)
                self.assertIn(error, row["diagnostics"][0]["message"])
                self.assertIsNotNone(row["diagnostics"][0]["column"])

    def test_ward_panel_is_a_closed_literal_binding_in_preview_and_edit(self):
        source = m7_api.starter("ward_panel")
        clause = '{flag = "ward_answered", equals = 1}'
        for before, after in (
            ("visible_when =", "extra = true, visible_when ="),
            ("equals = 1", "equals = 1, eq = 2"),
            ("equals = 1", "equals = 1, equals = 1"),
            ('flag = "ward_answered", ', ""),
            ('flag = "ward_answered"', "flag = key"),
            ('"ward_reply"', "panel"),
            (clause, "fields"),
            (clause, "{}"),
            ("Stage.ui.bind_panel", "local panel = Stage.ui.bind_panel"),
            ("equals = 1", 'equals = "x"'),
            ("equals = 1", "equals = 1.5"),
            ("equals = 1", "equals = -2147483649"),
            ("equals = 1", "equals = 0x80000000"),
            ("equals = 1", "equals = answer"),
            ("equals = 1", "equals = 1 + 1"),
        ):
            with self.subTest(after=after), patch.object(m7_edit, "analyze") as analyze:
                row = self.edit("ward_panel", source.replace(before, after))
                analyze.assert_not_called()
                self.assertEqual(row["phase"], "grants")
                self.assertNotIn("namespace_mask", row)
                with self.assertRaisesRegex(ValueError, r"^[34]:\d+: "):
                    m7_needs.preview(self.path, session=self.session)

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_ward_order_supports_narrowing_in_stages_and_on_the_positive_arm(self):
        source = m7_api.starter("ward_order")
        guard = "if not guard or not Actor.is_alive(guard) then return end"
        move = 'Combat.force_move(guard, "overhead")'
        runner = luau_check.build()
        for edit in (
            source,
            source.replace(guard, "if guard == nil then return end\n        if not Actor.is_alive(guard) then return end"),
            source.replace(guard, "if not guard then return end\n        local live = Actor.is_alive(guard)\n"
                           "        if live == false then return end"),
            source.replace(guard, "if guard and Actor.is_alive(guard) then").replace(move, move + " else return end"),
            source.replace(guard, "if guard ~= nil and Actor.is_alive(guard) == true then")
                  .replace(move, move + " else return end"),
            source.replace(move, "if World.flag('ward_lit') == 1 then " + move + " else " + move + " end"),
            source.replace(move, "for i=1,1 do " + move + " end"),
            source.replace(move, "for i=1,2 do " + move + "; break end"),
        ):
            with self.subTest(edit=edit):
                row = self.edit("ward_order", edit, os.environ["LUAU_ANALYZER"])
                self.assertTrue(row["ok"], row)
                self.assertEqual(row["namespace_mask"], "0x08008045")
                run = subprocess.run([runner, "pilot", self.path.name], capture_output=True, text=True,
                                     input=m7_api.assemble("ward_order", author=edit), timeout=10)
                self.assertEqual(run.returncode, 0, run.stderr)
                self.assertIn("pilot ward_order\t10\t7\t1", run.stdout)

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_ward_literal_edits_keep_signed_range_and_separate_masks(self):
        order, panel = map(m7_api.starter, ("ward_order", "ward_panel"))
        for value in ("-2147483648", "-7", "0", "2", "2147483647"):
            with self.subTest(value=value):
                sim = self.edit("ward_order", order.replace('"ward_answered", 1', f'"ward_answered", {value}'),
                                os.environ["LUAU_ANALYZER"])
                stage = self.edit("ward_panel", panel.replace("equals = 1", "equals = " + value),
                                  os.environ["LUAU_ANALYZER"])
                self.assertTrue(sim["ok"], sim)
                self.assertTrue(stage["ok"], stage)
                self.assertEqual((sim["namespace_mask"], stage["namespace_mask"]), ("0x08008045", "0x00000021"))
                self.assertEqual(stage["stage_event_mask"], "0x0000000000000000")
                self.assertEqual(stage["sites"], [dict(member="Stage.ui.bind_panel", binding_key="ward_reply",
                                                       line=3, column=1)])

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_ward_keeps_numeric_results_and_tests_binding_identity(self):
        ward = m7_api.starter("ward")
        read = 'World.flag("ward_lit")'
        before = f"if {read} < 1 then return end"
        runner = luau_check.build()
        for template in (
            "if (@ :: number) < 1 then return end",
            "if @ < 0 then return elseif @ == 0 then return end",
            "while @ <= 0 do return end",
            "repeat if @ < 1 then return end until @ >= 1",
            "local lit = true and @ or 0\n    if lit < 1 then return end",
            "local can = true\n    local lit = can and @ or 0\n    if lit < 1 then return end",
            "if (true and (@ :: number) or 0) < 1 then return end",
            "local lit = @\n    if not (lit ~= 0 and lit > 0) then return end",
            "local lit = @\n    local function dark(lit: boolean) return not lit end\n    "
            "if dark(lit > 0) then return end",
            "local lit: number? = @\n    if @ <= 0 then lit = nil end\n    if not lit then return end",
        ):
            with self.subTest(template=template):
                source = ward.replace(before, template.replace("@", read))
                row = self.edit("ward", source, os.environ["LUAU_ANALYZER"])
                self.assertTrue(row["ok"], row)
                self.assertEqual(row["namespace_mask"], "0x08008001")
                run = subprocess.run([runner, "pilot", self.path.name], capture_output=True, text=True,
                                     input=m7_api.assemble("ward", author=source), timeout=10)
                self.assertEqual(run.returncode, 0, run.stderr)
                self.assertIn("pilot ward\t3\t1", run.stdout)

    def test_session_shares_the_verified_dependencies_but_never_an_edit_or_result(self):
        original = m7_api.starter("sim")
        self.path.write_text(original, encoding="utf-8")
        expected = m7_needs.preview(self.path)
        with patch.object(m7_needs, "parser_binary", wraps=m7_needs.parser_binary) as binary, \
                patch.object(m7_api, "inventory", wraps=m7_api.inventory) as index, \
                patch.object(m7_edit, "analyze") as analyze:
            batch = m7_needs.EditSession()
            report = m7_needs.preview(self.path, session=batch)
            self.assertEqual(report, expected)
            report["subscriptions"][0]["producer"].clear()
            self.assertEqual(m7_needs.preview(self.path, session=batch), expected)
            first = m7_needs.check_example("sim", self.path, "unused", session=batch)
            self.assertTrue(first["ok"])
            first["subscriptions"][0]["producer"].clear()
            first["sites"].clear()
            self.path.write_text(original.replace("ev.health > 0", "ev.health > 100"), encoding="utf-8")
            second = m7_needs.check_example("sim", self.path, "unused", session=batch)
            self.assertEqual(second["subscriptions"], expected["subscriptions"])
            self.assertEqual(second["sites"], expected["sites"])
            self.assertIn("ev.health > 100", analyze.call_args.args[0])
            self.path.write_text(original.replace("if err then return end", ""), encoding="utf-8")
            error = m7_needs.check_example("sim", self.path, "unused", session=batch)
            self.assertEqual(error["phase"], "pilot")
            self.assertNotIn("sites", error)
            self.assertEqual(analyze.call_count, 2)
            binary.assert_called_once()
            index.assert_called_once()
            self.assertEqual(m7_needs.check_example("sim", self.path, "unused"), error)
            self.assertEqual(binary.call_count, 2)
            index.side_effect = ValueError("changed surface")
            with self.assertRaisesRegex(ValueError, "changed surface"):
                m7_needs.preview(self.path, session=m7_needs.EditSession())

    def test_predicate_effects_fail_at_the_use_before_grants_or_strict_analysis(self):
        rule = 'Rule.when(Events.action_pressed):where({}):run(function() end)'
        write = 'World.set_flag("signal_heard", true)'
        cases = [
            ("", f'function(ev) return ev.key == "whistle" and --[[é]] {write} == nil end', "World.set_flag"),
            ("", f'function() return type(({write})) == "nil" end', "World.set_flag"),
            ("", "function() if false then local err = " + write + " end return true end", "World.set_flag"),
            ("local check = function() return " + write + " == nil end\n"
             "local function matches() return check() end", "matches", "World.set_flag"),
            ("local n = 0", "function() n += 1 return true end", "n +="),
            ("local t = {}", "function() local x = t x[1] = true return true end", "x[1]"),
            ("local t = {}", "function() table.insert(t, 1) return true end", "table.insert"),
            ("local t = {}", "function() function t.f() end return true end", "t.f"),
            ("local math = {}", "function() return math.abs(0) == 0 end", "math.abs"),
            ("string.len = function() return 1 end", "function() return string.len('') == 1 end", "string.len("),
            ("local lib = string\nlocal copy = lib\ncopy['len'] = function() return 1 end",
             "function() return string.len('') == 1 end", "string.len("),
            ("local check = (function() return " + write + " == nil end :: () -> boolean)",
             "check", "World.set_flag"),
            ("local function check() return true end\ncheck = function() return false end",
             "function() return check() end", "check() end"),
            ("local function check() return true end\nlocal copy = check", "copy", "copy):run"),
            ("local function check() return check() end", "check", "check() end"),
            ("local function iterator() return nil end", "function() for v in iterator do end return true end",
             "for v"),
        ]
        with patch.object(m7_edit, "analyze") as analyze:
            for before, predicate, site in cases:
                with self.subTest(predicate=predicate, before=before):
                    source = "--!strict\n--@sim\n" + before + "\n" + rule.format(predicate)
                    report = self.edit("whistle", source)
                    self.assertEqual((report["ok"], report["phase"]), (False, "pilot"), report)
                    self.assertNotIn("namespace_mask", report)
                    diagnostic, = report["diagnostics"]
                    prefix = source[:source.index(site)]
                    self.assertEqual(diagnostic["line"], prefix.count("\n") + 1)
                    self.assertEqual(diagnostic["column"], len(prefix.split("\n")[-1].encode()) + 1)
                    self.assertIn("SAP011", diagnostic["message"])
                    self.assertIn(":where predicate must be pure", diagnostic["message"])
                    if site == "World.set_flag":
                        self.assertIn("move World.set_flag to :run", diagnostic["message"])
            analyze.assert_not_called()

    def test_query_filters_and_rule_predicates_cannot_draw_or_write_even_in_atomic_rules(self):
        surge = m7_api.starter("surge")
        for method, before, code in [(":where", ":atomic()", "SAP011"), (":filter", ":filter_alive()", "SAP012")]:
            for body in ("return Rng.int(stream, 0, 6) > 1", "state.charges += 1 return true"):
                with self.subTest(method=method, body=body):
                    source = surge.replace(before, f"{method}(function() {body} end){before}")
                    report = self.edit("surge", source)
                    self.assertEqual(report["phase"], "pilot", report)
                    self.assertIn(code, report["diagnostics"][0]["message"])
                    self.assertIn(method, report["diagnostics"][0]["message"])

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_predicate_reads_local_calculation_and_independent_handler_effects(self):
        whistle = """--!strict
--@sim
local matches = function(ev: ActionPressed): boolean
    local actor = Coop.player_actor(ev.slot)
    return actor ~= nil and Actor.is_alive(actor)
end
Rule.when(Events.action_pressed):where(function(ev)
    -- World.set_flag("signal_heard", true)
    local length = string.len(ev.key)
    length += 1
    return math.abs(length) > 1 and matches(ev)
end):run(function()
    local err = World.set_flag("signal_heard", true)
    if err then return end
end)"""
        beacon = m7_api.starter("beacon").replace(
            "return ev.objective", 'return Quest.is_active(ev.quest) and Codex.is_discovered("beacon_diagram") '
            "and ev.objective")
        for name, source in [("whistle", whistle), ("beacon", beacon)]:
            with self.subTest(name=name):
                report = self.edit(name, source, os.environ["LUAU_ANALYZER"])
                self.assertTrue(report["ok"], report)

    def test_installation_follows_direct_helpers_but_leaves_deferred_callbacks_alone(self):
        cases = (
            ("ward", 'local function read() return World.flag("ward_lit") end\n'
             'local alias = read :: () -> number\nlocal function count() return alias() end\nlocal _ = count()',
             "World.flag"),
            ("ward", 'local function write() return World.set_flag("ward_answered", 1) end\nwrite()',
             "World.set_flag"),
            ("beacon", 'local function inc() journal.watches += 1 end\ninc()', "Save.state writes"),
            ("beacon", 'local function read() return journal.watches end\nlocal _ = read()', "Save.state records"),
            ("surge", 'Query.actors_near(vector.create(40,10,2),12,{max_hits=8}):each(function() end)',
             "Query.actors_near"),
        )
        for name, prefix, detail in cases:
            source = m7_api.starter(name).replace("Rule.when", prefix + "\nRule.when", 1)
            with self.subTest(name=name, detail=detail), patch.object(m7_edit, "analyze", side_effect=AssertionError):
                result = self.edit(name, source)
                self.assertEqual(result["phase"], "pilot", result)
                issue, = result["diagnostics"]
                self.assertIn(detail, issue["message"])
                self.assertIn("module initialization", issue["message"])
                self.assertNotIn("namespace_mask", result)

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_typed_predicate_and_deferred_read_pass_strict_and_vm(self):
        whistle = m7_api.starter("whistle").replace(
            "Rule.when", 'local matches = (function(ev: ActionPressed) return ev.key == "whistle" end :: Filter)\n'
            'Rule.when').replace('function(ev)\n        return ev.key == "whistle"\n    end', "matches")
        ward = m7_api.starter("ward").replace('World.flag("ward_lit")', "read()").replace(
            "Rule.when", 'local function read() return World.flag("ward_lit") end\nRule.when')
        runner = luau_check.build()
        for name, source in (("whistle", whistle), ("ward", ward)):
            with self.subTest(name=name):
                result = self.edit(name, source, os.environ["LUAU_ANALYZER"])
                self.assertTrue(result["ok"], result)
                run = subprocess.run([runner, "pilot", self.path.name], capture_output=True, text=True,
                                     input=m7_api.assemble(name, author=source), timeout=10)
                self.assertEqual(run.returncode, 0, run.stderr)

    def test_combined_rejects_known_gaps_and_ambiguous_forms_before_analysis(self):
        sim = m7_api.starter("sim")
        stage = m7_api.starter("stage")
        dropped = sim.replace("local err = Tx.run", "Tx.run").replace("if err then return end", "")
        cases = [
            ("sim", sim.replace("ev.actor", "77 :: any", 1), "explicit any"),
            ("sim", dropped, "SAP013"),
            ("sim", dropped.replace("Tx.run", "(Tx.run)"), "SAP013"),
            ("sim", dropped.replace("Tx.run", "local _ = Tx.run"), "SAP013"),
            ("sim", sim.replace("if err then", "err = nil\n        if err then"), "SAP013"),
            ("sim", sim.replace("if err then return end", "if err then end"), "SAP013"),
            ("sim", sim + "type Loose = typeof(77 :: any)", "explicit any"),
            ("stage", stage.replace("hp =", "hp_foo = 9, hp ="), "hp_foo"),
            ("stage", stage.replace("})", "} :: Projection)").replace("hp =", "hp_foo = 9, hp ="), "hp_foo"),
            ("stage", stage.replace("hp =", '["hp"] = "x", hp ='), "duplicate"),
            ("stage", stage.replace("hp =", 'prompt = "dodge", hp ='), "prompt"),
            ("stage", stage.replace("hp =", '[field] ='), "literal"),
            ("stage", stage + "local copy = Stage.ui\n", "alias"),
            ("stage", stage + "local err =", "syntax error"),
            ("stage", sim, "--@stage"),
        ]
        for name, before in [("quest", "key"), ("beacon", "key"), ("surge", "reaction"),
                             ("surge", "max_hits"), ("receipts", "material"), ("receipts", "mandate")]:
            cases.append((name, m7_api.starter(name).replace(before + " =", "extra = true, " + before + " =", 1),
                          "unexpected"))
        with patch.object(m7_edit, "analyze") as analyze:
            for name, source, expected in cases:
                with self.subTest(name=name, expected=expected):
                    report = self.edit(name, source)
                    self.assertFalse(report["ok"])
                    self.assertFalse({"namespace_mask", "sites", "combined_mask", "grants"} & report.keys())
                    error, = report["diagnostics"]
                    self.assertEqual(error["source"], str(self.path))
                    self.assertGreater(error["line"], 0)
                    self.assertGreater(error["column"], 0)
                    self.assertIn(expected, error["message"])
            analyze.assert_not_called()

    def test_combined_uses_one_snapshot_and_real_lexical_scope(self):
        sim = m7_api.starter("sim")
        expected = {row["name"]: row["members"] for row in m7_api.list_starters(runtime_only=True)}
        checked = sim.replace("local err = Tx.run", "if Tx.run").replace("end)\n        if err then", "end) then")
        stage = m7_api.starter("stage")
        for name, edit in [
            ("sim", checked),
            ("sim", sim.replace("err", "fault").replace("if fault then", "if (nil ~= fault) then")),
            ("sim", sim + "do local Tx = {run = function() end} Tx.run() end\n"),
            ("stage", stage.replace("hp =", '["hp"] =') + 'local any = ":: any"\nassert(any) -- Tx.run()\n'),
            ("stage", stage.replace("})", "} :: Projection)")),
        ]:
            with self.subTest(name=name), patch.object(m7_edit, "analyze") as analyze, \
                    patch.object(m7_edit, "read_source", wraps=m7_edit.read_source) as read:
                report = self.edit(name, edit.replace("\n", "\r\n"))
                self.assertTrue(report["ok"], report)
                read.assert_called_once_with(self.path)
                self.assertEqual(analyze.call_args.args[0], edit.split("\n", 2)[2].rstrip("\n"))
                self.assertEqual(list(dict.fromkeys(s["member"] for s in report["sites"])), expected[name])

    def test_combined_cli_reports_utf8_byte_positions_without_partial_results(self):
        source = m7_api.starter("stage").replace("hp =", '--[[é]] hp_foo = 9, hp =')
        self.path.write_text(source, encoding="utf-8")
        command = [sys.executable, "-ISB", m7_needs.__file__, "--source", self.path,
                   "--check-example", "stage", "--analyzer", "unused"]
        plain = subprocess.run(command, capture_output=True, text=True)
        self.assertEqual((plain.returncode, plain.stdout), (1, ""))
        self.assertIn(f"{self.path}:4:14: unexpected", plain.stderr)
        result = subprocess.run([*command, "--json"], capture_output=True)
        self.assertEqual(result.returncode, 1)
        report = json.loads(result.stdout)
        self.assertEqual((report["ok"], report["phase"], report["starter"]), (False, "pilot", "stage"))
        self.assertNotIn("namespace_mask", report)
        self.assertEqual(report["diagnostics"][0]["column"], 14)

    def test_combined_all_nine_with_installed_analyzer(self):
        analyzer = os.environ.get("LUAU_ANALYZER")
        if not analyzer:
            self.skipTest("set LUAU_ANALYZER to Luau 0.740 luau-analyze for end-to-end edit checks")
        for starter in m7_api.list_starters(runtime_only=True):
            name = starter["name"]
            with self.subTest(name=name):
                report = self.edit(name, m7_api.starter(name), analyzer)
                self.assertTrue(report["ok"], report)
                self.assertEqual(report["namespace_mask"], starter["namespace_mask"])
                self.assertEqual(report.get("stage_event_mask"), starter.get("stage_event_mask"))
        edit = "\n".join(line for line in m7_api.starter("atomic").splitlines() if "Ai.set_brain" not in line)
        self.path.write_text(edit, encoding="utf-8")
        command = [sys.executable, "-ISB", m7_needs.__file__, "--source", self.path,
                   "--check-example", "atomic", "--analyzer", analyzer, "--json"]
        report = json.loads(subprocess.check_output(command))
        self.assertTrue(report["ok"])
        self.assertEqual(report["namespace_mask"], "0x08008040")
        self.assertNotIn("Ai.set_brain", [item["member"] for item in report["sites"]])
        sim = m7_api.starter("sim")
        report = self.edit("sim", sim.replace("ev.health", "ev.heath"), analyzer)
        self.assertEqual((report["ok"], report["phase"]), (False, "strict"))
        self.assertNotIn("namespace_mask", report)
        self.assertEqual(report["diagnostics"][0]["line"], 5)
        self.assertIn("heath", report["diagnostics"][0]["message"])

    def test_all_published_calls_match_the_offline_starter_list(self):
        for item in m7_api.list_starters(runtime_only=True):
            with self.subTest(name=item["name"]):
                source = m7_api.starter(item["name"])
                self.path.write_text(source, encoding="utf-8")
                report = m7_needs.preview(self.path)
                locations = [{k: v for k, v in site.items() if k != "binding_key"} for site in report["sites"]]
                self.assertEqual(locations, list(m7_api.literal_sites(source)))
                self.assertEqual(report["namespace_mask"], item["namespace_mask"])
                self.assertEqual(report.get("stage_event_mask"), item.get("stage_event_mask"))
                self.assertEqual(list(dict.fromkeys(s["member"] for s in report["sites"])), item["members"])

    def test_rule_steps_follow_the_builder_order_and_only_run_follows_atomic(self):
        where = ":where(function() return true end)"
        steps = [where, ":cooldown(3)", ":priority(1)", ":confirmed_only()", ":atomic()"]
        start, end = "Rule.when(Events.phase)", ":run(function() end)"
        for valid in ("".join(steps), where + ":confirmed_only():atomic()", ":atomic()", ""):
            with self.subTest(valid=valid):
                report = self.preview(start + valid + end)
                self.assertEqual(report["sites"][-1]["member"], ":run")
        for i, first in enumerate(steps):
            for misplaced in steps[:i]:
                with self.subTest(first=first, misplaced=misplaced):
                    with self.assertRaisesRegex(ValueError, "^4:5: SAP011") as error:
                        self.preview(start + first + "\n    " + misplaced + end)
                    self.assertIn(misplaced.partition("(")[0], str(error.exception))
                    self.assertIn("before " + first.partition("(")[0], str(error.exception))
                    if first == ":atomic()":
                        self.assertIn("only :run follows :atomic()", str(error.exception))

    def test_scheduling_steps_take_one_bounded_whole_number(self):
        rule = "Rule.when(Events.phase){}:run(function() end)"
        for step, maximum in [(":priority", 2), (":cooldown", 0xffffffff)]:
            for good in ["0", hex(maximum), "1 :: number", "math.floor(1.2)"]:
                with self.subTest(step=step, good=good):
                    self.preview(rule.format(f"{step}({good})"))
            for bad in ["", "0, 1", "-1", "1.5", "1e999", hex(maximum + 1), "((-1) :: number)", "true"]:
                with self.subTest(step=step, bad=bad):
                    source = rule.format(f"{step}({bad})")
                    message = f"SAP011 pilot: {step}"
                    with self.assertRaisesRegex(ValueError, message):
                        self.preview(source)
                    with patch.object(m7_edit, "analyze") as analyze:
                        result = self.edit("sim", "--!strict\n--@sim\n" + source)
                        analyze.assert_not_called()
                    self.assertEqual(result["phase"], "grants")
                    self.assertIn(message, result["diagnostics"][0]["message"])

    def test_misplaced_rule_step_precedes_command_advice_and_strict_analysis(self):
        source = m7_api.starter("atomic").replace(":atomic()", ":atomic()\n    :confirmed_only()")
        with patch.object(m7_edit, "analyze") as analyze:
            result = self.edit("atomic", source)
            analyze.assert_not_called()
        self.assertEqual((result["ok"], result["phase"]), (False, "grants"))
        self.assertNotIn("sites", result)
        diagnostic, = result["diagnostics"]
        self.assertIn("Move :confirmed_only before :atomic()", diagnostic["message"])

    def test_transactions_cannot_nest_inside_atomic_or_repeat_in_a_sequence(self):
        tx = "if Tx.run(function(tx) end) then return end"
        sim = m7_api.starter("sim")
        atomic = sim.replace(":run(function(ev)", ":atomic():run(function(ev)")
        second = sim.replace("if err then return end", "if err then return end\n        " + tx)
        with patch.object(m7_edit, "analyze") as analyze:
            for source, repair in [(atomic, "remove :atomic()"), (second, "only one Tx.run per handler")]:
                with self.subTest(repair=repair):
                    with self.assertRaises(ValueError) as error:
                        self.preview(source.split("\n", 2)[2])
                    self.assertIn(repair, str(error.exception))
                    result = self.edit("sim", source)
                    self.assertEqual((result["ok"], result["phase"]), (False, "grants"), result)
                    self.assertFalse({"sites", "namespace_mask", "grants"} & result.keys())
                    diagnostic, = result["diagnostics"]
                    before = source[:source.rindex("Tx.run")]
                    self.assertEqual(diagnostic["line"], before.count("\n") + 1)
                    self.assertEqual(diagnostic["column"], len(before.split("\n")[-1]) + 1)
                    self.assertIn(repair, diagnostic["message"])
            analyze.assert_not_called()
        with self.assertRaisesRegex(ValueError, "inside :atomic"):
            self.preview(f"local function apply(ev) {tx} end\nRule.when(Events.phase):atomic():run(apply)")
        with self.assertRaisesRegex(ValueError, "inside :atomic"):
            self.preview("Rule.when(Events.phase):atomic():run(function() "
                         f"Query.actors_near():each(function() {tx} end) end)")
        with self.assertRaisesRegex(ValueError, "nested Tx.run"):
            self.preview(f"Rule.when(Events.phase):run(function() Tx.run(function(scope) {tx} end) end)")
        with self.assertRaisesRegex(ValueError, "only one Tx.run"):
            self.preview(f"Rule.when(Events.phase):run(function() do {tx} end do {tx} end end)")

    def test_each_checks_commands_in_one_outer_transaction(self):
        rule = 'Rule.when(Events.field_reaction, {reaction = "arcane_overload"}):run(function(ev) '
        query = 'Query.actors_near(ev.origin, 12, {max_hits = 8}):filter_alive():each('
        each = query + 'function(hit) '
        outer = 'if Tx.run(function(tx) '
        close = ' end) then return end'
        damage = 'Combat.damage(hit.actor, 18, "arcane")'
        check = f'tx:check({damage})'
        transaction = 'if Tx.run(function(sub) sub:check(' + damage + ')' + close
        valid = rule + outer + each + check + ' end)' + close + ' end)'
        report = self.preview(valid)
        members = [site["member"] for site in report["sites"]]
        self.assertEqual(members.count("Tx.run"), 1)
        self.assertEqual(members[-3:], [":each", "tx:check", "Combat.damage"])
        nested = valid.replace(check, transaction)
        repeated = rule + each + transaction + ' end) end)'
        for source, message in [
            (nested, "nested Tx.run"),
            (valid.replace(check, each + transaction + ' end)'), "nested Tx.run"),
            (repeated, "Tx.run inside :each"),
            (repeated.replace("Query.actors_near", "Query.hostiles_near"), "Tx.run inside :each"),
            ('local function apply(hit) ' + transaction + ' end\n' + rule + query + 'apply) end)',
             "Tx.run inside :each"),
            (valid.replace(check, 'local function later() ' + check + ' end'), "captured by a nested function"),
            (valid.replace(check, 'return function() ' + check + ' end'), "captured by a nested function"),
        ]:
            with self.subTest(source=source), self.assertRaisesRegex(ValueError, message):
                self.preview(source)
        for source in (nested, repeated):
            with self.subTest(source=source), patch.object(m7_edit, "analyze") as analyze:
                result = self.edit("surge", "--!strict\n--@sim\n" + source)
                analyze.assert_not_called()
                self.assertEqual(result["phase"], "grants", result)
                self.assertNotIn("sites", result)
                diagnostic, = result["diagnostics"]
                self.assertIn("SAP013", diagnostic["message"])
                self.assertEqual(diagnostic["column"], source.rindex("Tx.run") + 1)

    def test_checked_commands_cannot_share_a_path_with_an_explicit_transaction(self):
        command = 'Combat.force_move(ev.actor, "phase_shift")'
        sim = m7_api.starter("sim").replace(f"            tx:check({command})\n", "")
        before = "local err = Tx.run"
        after = "if err then return end"
        for source in (
            sim.replace(before, f"if {command} then return end\n        {before}"),
            sim.replace(after, f"{after}\n        local fault = {command}\n        if fault then return end"),
            sim.replace(before, f"if ev.phase == 1 then if {command} then return end end\n        {before}"),
            sim.replace(after, f"{after}\n        if ev.phase == 1 and {command} then return end"),
        ):
            with self.subTest(source=source):
                with self.assertRaisesRegex(ValueError, "move Combat.force_move inside Tx.run"):
                    self.preview(source.split("\n", 2)[2])
                with patch.object(m7_edit, "analyze") as analyze:
                    result = self.edit("sim", source)
                    analyze.assert_not_called()
                self.assertEqual(result["phase"], "grants")
                self.assertNotIn("sites", result)
                diagnostic, = result["diagnostics"]
                prefix = source[:source.index(command)]
                self.assertEqual(diagnostic["line"], prefix.count("\n") + 1)
                self.assertEqual(diagnostic["column"], len(prefix.split("\n")[-1]) + 1)
                self.assertIn("SAP013", diagnostic["message"])

    def test_transaction_paths_split_and_rejoin_at_conditionals(self):
        tx = "if Tx.run(function(tx) end) then return end"
        command = 'if Combat.force_move(ev.actor, "phase_shift") then return end'
        rule = "Rule.when(Events.phase):run(function(ev) {} end)"
        branch = f"if ev.phase == 1 then {tx} end"
        for body in [f"{branch} {tx}", f"{tx} {branch}", f"{branch} {branch}",
                     f"{tx} while ev.phase == 1 do return end {tx}"]:
            with self.subTest(body=body), self.assertRaisesRegex(ValueError, "only one Tx.run"):
                self.preview(rule.format(body))
        for body in [
            f"if ev.phase == 1 then {tx} return end {tx}",
            f"if ev.phase == 1 then {tx} elseif ev.phase == 2 then {command} else {tx} end",
            f"if ev.phase == 1 then {command} return end {tx}",
            f"{command} {command}",
        ]:
            with self.subTest(body=body):
                self.preview(rule.format(body))

    def test_transaction_sequences_are_local_to_branches_and_callbacks(self):
        tx = "if Tx.run(function(tx) end) then return end"
        source = (f"Rule.when(Events.phase):run(function(ev) if ev.phase == 1 then {tx} else {tx} end end)\n"
                  f"Rule.when(Events.phase):run(function() {tx} end)")
        report = self.preview(source)
        self.assertEqual([s["member"] for s in report["sites"]].count("Tx.run"), 3)
        # The original function is no longer the registered callback.
        self.preview(f"local function apply(ev) {tx} end\napply = function() end\n"
                     "Rule.when(Events.phase):atomic():run(apply)")
        with patch.object(m7_edit, "analyze"):
            result = self.edit("sim", "--!strict\n--@sim\n" + source)
            self.assertTrue(result["ok"], result)

    def test_transaction_in_a_repeating_loop_needs_an_outer_group(self):
        rule = "Rule.when(Events.phase):run(function(ev) {} end)"
        tx = "if Tx.run(function(tx) end) then return end"
        for body in (f"for i=1,2 do {tx} end", f"for i=2,1,-1 do {tx} end", f"while ev.phase == 1 do {tx} end",
                     f"repeat {tx} until ev.health == 0", f"for _,v in pairs(ev) do {tx} end",
                     f"for i=1,2 do {tx} if i==1 then continue end break end"):
            with self.subTest(body=body), self.assertRaisesRegex(ValueError, "Tx.run can repeat"):
                self.preview(rule.format(body))
        for body in (f"for i=1,1 do {tx} end", f"for i=1,2 do {tx} break end",
                     f"for i=2,1,-2 do {tx} end", f"for i=1,2,3 do {tx} end",
                     f"while ev.phase == 1 do {tx} return end", f"repeat {tx} until true",
                     f"for i=1,2 do if i==1 then {tx} break end end", f"{tx} for i=1,2 do break end"):
            with self.subTest(body=body):
                self.preview(rule.format(body))
        with self.assertRaisesRegex(ValueError, "only one Tx.run"):
            self.preview(rule.format(f"for i=1,2 do {tx} break end {tx}"))

    def test_loop_transactions_survive_result_tests(self):
        rule = "Rule.when(Events.phase):run(function(ev) {} end)"
        call = ('Tx.run(function(tx) tx:check(Ai.set_brain(ev.actor, "tolling")); '
                'tx:check(Combat.force_move(ev.actor, "phase_shift")) end)')
        for guard in (f"{call} ~= nil", f"nil == {call}", f"not {call}", f"({call})", f"not (({call}) == nil)"):
            test = f"if {guard} then return end"
            source = rule.format(f"for i=1,2 do {test} end")
            with self.subTest(guard=guard):
                with self.assertRaisesRegex(ValueError, "SAP013 pilot: Tx.run can repeat"):
                    self.preview(source)
                with patch.object(m7_edit, "analyze") as analyze:
                    result = self.edit("sim", "--!strict\n--@sim\n" + source)
                    analyze.assert_not_called()
                self.assertEqual(result["phase"], "grants", result)
                self.assertFalse({"sites", "grants", "namespace_mask"} & result.keys())
                diagnostic, = result["diagnostics"]
                self.assertEqual((diagnostic["line"], diagnostic["column"]), (3, source.index("Tx.run") + 1))
                self.assertIn("SAP013 pilot: Tx.run can repeat", diagnostic["message"])
                for body in (f"for i=1,1 do {test} end", f"for i=1,2 do {test}; break end"):
                    valid = rule.format(body)
                    self.preview(valid)
                    if analyzer := os.environ.get("LUAU_ANALYZER"):
                        result = self.edit("sim", "--!strict\n--@sim\n" + valid, analyzer)
                        self.assertTrue(result["ok"], result)

    def test_loop_transactions_in_expressions_and_conditions(self):
        rule = "Rule.when(Events.phase):run(function(ev) {} end)"
        call = "Tx.run(function(tx) end)"
        test = f"if {call} == nil then return end"
        for body in (f"while {call} == nil do continue end", f"repeat until {call} ~= nil",
                     f"repeat continue until {call} ~= nil",
                     f"while ev.phase == 1 do {test} end", f"for _,v in pairs(ev) do {test} end",
                     f"for i=1,2 do for j=1,1 do {test} end end",
                     f"for i=1,2 do local e = if i == 1 then {call} else nil end"):
            with self.subTest(body=body), self.assertRaisesRegex(ValueError, "Tx.run can repeat"):
                self.preview(rule.format(body))
        for body in (f"while {call} == nil do break end", f"{test} while ev.phase == 1 do continue end",
                     f"repeat break until {call} ~= nil", f"repeat return until {call} ~= nil",
                     f"for i=1,2 do while false do {test} end end",
                     f"{test} for i=1,2 do local function later() {test} end end"):
            with self.subTest(body=body):
                self.preview(rule.format(body))

    def test_state_and_draws_are_effects_on_transaction_paths(self):
        tx = "if Tx.run(function(tx) end) then return end"
        source = ('local journal = Save.state("log", {n=0})\nlocal stream = Rng.fork("s")\n'
                  'Rule.when(Events.phase):run(function(ev) BODY end)')
        for effect in ('journal.n += 1', 'journal["n"] = 1', 'local value = Rng.int(stream, 0, 1)',
                       'local value = Rng.u32(stream)', 'local value = Rng.unit(stream)',
                       'Save.set_board(0, 1)', 'Save.kv_set("a", 1)'):
            for body in (tx + " " + effect, effect + " " + tx):
                with self.subTest(body=body), patch.object(m7_edit, "analyze") as analyze:
                    with self.assertRaisesRegex(ValueError, "inside Tx.run"):
                        self.preview(source.replace("BODY", body))
                    report = self.edit("sim", "--!strict\n--@sim\n" + source.replace("BODY", body))
                    self.assertEqual(report["phase"], "grants")
                    self.assertIn("inside Tx.run", report["diagnostics"][0]["message"])
                    analyze.assert_not_called()
            with patch.object(m7_edit, "analyze"):
                body = f"if ev.phase == 1 then {tx} else {effect} end"
                report = self.edit("sim", "--!strict\n--@sim\n" + source.replace("BODY", body))
                self.assertTrue(report["ok"], report)

    def test_loop_command_can_reach_a_transaction_in_a_later_iteration(self):
        command = 'if Ai.set_brain(ev.actor, "tolling") then return end'
        for loop in ("for i=1,2 do {} end", "local i=0; while i<2 do i+=1; {} end",
                     "local i=0; repeat i+=1; {} until i==2"):
            for exit_step in ("", "continue", "break", "return"):
                for guard in ("Tx.run(function(tx) end)", "Tx.run(function(tx) end) ~= nil"):
                    branch = f"if i==1 then {command}; {exit_step} else if {guard} then return end; break end"
                    source = "Rule.when(Events.phase):run(function(ev) " + loop.format(branch) + " end)"
                    with self.subTest(loop=loop, exit_step=exit_step, guard=guard):
                        if exit_step in ("break", "return"):
                            self.preview(source)
                        else:
                            with self.assertRaisesRegex(ValueError, "move Ai.set_brain inside Tx.run"):
                                self.preview(source)

    def test_quest_updates_use_their_own_confirmed_live_event(self):
        for event in ("Events.quest_started", "Events.objective_changed"):
            rule = f"Rule.when({event}):confirmed_only()"
            for body in ('Quest.advance(ev.quest, "light", 1)', 'Quest.complete(ev.quest, "light")',
                         'Quest.fail(ev.quest, "light")'):
                with self.subTest(event=event, body=body):
                    report = self.preview(f"{rule}:atomic():run(function(ev) {body} end)")
                    self.assertEqual(report["namespace_mask"], "0x08108000")
                    sub, = report["subscriptions"]
                    self.assertEqual(sub["event"], event)
                    context, = report["contexts"]
                    self.assertEqual(context["member"], body.partition("(")[0])
                    self.assertTrue(context["complete_input_barrier"])
        result = self.preview('Rule.when(Events.objective_changed):confirmed_only():run(function(ev) '
                              'if Tx.run(function(tx) tx:check(Quest.fail(ev.quest, "light")) end) '
                              'then return end end)')
        self.assertEqual(result["namespace_mask"], "0x08108000")
        start = self.preview('Rule.when(Events.phase):confirmed_only():run(function() '
                             'local q = Quest.get("watch") if q then local err = Quest.start(q) end end)')
        self.assertEqual([s["event"] for s in start["subscriptions"]], ["Events.phase"])

    def test_quest_updates_cannot_borrow_an_unrelated_registration(self):
        rule = "Rule.when(Events.objective_changed):confirmed_only()"
        unrelated = rule + ":run(function() end)\n"
        command = 'Quest.complete(ev.quest, "light")'
        for body in [
            'local q = Quest.get("watch") if q then Quest.advance(q, "light", 1) end',
            f"local function hidden(ev) {command} end\n{rule}:run(hidden)",
            f"{rule}:run(function(ev) local function later() {command} end end)",
            f"Rule.when(Events.objective_changed):atomic():run(function(ev) {command} end)",
            f"Rule.when(Events.quest_started):where(function(ev) return {command} == nil end)"
            ":confirmed_only():run(function() end)",
            *(f'Rule.when(Events.{key}):confirmed_only():run(function(ev) Quest.fail(ev.quest, "light") end)'
              for key in ("quest_failed", "quest_completed", "phase", "action_pressed")),
        ]:
            with self.subTest(body=body), self.assertRaisesRegex(ValueError, "matching quest occurrence"):
                self.preview(unrelated + body)

    def test_only_a_synchronous_inline_query_keeps_the_confirmed_quest(self):
        command = 'Quest.advance(ev.quest, "light", 1)'
        query = 'Query.actors_near(ev.origin, 12, {max_hits=1})'
        each = query + ':each(function(hit) BODY end)'
        for event in ("Events.quest_started", "Events.objective_changed"):
            rule = f"Rule.when({event}):confirmed_only()"
            implicit = rule + ":atomic():run(function(ev) BODY end)"
            explicit = rule + ":run(function(ev) if Tx.run(function(tx) BODY end) then return end end)"
            for source in (implicit.replace("BODY", each.replace("BODY", command)),
                           explicit.replace("BODY", each.replace("BODY", "tx:check(" + command + ")"))):
                with self.subTest(source=source):
                    report = self.preview(source)
                    self.assertEqual(report["namespace_mask"], "0x08109000")
                    self.assertEqual(report["subscriptions"][0]["event"], event)
            for body in (each.replace("BODY", "local function later() " + command + " end"),
                         "local function apply(hit) " + command + " end " + query + ":each(apply)",
                         query + ":filter(function(hit) return " + command + " == nil end):count()"):
                with self.subTest(body=body), self.assertRaisesRegex(ValueError, "matching quest occurrence"):
                    self.preview(implicit.replace("BODY", body))
            with self.assertRaisesRegex(ValueError, "matching quest occurrence"):
                self.preview(implicit.replace(":confirmed_only()", "").replace("BODY", each.replace("BODY", command)))

    def test_failed_quest_context_returns_no_partial_grants(self):
        source = m7_api.starter("beacon").replace(":confirmed_only()", "", 1)
        with patch.object(m7_edit, "analyze") as analyze:
            result = self.edit("beacon", source)
            analyze.assert_not_called()
        self.assertEqual((result["ok"], result["phase"]), (False, "grants"))
        self.assertFalse({"namespace_mask", "contexts", "sites", "subscriptions"} & result.keys())
        self.assertIn("Quest.advance", result["diagnostics"][0]["message"])

    def test_quest_commands_cannot_discard_errors_in_a_plain_handler(self):
        for call in ("Quest.start(ev.quest)", 'Quest.complete(ev.quest, "light")',
                     'Quest.fail(ev.quest, "light")'):
            source = ("--!strict\n--@sim\nRule.when(Events.objective_changed):confirmed_only()"
                      f":run(function(ev) {call} end)")
            with self.subTest(call=call):
                report = self.edit("beacon", source)
                self.assertEqual((report["ok"], report["phase"]), (False, "pilot"))
                self.assertIn("SAP013 pilot: discarded " + call.partition("(")[0],
                              report["diagnostics"][0]["message"])

    def test_claim_results_match_by_signal_and_literal_across_the_whole_source(self):
        source = """local function settle(ev) if ev.current then return end end
Rule.when(Events.mount_result, {key = "seat"}):priority(1):confirmed_only():run(settle)
Rule.when(Events.phase):where(function() return true end):cooldown(3):atomic():run(function(ev)
    if ev.enter then Mounts.mount(ev.rider, ev.mount, 1, "seat")
    else Mounts.dismount(ev.rider, ev.mount, 1, "seat") end
    Ai.reserve_affordance(ev.actor, ev.object, 1, "cafe")
end)
Rule.when(Events.affordance_result, {key = "cafe"}):atomic():run(function(ev) end)"""
        report = self.preview(source)
        self.assertEqual(report["namespace_mask"], "0x09008060")
        self.assertEqual({row["event"] for row in report["subscriptions"]},
                         {"Events.phase", "Events.mount_result", "Events.affordance_result"})
        self.assertEqual({row["member"]: row["requires_result"] for row in report["contexts"]},
                         {"Mounts.mount": "Events.mount_result", "Mounts.dismount": "Events.mount_result",
                          "Ai.reserve_affordance": "Events.affordance_result"})

    def test_claim_cannot_borrow_another_key_signal_or_scope(self):
        for command, event in [("Mounts.mount", "Events.mount_result"),
                               ("Mounts.dismount", "Events.mount_result"),
                               ("Ai.reserve_affordance", "Events.affordance_result")]:
            listener = f'Rule.when({event}, {{key = "seat"}}):run(function() end)'
            wrong = "Events.mount_result" if command.startswith("Ai.") else "Events.affordance_result"
            call = f'{command}(ev.actor, ev.target, 1, "seat")'
            rule = f"Rule.when(Events.phase):atomic():run(function(ev)\n    {call}\nend)"
            for other in ("", listener.replace("seat", "Seat"), listener.replace(event, wrong), "-- " + listener):
                with self.subTest(command=command, other=other):
                    with self.assertRaisesRegex(ValueError, "^4:5: ") as error:
                        self.preview(rule + "\n" + other)
                    self.assertIn(command, str(error.exception))
                    self.assertIn(f'Rule.when({event}, {{key = "seat"}})', str(error.exception))
            with self.assertRaisesRegex(ValueError, "module scope"):
                self.preview(rule + "\ndo " + listener + " end")

    def test_a_module_exit_cannot_certify_a_missing_saddle_listener(self):
        starter = m7_api.starter("saddle")
        listener = "Rule.when(Events.mount_result"
        for block in (
            "do return end", "if true then return end", "if false then elseif true then return end",
            "local stop = true if stop then return end", "if math.abs(-1) > 0 then return end",
            "if 0 then return end", "while true do return end", "repeat return until true",
            "for i=1,1 do return end", "while true do if false then break end end",
            "repeat while true do break end until false", 'error("halt")', "assert(false)",
            "while (true :: boolean) do end", "while 0 do end", "repeat until (false :: boolean)",
            "while not false do end", "local go = true; while go do end",
            "for i=1,1,0 do end", "for i=2,1,(-0 :: number) do continue end",
            "for i=9007199254740992,9007199254740992,1 do end",
        ):
            source = starter.replace(listener, block + "\n" + listener)
            with self.subTest(block=block), patch.object(m7_edit, "analyze", side_effect=AssertionError):
                with self.assertRaisesRegex(ValueError, r"^9:\d+: .*skip Events.mount_result at 10:1"):
                    self.preview(source.split("\n", 2)[2])
                result = self.edit("saddle", source)
                self.assertEqual(result["phase"], "grants", result)
                self.assertNotIn("namespace_mask", result)
                issue, = result["diagnostics"]
                self.assertEqual(issue["line"], 9)
                self.assertIn("skip Events.mount_result at 10:1", issue["message"])

    def test_a_dead_exit_or_a_handler_return_does_not_skip_registration(self):
        starter = m7_api.starter("saddle")
        listener = "Rule.when(Events.mount_result"
        for block in (
            "if (false) then return end", "if not true then return end", "if true then else return end",
            "local stop = false if stop then return end", "while false do return end",
            "local skip = (false :: boolean); if skip then return end", "while (false :: boolean) do return end",
            "local skip = (false); while skip do return end", "repeat break until (false :: boolean)",
            "for i=2,1 do return end", "repeat break until false", "while true do break end",
            "for i=1,2,0 do return end", "for i=2,1,0 do break end",
            "local function test() return end test()", "local function error() end error()",
        ):
            source = starter.replace(listener, block + "\n" + listener) + "\nreturn\n"
            with self.subTest(block=block), patch.object(m7_edit, "analyze"):
                preview = self.preview(source.split("\n", 2)[2])
                edit = self.edit("saddle", source)
                self.assertTrue(edit["ok"], edit)
                self.assertEqual(preview["subscriptions"], edit["subscriptions"])

    def test_installation_exit_also_covers_bindings_and_direct_stage_callbacks(self):
        for call, name, mode in (
            ('Stage.ui.bind_target("hud", {prompt = "jump"})', r"Stage.ui.bind_target\(prompt\)", "stage"),
            ("Stage.events.frame_ui(function() end)", "Stage.events.frame_ui", "stage"),
            ("Stage.events.when(Stage.events.scene_ack, function() end)", "Stage.events.scene_ack", "stage"),
            ("Combat.on_parry_clash(function() end)", "Combat.on_parry_clash", "sim"),
            ('local journal = Save.state("entry", {n=1})', "Save.state", "sim"),
        ):
            with self.subTest(call=call), self.assertRaisesRegex(ValueError, rf"^3:4: .*skip {name} at 4:"):
                self.preview("do return end\n" + call, mode)

    def test_aliases_and_replacements_cannot_hide_nested_transactions(self):
        tx = "if Tx.run(function(tx) end) then return end"
        for source in (
            f"local function issue() {tx} end local apply = issue",
            f"local function issue() {tx} end local copy = issue local apply = copy issue = function() end",
            f"local function apply() end apply = function() {tx} end",
            f"local function apply() {tx} end if false then apply = function() end end",
        ):
            for terminal in ("Rule.when(Events.phase):atomic():run(apply)", "Query.actors_near():each(apply)"):
                with self.subTest(source=source, terminal=terminal):
                    with self.assertRaisesRegex(ValueError, r"Tx.run|directly bound local function"):
                        self.preview(source+"\n"+terminal)
        # The registered alias keeps the earlier, valid target even when
        # its source variable is reassigned or shadowed before registration.
        self.preview(f"local function original() end local copy = original original = function() {tx} end\n"
                     f"do local function copy() {tx} end end\nRule.when(Events.phase):atomic():run(copy)")

    def test_claim_literal_ordinals_must_fit_the_unsigned_wire_field(self):
        for command, event in m7_api.CLAIM_RESULTS.items():
            field = "slot" if command == "Ai.reserve_affordance" else "seat"
            rule = (f'Rule.when(Events.phase):atomic():run(function(ev)\n'
                    f'    {command}(ev.actor, ev.target, ORDINAL, "lesson")\nend)\n'
                    f'Rule.when({event}, {{key = "lesson"}}):run(function() end)')
            for good in ("0", "65535", "(0xff_ff :: number)", "ev.index"):
                with self.subTest(command=command, good=good):
                    self.preview(rule.replace("ORDINAL", good))
            for bad in ("-1", "1.5", "65536", "0x1_0000", "1e999", "((-1) :: number)", "true"):
                source = rule.replace("ORDINAL", bad)
                message = f"{command} {field} must be a whole number in 0..65535"
                with self.subTest(command=command, bad=bad):
                    with self.assertRaisesRegex(ValueError, message):
                        self.preview(source)
                    with patch.object(m7_edit, "analyze") as analyze:
                        report = self.edit("saddle", "--!strict\n--@sim\n" + source)
                        analyze.assert_not_called()
                    self.assertEqual(report["phase"], "grants", report)
                    self.assertNotIn("sites", report)
                    diagnostic, = report["diagnostics"]
                    self.assertEqual((diagnostic["line"], diagnostic["message"]), (4, message))

    def test_claim_commands_need_both_local_error_handling_and_a_result_listener(self):
        for command in ("Mounts.mount", "Mounts.dismount", "Ai.reserve_affordance"):
            call = f'{command}(ev.actor, ev.target, 1, "seat")'
            rule = f"--!strict\n--@sim\nRule.when(Events.phase):run(function(ev)\n    {call}\nend)"
            for source, phase, message in [
                (rule, "pilot", "SAP013 pilot: discarded " + command),
                (rule.replace(":run", ":atomic():run"), "grants", "register exactly one"),
                (rule.replace(call, f"if {call} then return end"), "grants", "register exactly one"),
            ]:
                with self.subTest(source=source), patch.object(m7_edit, "analyze") as analyze:
                    result = self.edit("sim", source)
                    analyze.assert_not_called()
                    self.assertEqual((result["ok"], result["phase"]), (False, phase), result)
                    self.assertFalse({"namespace_mask", "contexts", "sites", "subscriptions"} & result.keys())
                    self.assertIn(message, result["diagnostics"][0]["message"])

    def test_claim_keys_and_result_filters_are_closed_and_unambiguous(self):
        call = 'Mounts.mount(ev.actor, ev.target, 1, "seat")'
        rule = f"Rule.when(Events.phase):atomic():run(function(ev) {call} end)"
        listener = 'Rule.when(Events.mount_result, {key = "seat"}):run(function() end)'
        for change in ('', ', "other", "seat"'):
            bad = rule.replace(', "seat"', change)
            with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, r"^3:\d+: .*Mounts.mount\("):
                self.preview(bad + "\n" + listener)
        for key in ('""', '1', 'ev.key', '"se" .. "at"', '"unavailable-key"'):
            for bad in (rule.replace('"seat"', key) + "\n" + listener,
                        rule + "\n" + listener.replace('"seat"', key)):
                with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, "literal.*key"):
                    self.preview(bad)
        for record in ("", ", {}", ', {other = "seat"}', ', {key = "seat", key = "seat"}',
                       ', {key = "seat", outcome = "accepted"}', ", filters"):
            bad = listener.replace(', {key = "seat"}', record)
            with self.subTest(record=record), self.assertRaisesRegex(ValueError, r"^4:\d+: "):
                self.preview(rule + "\n" + bad)
        with self.assertRaisesRegex(ValueError, r"^5:\d+: duplicate.*Events.mount_result.*seat"):
            self.preview("\n".join([rule, listener, listener]))
        for step in (":where(function() return true end)", ":cooldown(1)"):
            bad = listener.replace(":run", "\n    " + step + ":run")
            with self.subTest(step=step), self.assertRaisesRegex(ValueError, r"^5:5: .*Events.mount_result"):
                self.preview(rule + "\n" + bad)

    def test_scope_positions_erased_types_and_no_execution(self):
        source = """error("must never run")
local s = [=[Rule.when(Events.phase) --@stage]=]
type Foo = typeof(Combat.damage)
do local Combat = {}; Combat.damage() end -- World.tick()
local other = {}; other:filter_alive()
local label = "é"; Combat.damage()
if false then Combat.damage() end"""
        report = self.preview(source)
        self.assertEqual(report["sites"], [
            dict(member="Combat.damage", line=8, column=21), dict(member="Combat.damage", line=9, column=15)])
        result = self.preview("Tx.run(function(scope) scope:check(Combat.damage()) end)")
        self.assertEqual([site["member"] for site in result["sites"]], ["Tx.run", "tx:check", "Combat.damage"])

    def test_duplicate_stage_binding_fails_at_the_second_key_before_analysis(self):
        for name, key in (("signal_hud", "watch_progress"), ("whistle_input", "whistle"),
                          ("ward_panel", "ward_reply"),
                          ("stage", "hud_target"), ("receipts", "mug_shatter")):
            source = m7_api.starter(name)
            duplicate = source[source.index("Stage.foley."):] if name == "receipts" else source.split("\n", 2)[2]
            with self.subTest(name=name), patch.object(m7_edit, "analyze") as analyze:
                result = self.edit(name, source + duplicate)
                self.assertFalse(result["ok"])
                self.assertNotIn("grants", result)
                diagnostic, = result["diagnostics"]
                self.assertEqual((diagnostic["line"], diagnostic["column"]),
                                 (source.count("\n") + 1, duplicate.index('"') + 1))
                self.assertIn("duplicate", diagnostic["message"])
                self.assertIn(key, diagnostic["message"])
                analyze.assert_not_called()

    def test_binding_identity_uses_literal_keys_and_allows_distinct_skip_focus(self):
        first = 'Stage.ui.bind_target("left", {hp = "hp_ratio"})'
        other = 'Stage.ui.bind_target("right", {prompt = "dodge"})'
        with self.assertRaisesRegex(ValueError, r"^4:\d+: duplicate.*left"):
            self.preview(first + "\n" + other.replace("right", "left"), "stage")
        report = self.preview("\n".join((first, other,
            'Stage.input.bind_action("skip", {op = "request_skip_vote"})',
            'Stage.input.bind_action("skip", {op = "request_line_skip"})')), "stage")
        self.assertEqual([site["binding_key"] for site in report["sites"]], ["left", "right", "skip", "skip"])

    def test_source_preview_distinguishes_actual_keys_from_declaration_examples(self):
        self.path.write_text(m7_api.starter("whistle_input").replace('"whistle"', '"bell"'), encoding="utf-8")
        command = [sys.executable, "-ISB", m7_needs.__file__, "--source", self.path]
        output = subprocess.check_output(command, text=True)
        self.assertIn('Luau declaration example Stage.input.bind_action("whistle"', output)
        self.assertIn('3:1  Stage.input.bind_action(project_action) key "bell"', output)
        report = json.loads(subprocess.check_output([*command, "--json"]))
        self.assertEqual(report["sites"][0]["binding_key"], "bell")
        self.assertTrue(report["contexts"][0]["declaration_is_example"])

    def test_consent_binding_requires_literal_in_module_and_no_vm_listener(self):
        site = 'Stage.ui.bind_consent_prompt("hierarchical_mandate")'
        report = self.preview(site, "stage")
        self.assertEqual(report["namespace_mask"], "0x00000221")
        self.assertEqual(report["stage_event_mask"], "0x0000000000000000")
        for body in (site + "\n" + site, "do " + site + " end", "local x = " + site,
                     site.replace('"hierarchical_mandate"', 'kind'),
                     site.replace("mandate", "mandates"), site.replace(")", ", true)"),
                     'Stage.ui.request_consent_dialog({})'):
            with self.subTest(body=body), self.assertRaises(ValueError):
                self.preview(body, "stage")
        explicit = self.preview('Stage.events.tick_receipts(function(receipts) '
                                'local err = Stage.ui.request_consent_dialog({}) end)', "stage")
        self.assertEqual(explicit["namespace_mask"], report["namespace_mask"])
        self.assertEqual(explicit["stage_event_mask"], "0x0000000000000001")

    def test_exact_selectors_and_subscriptions(self):
        for row in m7_api.inventory()[1].values():
            if "declaration" in row:
                report = self.preview(row["declaration"], "stage")
                self.assertEqual(report["namespace_mask"], row["namespace_mask"])
                self.assertEqual(report["sites"][0]["member"], row["grant_context"])
        report = self.preview("Stage.events.frame_ui(function() Stage.photo.enter() end)", "stage")
        self.assertEqual(report["namespace_mask"], "0x00001220")
        self.assertEqual(report["stage_event_mask"], "0x0000000000000002")
        report = self.preview("Combat.on_parry_clash(function() end)")
        self.assertEqual(report["subscriptions"][0]["event"], "Events.parry_clash")

    def test_reject_uncertain_host_shapes_and_invalid_code(self):
        for line in (
            "local C = Combat", "local f = Combat.damage", "local a = {Combat}", "Combat['damage']()",
            "Combat[name]()", "Combat.damage = nil", "(Combat :: any).damage()", "require('stuff')",
            "getfenv().Combat.damage()", "local f = typeof(Combat)", "local x = _G", "Stage.anim.start_scene()",
            "Rule.when('phase')", "Rule.when(foo)", "Rule.when(Combat.damage)", "Events.phase()",
            "local q = Query.actors_near()", "Query.actors_near():run(function() end)",
            "Rule.when(Events.phase):atomic():atomic():run(function() end)", "tx:check(nil)",
            "Tx.run(function(t) local c = t end)", "Tx.run(function(t) return function() t:check() end end)",
            "declare global X: any", "type function f() end", "--@stage", "--!nocheck", "if local x = 1 then end",
            "local y =" + "(" * 120 + "1" + ")" * 120,
        ):
            with self.subTest(line=line), self.assertRaisesRegex(ValueError, r"^4:\d+: "):
                self.preview("Combat.damage()\n" + line)
        for line in (
            'Stage.ui.bind_target("hud", fields)', 'Stage.ui.bind_target("hud", {["prompt"]="jump"})',
            'Stage.ui.bind_target("hud", {prompt=op})', 'Stage.ui.bind_target("hud", {hp="x",hp="x"})',
            'Stage.input.bind_action("skip", {op="request_skip_vote", extra="x"})',
            'Stage.input.bind_action("skip", {op="send_coop_action"})', 'Stage.input.bind_action("skip",{op=k})',
            "Stage.events.scene_ack(function() end)", "Stage.events.when(Stage.events.tick_receipts, function() end)",
            "Stage.events.when(foo, function() end)", "Stage.photo.enter()",
        ):
            with self.subTest(line=line), self.assertRaisesRegex(ValueError, r"^3:\d+: "):
                self.preview(line, "stage")

    def test_cli_emits_json_only_after_complete_success(self):
        command = [sys.executable, "-ISB", m7_needs.__file__, "--source", self.path, "--json"]
        self.path.write_bytes(m7_api.starter("stage").replace("\n", "\r\n").encode())
        report = json.loads(subprocess.check_output(command))
        self.assertEqual(report["namespace_mask"], "0x00000020")
        self.path.write_bytes(b"--!strict\n--@sim\nCombat.damage()\nlocal hidden = Combat\n")
        failed = subprocess.run(command, capture_output=True)
        self.assertEqual((failed.returncode, failed.stdout), (1, b""))
        self.assertIn(b"4:16:", failed.stderr)
        self.assertNotIn(b"Traceback", failed.stderr)

    def test_v5_ref_keys_preserve_colons_and_floats_stay_locale_independent(self):
        root = m7_needs.parse('local boss = Ref.actor("core:knell_colossus")\nlocal n = 1.5',
                              binary=self.session.binary, edit=True)
        call_node, num_node = root.children
        self.assertEqual(call_node.children[1].kind, "string")
        self.assertEqual(call_node.children[1].token, "core:knell_colossus")
        self.assertEqual((num_node.kind, num_node.token), ("number", "1.5"))
        # Verify locale-independent float serialization under comma-decimal LC_ALL.
        env = dict(os.environ, LC_ALL="de_DE.UTF-8")
        out = subprocess.check_output(
            [str(self.session.binary)], input="local n = 1.5\n", env=env, text=True, timeout=10,
        )
        self.assertIn('["number",1,11,"1.5"]', out)
        self.assertNotIn("1,5", out)

    def test_v5_rule_on_and_grants_header_parse_and_infer_cleanly(self):
        source = (
            "--!strict\n"
            "--@sim\n"
            "--@grants sapphire.world, sapphire.ai, sapphire.combat, sapphire.events, sapphire.flow\n"
            'Rule.on(Events.Combat.phase, { where = function(ev) return ev.phase == 1 end, priority = "early", coalesce = "per_tick" }, function(ev)\n'
            '    Ai.set_brain(ev.actor, "tolling")\n'
            '    World.add_counter("phases", 1)\n'
            "end)\n"
        )
        self.assertEqual(
            m7_needs.parse_grants_header(source),
            ["sapphire.world", "sapphire.ai", "sapphire.combat", "sapphire.events", "sapphire.flow"],
        )
        self.path.write_text(source, encoding="utf-8")
        report = m7_needs.preview(self.path, session=self.session)
        self.assertEqual(report["namespace_mask"], "0x08008061")
        self.assertEqual([s["event"] for s in report["subscriptions"]], ["Events.phase"])
        self.assertEqual(report["subscriptions"][0]["subscription_bit"], 120)

    def preview_text(self, source):
        self.path.write_text(source, encoding="utf-8")
        return m7_needs.preview(self.path, session=self.session)

    def test_panel_condition_accepts_a_boolean_or_a_whole_number(self):
        source = m7_api.starter("ward_panel")
        for value in ("1", "-2147483648", "true", "false"):
            with self.subTest(value=value):
                report = self.preview_text(source.replace("equals = 1", f"equals = {value}"))
                self.assertEqual([site["member"] for site in report["sites"]], ["Stage.ui.bind_panel"])

    def test_grants_header_accepts_short_names_and_must_cover_every_call(self):
        body = 'Rule.on(Events.phase, {}, function(ev)\n    World.add_counter("phases", 1)\nend)\n'
        for names in ("world, combat, events, flow", "sapphire.world, combat, events, jobs",
                      "world, ai, combat, events, flow"):
            with self.subTest(names=names):
                self.preview_text(f"--!strict\n--@sim\n--@grants {names}\n{body}")
        for names, missing in (("world, events, flow", "sapphire.combat"),
                               ("query", "sapphire.world, sapphire.combat, sapphire.events, sapphire.flow")):
            with self.subTest(names=names), self.assertRaises(ValueError) as caught:
                self.preview_text(f"--!strict\n--@sim\n--@grants {names}\n{body}")
            self.assertEqual(str(caught.exception), f"3:1: --@grants is missing {missing}")
        for names in ("worlds", "sapphire.liveops", "sapphire.world,"):
            with self.subTest(names=names), self.assertRaisesRegex(ValueError, "3:1: invalid namespace"):
                self.preview_text(f"--!strict\n--@sim\n--@grants {names}\n{body}")
        stage = m7_api.starter("ward_panel").replace("--@stage\n", "--@stage\n--@grants NAMES\n")
        self.preview_text(stage.replace("NAMES", "ui, sim_read"))
        with self.assertRaisesRegex(ValueError, r"--@grants is missing Stage\."):
            self.preview_text(stage.replace("NAMES", "vfx"))

    def test_buffer_library_is_a_builtin(self):
        report = self.preview_text("--!strict\n--@sim\nlocal rows = buffer.create(16)\nbuffer.writeu32(rows, 0, 1)\n"
                                   'World.add_counter("rows", buffer.readu32(rows, 0))\n')
        self.assertEqual([site["member"] for site in report["sites"]], ["World.add_counter"])

    def test_v5_files_are_sent_to_the_sarif_check(self):
        sentence = "m7_needs.py covers the v4 starters. Check v5 files with `m7_api.py --sarif FILE`."
        for body in ('Quest.spawn_emergent("ferry")\n', "local mask = CollisionLayer.mask(CollisionLayer.PLAYER)\n",
                     "local bytes = Physics.RAY_REQ_STRIDE\n"):
            with self.subTest(body=body):
                self.path.write_text("--!strict\n--@sim\n" + body, encoding="utf-8")
                run = subprocess.run([sys.executable, "-B", m7_needs.__file__, "--source", str(self.path)],
                                     capture_output=True, text=True, timeout=60)
                self.assertEqual(run.returncode, 1, run.stdout)
                self.assertIn(sentence, run.stderr)
        with self.assertRaisesRegex(ValueError, "Expected an exact Luau member name"):
            self.preview_text('--!strict\n--@sim\nWorld.no_such_member("a")\n')

    def test_rule_options_that_no_type_defines_are_refused(self):
        for option in ("fact_kind", "subject_tag", "realm_id", "polity_id"):
            with self.subTest(option=option), self.assertRaisesRegex(ValueError, option):
                self.preview_text(f"--!strict\n--@sim\nRule.on(Events.phase, {{ {option} = 1 }}, function(ev) end)\n")


if __name__ == "__main__":
    unittest.main()
