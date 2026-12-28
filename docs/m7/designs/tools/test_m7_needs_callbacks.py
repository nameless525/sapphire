"""Direct callback aliases must agree in the grant preview and the edit checks."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

if __package__:
    from . import luau_check, m7_api as api, m7_edit as edit, m7_needs as needs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api as api
    import m7_edit as edit
    import m7_needs as needs


def handlers(source):
    """Move one final inline callback into equivalent declarations."""
    head, body = source.rstrip().split(":run(function(")
    prefix, rule = head.split("Rule.when(")
    for declaration, after in (
        ("local function apply(", ""),
        ("local function issue(", "local apply = issue"),
        ("local _, apply = 0, function(", ""),
        ("local function issue(", "local copy = issue\nlocal apply = copy\nissue = function() end"),
        ("local function issue(", "local function apply() end\napply = issue"),
        ("local function issue(", "local function apply() end\napply = issue :: Handler"),
        ("local function apply() end\napply = function(", ""),
        ("local apply\nfunction apply(", ""),
        ("local function apply(", "do\n    local function apply() end\n    apply()\nend"),
    ):
        yield prefix + declaration + body.removesuffix(")") + "\n" + after + "\nRule.when(" + rule + ":run(apply)\n"
    yield prefix + "local apply = (function(" + body.removesuffix(")") + " :: Handler)\nRule.when(" + rule + ":run(apply)\n"


class CallbackTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.session = needs.EditSession()
        cls.work = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.work.cleanup)

    def check(self, source, name):
        root = needs.parse(source, binary=self.session.binary, edit=True)
        needs.check_pilot(root, name, api.author_template(name)[0])
        return self.session.report(root, api.STARTERS[name].mode)

    def preview(self, body, mode="sim"):
        root = needs.parse(body, binary=self.session.binary)
        return self.session.report(root, mode)

    def read_edits(self):
        """A captured alias retains the live read after the original local is rebound."""
        for name, call, fallback, before, mask in (
            ("beacon", 'Codex.is_discovered("beacon_diagram")', "false", "local journal", "0x0C10A001"),
            ("receipts", "Stage.sim_read.local_slot()", "nil", "Stage.events.tick_receipts", "0x00002221"),
        ):
            source = api.starter(name)
            helper = (f"local read, _ = function() return {call} end, math.abs(-1)\nlocal alias = read\n"
                      f"read = function() return {fallback} end\nlocal _ = read()\n"
                      "local function observe() return alias() end\n")
            deferred = source.replace(call, "observe()").replace(before, helper + before, 1)
            cached = source.replace(call, "cached")
            yield name, call, mask, deferred, (
                cached.replace(before, f"local cached = {call}\n" + before, 1),
                cached.replace(before, helper + "local cached = observe()\n" + before, 1),
            )

    def test_module_reads_reject_direct_calls_and_called_helpers_without_partial_grants(self):
        for name, call, mask, _, edits in self.read_edits():
            for source in edits:
                with self.subTest(name=name, source=source):
                    path = Path(self.work.name, name + ".luau")
                    path.write_text(source, encoding="utf-8")
                    self.assertEqual(needs.preview(path, session=self.session)["namespace_mask"], mask)
                    row = needs.check_example(name, path, "unused", session=self.session)
                    self.assertEqual(row["phase"], "pilot", row)
                    self.assertFalse({"grants", "namespace_mask", "sites", "combined_mask"} & row.keys())
                    issue, = row["diagnostics"]
                    prefix = source[:source.index(call)]
                    self.assertEqual((issue["line"], issue["column"]),
                                     (prefix.count("\n") + 1, len(prefix.split("\n")[-1]) + 1))
                    self.assertIn(call.split("(")[0] + " out of module initialization", issue["message"])

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict callback checks")
    def test_deferred_read_helpers_preserve_grants_and_observe_changes(self):
        runner = luau_check.build()
        for name, _, mask, source, _ in self.read_edits():
            with self.subTest(name=name):
                path = Path(self.work.name, name + ".luau")
                path.write_text(source, encoding="utf-8")
                row = needs.check_example(name, path, os.environ["LUAU_ANALYZER"], session=self.session)
                self.assertTrue(row["ok"], row)
                self.assertEqual(row["namespace_mask"], mask)
                run = subprocess.run([runner, "pilot", path.name], capture_output=True, text=True,
                                     input=api.assemble(name, author=source), timeout=10)
                self.assertEqual(run.returncode, 0, run.stderr)

    def test_aliases_keep_the_record_limit_and_actor_guard_without_partial_grants(self):
        move = 'Combat.force_move(ev.actor, "phase_shift")'
        brain = 'Ai.set_brain(ev.actor, "tolling")'
        order = 'Combat.force_move(guard, "overhead")'
        answer = 'World.set_flag("ward_answered", 1)'
        # Test the command errors manually, so SAP013 alone cannot catch the edit.
        knell = api.starter("atomic").replace(brain, f"if {brain} then return end").replace(
            move, f"if {move} then return end\n        if {move} then return end")
        ward = api.starter("ward_order").replace(" or not Actor.is_alive(guard)", "").replace(
            order, f"if {order} then return end").replace(answer, f"if {answer} then return end")
        for name, source, reason in (("atomic", knell, "two command records"),
                                     ("ward_order", ward, "check Actor.is_alive")):
            for edit in [source, *handlers(source)]:
                with self.subTest(name=name, edit=edit):
                    path = Path(self.work.name, name + ".luau")
                    path.write_text(edit, encoding="utf-8")
                    row = needs.check_example(name, path, "unused", session=self.session)
                    self.assertFalse(row["ok"])
                    self.assertEqual(row["phase"], "pilot")
                    self.assertIn(reason, row["diagnostics"][0]["message"])
                    self.assertFalse({"grants", "namespace_mask", "sites", "combined_mask"} & row.keys())

    def test_shared_handler_needs_checks_on_every_nonatomic_use(self):
        source = list(handlers(api.starter("atomic")))[1]
        self.check(source + "Rule.when(Events.phase):atomic():run(issue)", "atomic")
        for use in ("Rule.when(Events.phase):run(issue)", "Rule.when(Events.phase):run(apply)",
                    "Rule.when(Events.phase):run(function(ev) apply(ev) end)"):
            with self.subTest(use=use), self.assertRaisesRegex(ValueError, "discarded Ai.set_brain"):
                self.check(source + use, "atomic")

    def test_shadowing_and_conditional_replacement_are_distinct(self):
        body = "local function apply() end\n"
        run = "Rule.when(Events.phase):atomic():run(apply)"
        bad = "function() if Tx.run(function(tx) end) then return end end"
        self.preview(body + f"do local apply = {bad} end\n" + run)
        self.preview(body + run + f"\napply = {bad}")
        for write in (f"if true then apply = {bad} end", f"while true do apply = {bad} end"):
            with self.subTest(write=write), self.assertRaisesRegex(ValueError, "directly bound local"):
                self.preview(body + write + "\n" + run)
        with self.assertRaisesRegex(ValueError, "nest transactions"):
            self.preview(body + f"local other = {bad}\napply = other\n" + run)

    def test_deferred_each_uses_the_captured_alias_and_rejects_an_unstable_target(self):
        source = ("local function hit() end\nlocal apply = hit\n"
                  "Rule.when(Events.phase):run(function() Query.actors_near():each(apply) end)\n")
        bad = " = function() if Tx.run(function(tx) end) then return end end"
        self.preview(source + "hit" + bad)
        with self.assertRaisesRegex(ValueError, "directly bound local"):
            self.preview(source + "apply" + bad)
        mixed = source.replace("hit() end", 'hit() World.set_flag("done", true) end')
        with self.assertRaisesRegex(ValueError, "inside Tx.run"):
            self.preview(mixed.replace("Query.", "if Tx.run(function(tx) end) then return end Query."))

    def test_named_queries_propagate_one_witness_per_body_and_respect_branches(self):
        # A diamond at each level must not inline the shared leaf 2**32 times.
        levels = ['local function hit0() World.set_flag("done", true) end']
        for i in range(32):
            query = f"Query.actors_near():each(hit{i})\n"
            levels.append(f"local function hit{i+1}()\n{query}{query}end")
        source = "\n".join(levels) + "\nRule.when(Events.phase):run(function(ev)\n"
        tx = "if Tx.run(function(tx) end) then return end\n"
        use = "Query.actors_near():each(hit32)\n"
        self.preview(source + "if ev.phase == 1 then\n" + tx + "else\n" + use + "end\nend)")
        for body in (tx + use, use + tx):
            with self.subTest(body=body), self.assertRaisesRegex(ValueError, "World.set_flag inside Tx.run"):
                self.preview(source + body + "end)")

    def examples(self):
        for name, mask in (("atomic", "0x08008060"), ("ward_order", "0x08008045")):
            for source in handlers(api.starter(name)):
                yield name, source, mask
        before, rest = api.starter("surge").split(":each(function(hit)\n")
        effect, after = rest.split("            end)")
        helper = "local function damage(hit: Hit)\n" + effect + "end\nlocal apply = damage\n"
        yield "surge", before.replace("Rule.when(", helper + "Rule.when(") + ":each(apply)" + after, "0x0800F0C4"
        yield "surge", api.starter("surge").replace("            end)", "            end :: (Hit) -> ())"), "0x0800F0C4"
        yield "receipts", api.starter("receipts").rstrip().removesuffix(")") + " :: Callback)", "0x00002221"
        quest = api.starter("quest").replace(":where(watching)", ":where((watching :: (QuestEvent) -> boolean))")
        yield "quest", quest.replace(":run(finish)", ":run((finish :: (QuestEvent) -> ()))"), "0x08108000"
        sim = api.starter("sim")
        yield "sim", sim.replace(":run(function", ":run((function").rstrip() + ")", "0x08008060"
        typed = sim.replace("end)\n    :run", "end :: Filter)\n    :run").rstrip().removesuffix(")") + " :: Handler)"
        typed = typed.replace("end)\n        if err", "end :: (Context) -> ()) :: Fault?\n        if err")
        for test in ("err", "(err :: Fault?)", "(err :: Fault?) ~= nil", "not ((err :: Fault?) == nil)",
                     "((nil :: Fault?) ~= (err :: Fault?)) :: boolean"):
            yield "sim", typed.replace("if err then", f"if {test} then"), "0x08008060"
        direct = typed.replace("local err = Tx.run", "if (Tx.run")
        yield "sim", direct.replace(" :: Fault?\n        if err then", " :: Fault?) ~= nil then"), "0x08008060"

    def test_assertions_preserve_predicates_literals_and_immediate_result_checks(self):
        whistle = api.starter("whistle").replace("function(ev)", "function(ev: ActionPressed)").replace(
            "end)\n    :run", "end :: (ActionPressed) -> boolean)\n    :run")
        self.check(whistle, "whistle")
        with self.assertRaisesRegex(ValueError, 'unknown Events.action_pressed key "whislte"'):
            self.check(whistle.replace('"whistle"', '"whislte"'), "whistle")
        with self.assertRaisesRegex(ValueError, "SAP011.*World.set_flag"):
            self.check(whistle.replace("return ev.key", 'World.set_flag("signal_heard", true) return ev.key'), "whistle")
        for guard in ("if (err :: Fault?) then end", "if (err or false) :: boolean then return end",
                      "local other = err\n        if (other :: Fault?) ~= nil then return end"):
            with self.subTest(guard=guard), self.assertRaisesRegex(ValueError, "SAP013.*outer Tx.run"):
                self.check(api.starter("sim").replace("if err then return end", guard), "sim")
        with self.assertRaisesRegex(ValueError, "expected a callback"):
            self.preview("Rule.when(Events.phase):run((if true then f else g) :: Handler)")

    def test_valid_callbacks_keep_the_same_grants_in_both_parser_modes(self):
        for name, source, expected in self.examples():
            with self.subTest(name=name, source=source):
                report = self.check(source, name)
                self.assertEqual(report["namespace_mask"], expected)
                self.assertEqual(self.preview(source, api.STARTERS[name].mode), report)

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict callback checks")
    def test_strict_analysis_of_named_alias_and_replacement_handlers(self):
        jobs, masks = [], []
        for name, source, mask in self.examples():
            path = Path(self.work.name, f"{name}-{len(jobs)}.luau")
            path.write_text(source, encoding="utf-8")
            jobs.append((name, path))
            masks.append(mask)
        batch = needs.batch(jobs, analyzer=os.environ["LUAU_ANALYZER"])
        self.assertTrue(batch["ok"], [row for row in batch["results"] if not row["ok"]])
        self.assertEqual([row["namespace_mask"] for row in batch["results"]], masks)

    def test_multi_assign_swap_and_earlier_closure_mutation_cannot_bypass_atomic(self):
        unsafe = "local function unsafe() if Tx.run(function(tx) end) then return end end\n"
        safe = "local function safe() end\n"
        # Multi-assign evaluates all RHS expressions before binding LHS targets.
        swap_bad = (unsafe + safe +
                    "local a = unsafe\nlocal b = safe\na, b = safe, a\n"
                    "Rule.when(Events.phase):atomic():run(b)\n")
        with self.assertRaisesRegex(ValueError, "nest transactions"):
            self.preview(swap_bad)
        swap_good = (unsafe + safe +
                     "local a = unsafe\nlocal b = safe\na, b = safe, a\n"
                     "Rule.when(Events.phase):atomic():run(a)\n")
        self.preview(swap_good)
        # Earlier closure mutating an upvalue invalidates deferred resolution.
        upvalue_bad = (unsafe + safe +
                       "local f = safe\nlocal function mutate() f = unsafe end\nf = safe\n"
                       "Rule.when(Events.phase):run(mutate)\n"
                       "Rule.when(Events.phase):atomic():run(function() Query.actors_near():each(f) end)\n")
        with self.assertRaisesRegex(ValueError, "directly bound local"):
            self.preview(upvalue_bad)
        # Calling a closure at module scope also invalidates upvalue-mutated locals.
        call_bad = (unsafe + safe +
                    "local f = safe\nlocal function mutate() f = unsafe end\nf = safe\nmutate()\n"
                    "Rule.when(Events.phase):atomic():run(f)\n")
        with self.assertRaisesRegex(ValueError, "directly bound local"):
            self.preview(call_bad)
        # Side-effecting call inside multi-assign RHS invalidates pre_env for later RHS reads.
        rhs_call_bad = (unsafe + safe +
                        "local a = safe\nlocal b = safe\nlocal function mutate() a = unsafe return safe end\n"
                        "a = safe\na, b = mutate(), a\n"
                        "Rule.when(Events.phase):atomic():run(b)\n")
        with self.assertRaisesRegex(ValueError, "directly bound local"):
            self.preview(rhs_call_bad)
        # Side-effecting call inside multi-assign LHS index invalidates pre_env before RHS reads.
        lhs_call_bad = (unsafe + safe +
                        "local t = {}\nlocal a = safe\nlocal b = safe\n"
                        "local function mutate() a = unsafe return 1 end\n"
                        "a = safe\nt[mutate()], b = 1, a\n"
                        "Rule.when(Events.phase):atomic():run(b)\n")
        with self.assertRaisesRegex(ValueError, "directly bound local"):
            self.preview(lhs_call_bad)
        # Higher-order builtins (string.gsub / table.sort) and spoofed :run method calls
        # synchronously invoking a mutating closure invalidate upvalue-mutated locals.
        for ho_call in (
            'string.gsub("a", "a", mutate)',
            "local t = {2, 1}\ntable.sort(t, mutate)",
            "local t = { run = mutate }\nt:run()",
        ):
            ho_bad = (unsafe + safe +
                      "local f = safe\nlocal function mutate() f = unsafe return false end\nf = safe\n"
                      + ho_call + "\nRule.on(Events.phase, f)\n")
            with self.subTest(ho_call=ho_call), self.assertRaisesRegex(ValueError, "directly bound local"):
                self.preview(ho_bad)

    def test_save_state_v2_is_validated_by_check_commands(self):
        beacon = api.starter("beacon")
        bad_key = beacon + '\nlocal st = Save.state_v2("bad key!", 2, { x = 1 })\n'
        with self.assertRaisesRegex(ValueError, "literal Save.state key"):
            self.check(bad_key, "beacon")
        bad_nil = beacon + '\nlocal st = Save.state_v2("good_key", 2, { x = nil })\n'
        with self.assertRaisesRegex(ValueError, "annotate nil Save.state defaults"):
            self.check(bad_nil, "beacon")
        bad_init_write = beacon + '\nlocal st = Save.state_v2("good_key", 2, { x = 1 })\nst.x = 2\n'
        with self.assertRaisesRegex(ValueError, "move Save.state writes"):
            self.check(bad_init_write, "beacon")
        good_v2 = beacon + '\nlocal st = Save.state_v2("good_key", 2, { x = 1 })\n'
        self.check(good_v2, "beacon")

    def test_rule_on_key_where_atomic_cast_on_result_and_literals(self):
        # Missing opts on a result event must still require key.
        with self.assertRaisesRegex(ValueError, 'add key ='):
            self.preview("Rule.on(Events.affordance_result, function(ev) end)\n")
        # where / cooldown forbidden on result events.
        with self.assertRaisesRegex(ValueError, "remove where"):
            self.preview('Rule.on(Events.affordance_result, { key = "k", where = function(ev) return true end }, function(ev) end)\n')
        with self.assertRaisesRegex(ValueError, "remove cooldown"):
            self.preview('Rule.on(Events.affordance_result, { key = "k", cooldown = 5 }, function(ev) end)\n')
        # Unknown options and invalid string priority rejected.
        with self.assertRaisesRegex(ValueError, "unknown Rule.on option"):
            self.preview('Rule.on(Events.phase, { atmoic = false }, function(ev) end)\n')
        with self.assertRaisesRegex(ValueError, "invalid Rule.on priority"):
            self.preview('Rule.on(Events.phase, { priority = "bogus_prio" }, function(ev) end)\n')
        # Cast on atomic = (false :: boolean) must not bypass SAP013!
        cast_atomic = (
            'Rule.on(Events.phase, { atomic = (false :: boolean) }, function(ev)\n'
            '    Ai.set_brain(ev.actor, "tolling")\n'
            'end)\n'
        )
        with self.assertRaisesRegex(ValueError, "discarded Ai.set_brain"):
            self.check(cast_atomic, "atomic")
        # Cast on opts.where predicate is accepted and checked cleanly.
        whistle_rule_on = (
            'local function is_whistle(ev: ActionPressed): boolean\n'
            '    return ev.key == "whistle"\n'
            'end\n'
            'Rule.on(Events.action_pressed, { where = (is_whistle :: Filter) }, function(ev)\n'
            '    World.set_flag("signal_heard", true)\n'
            'end)\n'
        )
        self.check(whistle_rule_on, "whistle")
        # m7_literals validates Rule.on inline where and handler string literals (catches "whislte").
        inline_where_bad = (
            'Rule.on(Events.action_pressed, { where = function(ev) return ev.key == "whislte" end }, function(ev)\n'
            '    World.set_flag("signal_heard", true)\n'
            'end)\n'
        )
        with self.assertRaisesRegex(ValueError, 'unknown Events.action_pressed key "whislte"'):
            self.check(inline_where_bad, "whistle")
        inline_handler_bad = (
            'Rule.on(Events.action_pressed, function(ev)\n'
            '    if ev.key == "whislte" then World.set_flag("signal_heard", true) end\n'
            'end)\n'
        )
        with self.assertRaisesRegex(ValueError, 'unknown Events.action_pressed key "whislte"'):
            self.check(inline_handler_bad, "whistle")
        # on_result cannot spoof a listener for an unrelated claim in another handler.
        spoof = (
            'Rule.on(Events.phase, { key = "k", on_result = function(res) end }, function(ev) end)\n'
            'Rule.on(Events.phase, function(ev)\n'
            '    Ai.reserve_affordance(ev.actor, "chair", 0, "k")\n'
            'end)\n'
        )
        with self.assertRaisesRegex(ValueError, "Events.affordance_result"):
            self.preview(spoof)
        # Legitimate in-handler claim + on_result passes (including multi-branch same key!).
        legit = (
            'Rule.on(Events.phase, { key = "k", on_result = function(res) end }, function(ev)\n'
            '    if ev.phase == 1 then\n'
            '        Ai.reserve_affordance(ev.actor, "chair", 0, "k")\n'
            '    else\n'
            '        Ai.reserve_affordance(ev.actor, "chair", 1, "k")\n'
            '    end\n'
            'end)\n'
        )
        self.preview(legit)
        # Duplicate Rule.on option keys must be rejected.
        with self.assertRaisesRegex(ValueError, 'duplicate Rule.on option "key"'):
            self.preview('Rule.on(Events.phase, { key = "a", key = "b" }, function(ev) end)\n')

    def test_edit_read_body_accepts_canonical_grants_header_and_guards_body(self):
        good = Path(self.work.name, "with_grants.luau")
        good.write_text(
            "--!strict\n--@sim\n--@grants sapphire.world, sapphire.flow\n"
            'Rule.on(Events.phase, function(ev) World.set_flag("ok", true) end)\n',
            encoding="utf-8",
        )
        body = edit.read_body("sim", good)
        self.assertTrue(body.startswith("--@grants sapphire.world, sapphire.flow\n"))
        bad_ns = Path(self.work.name, "bad_grants.luau")
        bad_ns.write_text("--!strict\n--@sim\n--@grants bogus.ns\nlocal x = 1\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "invalid namespace in --@grants"):
            edit.read_body("sim", bad_ns)
        empty_seg = Path(self.work.name, "empty_seg_grants.luau")
        empty_seg.write_text("--!strict\n--@sim\n--@grants sapphire.world, , \nlocal x = 1\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "invalid namespace in --@grants"):
            edit.read_body("sim", empty_seg)
        with self.assertRaisesRegex(ValueError, "invalid namespace in --@grants"):
            needs.parse_grants_header("--!strict\n--@sim\n--@grants sapphire.world, , \nlocal x = 1\n")
        bad_body_dir = Path(self.work.name, "body_dir.luau")
        bad_body_dir.write_text(
            "--!strict\n--@sim\n--@grants sapphire.world\n--!nonstrict\nlocal x = 1\n",
            encoding="utf-8",
        )
        with self.assertRaisesRegex(ValueError, "keep directives in the two-line header"):
            edit.read_body("sim", bad_body_dir)


if __name__ == "__main__":
    unittest.main()
