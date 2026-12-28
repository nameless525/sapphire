#!/usr/bin/env python3
"""Tests for designs/tools/m7_migrate_v5.py deterministic AST-backed v4 -> v5 codemod."""
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

if __package__:
    from . import luau_check, m7, m7_api, m7_migrate_v5, m7_needs
    from .test_m7_luau_v5 import call_mismatches
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7
    import m7_api
    import m7_migrate_v5
    import m7_needs
    from test_m7_luau_v5 import call_mismatches


LUAU_DIR = m7.D / "luau"
TESTS_DIR = LUAU_DIR / "tests"
MIGRATE_CLI = Path(__file__).resolve().with_name("m7_migrate_v5.py")


def _strip_header(source: str) -> str:
    lines = source.splitlines()
    out = []
    in_header = True
    for line in lines:
        if in_header and (line.startswith("--!") or line.startswith("--@") or not line.strip()):
            continue
        in_header = False
        out.append(line)
    return "\n".join(out)


class MigrateV5Test(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            raise unittest.SkipTest("Offline Luau needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as err:
            raise unittest.SkipTest(str(err))
        cls.runner = luau_check.build()
        cls.parser = m7_needs.parser_binary()

    def test_all_v4_starters_migrate_cleanly_in_tempdir_and_stay_untouched(self):
        v4_files = sorted(LUAU_DIR.glob("*.luau"))
        self.assertGreaterEqual(len(v4_files), 15)
        before_hashes = {p: sha256(p.read_bytes()).hexdigest() for p in v4_files}
        idl = m7_api.load_idl()
        members = {m["name"]: m for m in idl["members"]}
        enums = {e["name"]: set(e["values"]) for e in idl["enums"]}
        without_options = 0

        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            for src_path in v4_files:
                with self.subTest(starter=src_path.name):
                    copy_path = tmp_dir / src_path.name
                    out_path = tmp_dir / f"migrated_{src_path.name}"
                    copy_path.write_bytes(src_path.read_bytes())

                    # Run CLI --out + --json on temp copy.
                    proc = subprocess.run(
                        [sys.executable, "-ISB", str(MIGRATE_CLI),
                         "--source", str(copy_path), "--out", str(out_path), "--json"],
                        capture_output=True, text=True, timeout=30,
                    )
                    self.assertEqual(proc.returncode, 0, proc.stderr)
                    report = json.loads(proc.stdout)
                    self.assertTrue(report["ok"])
                    self.assertTrue(out_path.is_file())
                    migrated = out_path.read_text(encoding="utf-8")
                    # Every call matches a published form. A rule without options passes {}.
                    self.assertEqual(call_mismatches(migrated, members, enums), [])
                    without_options += len(re.findall(r"\bRule\.on\([\w.]+, \{\}, ", migrated))

                    # Verify migrated file compiles with real Luau 0.740 compiler.
                    comp = subprocess.run([self.runner, "compile", out_path.name], input=migrated,
                                          capture_output=True, text=True, timeout=30)
                    self.assertEqual(comp.returncode, 0, f"compile failed for {src_path.name}:\n{comp.stderr}\n{migrated}")

                    # Verify strict idempotence: --check exits 0 on migrated file and 1 on unmigrated v4 copy.
                    chk_migrated = subprocess.run(
                        [sys.executable, "-ISB", str(MIGRATE_CLI), "--source", str(out_path), "--check"],
                        capture_output=True, text=True, timeout=30,
                    )
                    self.assertEqual(chk_migrated.returncode, 0, f"not idempotent for {src_path.name}:\n{chk_migrated.stderr}")

                    if report["changed"]:
                        chk_orig = subprocess.run(
                            [sys.executable, "-ISB", str(MIGRATE_CLI), "--source", str(copy_path), "--check"],
                            capture_output=True, text=True, timeout=30,
                        )
                        self.assertEqual(chk_orig.returncode, 1)

                        # Verify --diff produces a non-empty unified diff.
                        diff_proc = subprocess.run(
                            [sys.executable, "-ISB", str(MIGRATE_CLI), "--source", str(copy_path), "--diff"],
                            capture_output=True, text=True, timeout=30,
                        )
                        self.assertEqual(diff_proc.returncode, 0)
                        self.assertIn("--- a/", diff_proc.stdout)
                        self.assertIn("+++ b/", diff_proc.stdout)

        self.assertGreater(without_options, 0)
        # Guarantee zero mutation of any preserved v4 starter!
        after_hashes = {p: sha256(p.read_bytes()).hexdigest() for p in v4_files}
        self.assertEqual(before_hashes, after_hashes)

    def test_string_and_comment_immunity(self):
        source = """--!strict
--@sim
-- Comment with Rule.when(Events.phase):run(fn), World.flag("x") < 1, Fsm.start, Progression.evolve_entity
--[[ Multiline comment:
Rule.when(Events.beat):atomic():run(function() World.set_flag("n", 1) end)
local lo, hi = q:to_mask64()
]]
local doc1 = "Rule.when(Events.phase):run(fn) World.flag('x') < 1 Progression.evolve_entity Fsm.start"
local doc2 = [[Query.actors_in_radius local lo, hi = hits:to_mask64() World.set_flag("n", 1)]]
Rule.when(Events.phase)
    :where(function(ev)
        return ev.phase == 1
    end)
    :atomic()
    :run(function(ev)
        World.set_flag("phase_seen", true)
    end)
"""
        r1 = m7_migrate_v5.migrate_source(source, filename="immunity.luau", binary=self.parser)
        out = r1["output"]
        # Every comment and string literal must be preserved byte-for-byte!
        self.assertIn('-- Comment with Rule.when(Events.phase):run(fn), World.flag("x") < 1, Fsm.start, Progression.evolve_entity', out)
        self.assertIn('Rule.when(Events.beat):atomic():run(function() World.set_flag("n", 1) end)', out)
        self.assertIn('local doc1 = "Rule.when(Events.phase):run(fn) World.flag(\'x\') < 1 Progression.evolve_entity Fsm.start"', out)
        self.assertIn('local doc2 = [[Query.actors_in_radius local lo, hi = hits:to_mask64() World.set_flag("n", 1)]]', out)
        # Meanwhile real AST code WAS migrated!
        self.assertIn("Rule.on(Events.Combat.phase,", out)
        self.assertIn('World.set_flag("phase_seen", true)', out)
        # Strict idempotence!
        r2 = m7_migrate_v5.migrate_source(out, filename="immunity.luau", binary=self.parser)
        self.assertEqual(r2["output"], out)

    def test_bitmask64_renames_counters_and_custom_error_handling(self):
        source = """--!strict
--@sim
Rule.when(Events.phase)
    :where(function(ev)
        return World.flag("kills") >= 3
    end)
    :cooldown(10)
    :priority(0)
    :confirmed_only()
    :run(function(ev)
        local lo, hi = Query.actors_in_radius(ev.pos, 8.0):to_mask64()
        Combat.aoe_pulse(lo, hi, 24)
        Progression.evolve_entity(ev.actor, "ascended")
        Progression.possess_entity(ev.actor, ev.target)
        Fsm.start(ev.actor, "phase_two")
        local err = World.set_flag("kills", 4)
        if err then
            World.set_flag("error_seen", true)
            return
        end
    end)
"""
        r1 = m7_migrate_v5.migrate_source(source, filename="combo.luau", binary=self.parser)
        out = r1["output"]
        self.assertIn("Rule.on(Events.Combat.phase,", out)
        self.assertIn('World.counter("kills") >= 3', out)
        self.assertIn('World.set_counter("kills", 4)', out)
        self.assertIn('World.set_flag("error_seen", true)', out)  # bool preserved!
        self.assertIn('priority = "early"', out)
        self.assertIn("cooldown = 10", out)
        self.assertIn("confirmed_only = true", out)
        # Custom error handler present & :atomic() absent -> atomic = false emitted and guard preserved!
        self.assertIn("atomic = false", out)
        self.assertIn("if err then", out)
        # Single-value BitMask64 conversion & call argument collapse!
        self.assertIn("local mask = Query.actors_near(ev.pos, 8.0):to_mask64()", out)
        self.assertIn("Combat.aoe_pulse(mask, 24)", out)
        # Deprecated API renames!
        self.assertIn('Actor.evolve(ev.actor, "ascended")', out)
        self.assertIn("Actor.possess(ev.actor, ev.target)", out)
        self.assertIn('StateMachine.start(ev.actor, "phase_two")', out)
        # Compiles and is strictly idempotent!
        comp = subprocess.run([self.runner, "compile", "combo.luau"], input=out, capture_output=True, text=True, timeout=15)
        self.assertEqual(comp.returncode, 0, comp.stderr)
        r2 = m7_migrate_v5.migrate_source(out, filename="combo.luau", binary=self.parser)
        self.assertEqual(r2["output"], out)

    def migrate(self, body, mode="sim"):
        return m7_migrate_v5.migrate_source(f"--!strict\n--@{mode}\n{body}\n", binary=self.parser)

    def refused(self, body, message, at=None):
        with self.assertRaisesRegex(ValueError, message) as caught:
            self.migrate(body)
        if at:
            self.assertTrue(str(caught.exception).startswith(at + ": "), str(caught.exception))

    def test_a_transaction_is_unwrapped_only_when_every_line_can_move(self):
        def rule(handler):
            return f"Rule.when(Events.phase)\n    :run({handler})"
        plain = rule("""function(ev)
        local err = Tx.run(function(tx)
            -- Keep this note.
            tx:check(Ai.set_brain(ev.actor, "tolling"))
            tx:check(Combat.play_move(ev.actor, "knell"))
        end)
        if err then return end
    end""")
        out = self.migrate(plain)["output"]
        self.assertNotIn("Tx.run", out)
        self.assertNotIn("atomic", out)
        for line in ("-- Keep this note.", 'Ai.set_brain(ev.actor, "tolling")', 'Combat.play_move(ev.actor, "knell")'):
            self.assertIn("\n    " + line + "\n", out)
        kept = {
            "one line": """function(ev)
        local err = Tx.run(function(tx) tx:check(Ai.set_brain(ev.actor, "tolling")) end)
        if err then return end
    end""",
            "code on the first and last line": """function(ev)
        local err = Tx.run(function(tx) tx:check(Ai.set_brain(ev.actor, "one"))
            tx:check(Ai.set_brain(ev.actor, "two"))
            tx:check(Ai.set_brain(ev.actor, "three")) end)
        if err then return end
    end""",
            "comment before the transaction": """function(ev)
        -- The author explains the order here.
        local err = Tx.run(function(tx)
            tx:check(Ai.set_brain(ev.actor, "tolling"))
        end)
        if err then return end
    end""",
            "tx:require": """function(ev)
        local err = Tx.run(function(tx)
            tx:require(ev.health > 0, "dead")
            tx:check(Ai.set_brain(ev.actor, "tolling"))
        end)
        if err then return end
    end""",
            "code before the transaction": """function(ev)
        local hp = ev.health
        local err = Tx.run(function(tx)
            tx:check(World.add_counter("hp", hp))
        end)
        if err then return end
    end""",
            "a command without tx:check": """function(ev)
        local err = Tx.run(function(tx)
            local soft = Ai.set_brain(ev.actor, "tolling")
            if soft then World.add_counter("denied", 1) end
            tx:check(World.add_counter("seen", 1))
        end)
        if err then return end
    end""",
        }
        for name, handler in kept.items():
            with self.subTest(name):
                out = self.migrate(rule(handler))["output"]
                self.assertIn("    atomic = false,\n", out)
                words = re.findall(r"\S+", handler)
                self.assertEqual(re.findall(r"\S+", out)[-len(words):-1], words[:-1])
                self.assertEqual(self.migrate(out.split("\n", 2)[2])["output"].count("Tx.run"), 1)

    def test_error_handling_keeps_the_rule_non_atomic(self):
        call = 'World.set_flag("a", true)'
        recover = 'World.add_counter("lost", 1)'
        custom = {
            "direct": f"if {call} then {recover} end",
            "direct unequal": f"if {call} ~= nil then {recover} end",
            "unequal nil": f"local err = {call}\nif err ~= nil then {recover} end",
            "equal nil": f"local err = {call}\nif err == nil then return else {recover} end",
            "not": f"local err = {call}\nif not err then {recover} end",
            "else": f"local err = {call}\nif err then return else {recover} end\n{recover}\nlocal other = {call}\nif other then {recover} end",
            "later test": f"local err = {call}\n{recover}\nif err then return end",
            "stored": f"state.last = {call}",
            "both": f'if {call} or World.set_flag("b", true) then return end',
            "helper": f"attempt()",
            "each": f'Query.actors_near(ev.origin, 4):each(function(hit) if Combat.damage(hit.actor, 1, "fire") then return end end)',
        }
        ignored = {
            "ignored result": call,
            "bare return": f"local err = {call}\nif err then return end\n{recover}",
            "bare return unequal": f"if {call} ~= nil then return end\n{recover}",
            "bare return in else": f"local err = {call}\nif err == nil then {recover} else return end",
            "bare return after not": f"if not {call} then {recover} else return end",
            "no command": 'if World.flag("a") then return end\nlocal who = Actor.by_role("bell")\nif not who then return end',
        }
        head = f"local state = Save.state(\"log\", {{ last = nil }})\nlocal function attempt() if {call} then {recover} end end\n"
        for cases, expected in ((custom, True), (ignored, False)):
            for name, body in cases.items():
                for named in (False, True):
                    with self.subTest(name, named=named):
                        source = head + (f"local function finish(ev)\n{body}\nend\nRule.when(Events.phase):run(finish)" if named
                                         else f"Rule.when(Events.phase):run(function(ev)\n{body}\nend)")
                        self.assertEqual("atomic = false" in self.migrate(source)["output"], expected)
        with self.subTest("unknown handler"):
            out = self.migrate("local handlers = {}\nRule.when(Events.phase):run(handlers.finish)")["output"]
            self.assertIn("atomic = false", out)

    def test_standard_library_names_are_not_sdk_members(self):
        out = self.migrate('Rule.when(Events.phase):run(function(ev) World.add_counter("n", math.min(ev.phase, 3)) end)')
        self.assertIn("math.min(ev.phase, 3)", out["output"])
        self.assertEqual(out["grants"], ["sapphire.world", "sapphire.combat", "sapphire.events", "sapphire.flow"])

    def test_flags_and_counters(self):
        for body in ('local n = World.flag("open") and 1 or 0', 'local n = if World.flag("open") then 1 else 0',
                     'World.set_flag("open", ev_phase == 1)', 'if not World.flag("open") then return end',
                     'World.set_flag("open", World.flag("lit"))\nif World.flag("open") == true then return end'):
            with self.subTest(body):
                self.assertNotIn("counter", self.migrate(body)["output"])
        for body in ('local n = (World.flag("kills") or 0) + 1', 'local more = World.flag("kills") > limit',
                     'World.set_flag("kills", n + 1)\nlocal same = World.flag("kills") == n',
                     'World.set_flag("kills", if hard then 2 else 1)', 'World.set_flag("kills", 3)\nWorld.set_flag("kills", n)'):
            with self.subTest(body):
                out = self.migrate(body)["output"]
                self.assertNotIn("World.flag", out)
                self.assertNotIn("World.set_flag", out)
        self.refused('local many = World.flag("k") > 2\nWorld.set_flag("k", true)', "both a number and a boolean", "4:1")
        self.refused('local n = total\nWorld.set_flag("k", n)', "cannot tell whether", "4:1")

    def test_mask_halves_follow_their_binding(self):
        make = "local lo, hi = Query.actors_near(at, 8):to_mask64()\n"
        out = self.migrate("local mask = 5\n" + make + "Combat.aoe_pulse(lo, hi, mask)\n"
                           "local function save(lo, hi) store(lo, hi) end")["output"]
        self.assertIn("local mask_2 = Query.actors_near(at, 8):to_mask64()", out)
        self.assertIn("Combat.aoe_pulse(mask_2, mask)", out)
        self.assertIn("local function save(lo, hi) store(lo, hi) end", out)
        self.refused(make + "local x = bit32.band(lo, 3) + hi", "separate halves", "4:22")
        self.refused(make + "Combat.aoe_pulse(hi, lo)", "separate halves", "4:18")
        self.refused(make + "local function late() lo = 0 end", "separate halves")
        self.refused("local lo: number, hi: number = Query.actors_near(at, 8):to_mask64()", "two plain locals")
        self.assertIn("local mask = q:to_mask64()", self.migrate("local q = Query.actors_near(at, 8)\nlocal mask = q:to_mask64()")["output"])

    def test_filters_are_never_dropped(self):
        self.refused("local FILTER = { key = 'a' }\nRule.when(Events.quest_started, FILTER):run(function(ev) end)",
                     "use a literal filter record", "4:39")
        self.refused("Rule.when(Events.phase, { no_such_field = 1 }):run(function(ev) end)", "use a literal filter record")
        self.refused("Rule.when(Events.phase, { phase = first }):run(function(ev) end)", "use a literal filter record")
        self.refused("Rule.when(Events.phase):do_actions(function(ev) end)", "finish this Rule.when chain with :run")
        for chain, where in (
            ("", "function(ev) return ev.phase == 1 end"),
            (":where(function(e) return e.health > 0 or e.health < -5 end)",
             "function(e) return e.phase == 1 and (e.health > 0 or e.health < -5) end"),
            (":where(alive)", "function(ev) return ev.phase == 1 and alive(ev) end"),
        ):
            with self.subTest(chain):
                out = self.migrate("local function alive(ev) return ev.health > 0 end\n"
                                   f"Rule.when(Events.phase, {{ phase = 1 }}){chain}:run(function(ev) end)")["output"]
                self.assertIn(f"    where = {where},\n", out)
        out = self.migrate('Rule.when(Events.action_pressed, { key = "whistle" }):run(function(ev) end)')["output"]
        self.assertIn('{\n    key = "whistle",\n}', out)

    def test_multiline_literals_and_chain_comments_survive(self):
        text = "[[\n        eight spaces\n  two spaces\n]]"
        note = "--[[ block\n            note ]]"
        out = self.migrate(f"""do
    Rule.when(Events.phase) -- first
        -- second
        :where(function(ev) return ev.phase == 1 end)
        --[[ third
          line ]]
        :run(function(ev)
            {note}
            print({text}, `a\\
      b`)
            World.add_counter("n", 1) -- inside
        end)
end""")["output"]
        self.assertIn(text, out)
        self.assertIn(note, out)
        self.assertIn("`a\\\n      b`", out)
        self.assertIn("    -- first\n    -- second\n    --[[ third\n          line ]]\n    Rule.on(", out)
        self.assertEqual(out.count("-- inside"), 1)
        self.assertEqual(self.migrate(out.split("\n", 2)[2])["output"].count("-- first"), 1)

    def test_only_line_feeds_end_a_line(self):
        for char in ("\u2028", "\u0085", "\x0c"):
            with self.subTest(repr(char)):
                # Luau accepts only the form feed outside strings and comments.
                blank = char if char == "\x0c" else f"-- {char}"
                body = f'local note = "a{char}b"\nRule.when(Events.phase):run(function(ev)\n    print("c{char}d")\n{blank}\nend)'
                report = self.migrate(body)
                self.assertEqual(report["output"].count(char), 3)
                self.assertIn(f'\n+    print("c{char}d")\n', report["diff"].replace("\n ", "\n+"))

    def test_grants_come_from_the_idl_in_short_form(self):
        for call, mode, grant in (("Stage.jobs.table", "stage", "Stage.render"), ("Stage.a11y.x", "stage", "Stage.platform"),
                                  ("Stage.studio.begin_tx", "stage", "Stage.debug"), ("Stage.mesh.x", "stage", "Stage.mesh"),
                                  ("Character.x", "sim", "sapphire.physics"), ("Jobs.x", "sim", "sapphire.flow"),
                                  ("KernelMath.rcp_sqrt", "sim", "sapphire.flow"), ("Struct.x", "sim", "sapphire.flow"),
                                  ("LiveOps.content_revision_fast", "sim", "sapphire.save"),
                                  ("LiveOps.ugc_quota_fast", "sim", "sapphire.ugc")):
            with self.subTest(call):
                report = self.migrate(f"print({call})", mode)
                self.assertIn(grant, report["grants"])
                self.assertIn(m7_api.normalize_grant(grant.partition(".")[2], mode), report["grants"])
        self.assertEqual(self.migrate("print(KernelMath.noise_hash2_u32(1, 2, 3))")["grants"], [])
        body = 'World.add_counter("n", 1)'
        for header in ("world", "sapphire.world", "query, world"):
            source = f"--!strict\n--@sim\n-- A note first.\n--@grants {header}\n{body}\n"
            self.assertEqual(m7_migrate_v5.migrate_source(source, binary=self.parser)["output"], source)
        out = m7_migrate_v5.migrate_source(f"--!strict\n--@sim\n-- A note first.\n--@grants query\n{body}\n", binary=self.parser)
        self.assertEqual(out["output"].split("\n")[2:4], ["-- A note first.", "--@grants world, query"])

    def test_migrated_starters_declare_every_grant_and_v5_starters_are_already_migrated(self):
        for path in sorted(LUAU_DIR.glob("*.luau")):
            with self.subTest(path.name):
                out = m7_migrate_v5.migrate_source(path.read_text(encoding="utf-8"), binary=self.parser)["output"]
                self.assertEqual([row for row in m7_api.lint_source(out) if row["code"] == "SAP005"], [])
        with tempfile.TemporaryDirectory() as work:
            session, path = m7_needs.EditSession(), Path(work, "migrated.luau")
            for name, spec in m7_api.STARTERS.items():
                if spec.mode in ("sim", "stage"):
                    with self.subTest(name):
                        out = m7_migrate_v5.migrate_source(m7_api.starter(name), binary=self.parser)["output"]
                        path.write_text(out, encoding="utf-8")
                        m7_needs.preview(path, session=session)
        for path in sorted((LUAU_DIR / "v5").glob("*.luau")):
            with self.subTest(path.name):
                report = m7_migrate_v5.migrate_source(path.read_text(encoding="utf-8"), binary=self.parser)
                rules = "rule_on:" in " ".join(report["transforms"])
                self.assertEqual(report["changed"], rules, report["diff"])

    def test_every_idl_redirect_is_applied_or_reported(self):
        renames, manual, _, _ = m7_migrate_v5._idl_tables()
        rows = [row for row in m7_api.load_idl()["redirects"] if row["alias"][0].isalpha()]
        self.assertEqual({row["alias"] for row in rows}, {*renames, *manual})
        for row in rows:
            with self.subTest(row["alias"]):
                report = self.migrate(f"local pad = 1\nprint({row['alias']})", row["mode"])
                if row["alias"] in manual:
                    self.assertIn(f"print({row['alias']})", report["output"])
                    self.assertEqual([(w["line"], w["column"]) for w in report["warnings"]], [(4, 7)])
                    self.assertIn(row["target"], report["warnings"][0]["message"])
                else:
                    self.assertNotIn(f"print({row['alias']})", report["output"])
                    self.assertIn(row["target"].rpartition(".")[2], report["output"])
                    self.assertEqual(report["warnings"], [])
        self.assertEqual({"Stage.audio.state", "Stage.audio.switch", "Coop.player_at", "Ai.eqs_query"} - renames.keys(), set())

    def test_closure_timers_are_reported_with_their_position(self):
        body = "Timer.after(30, function() World.add_counter('n', 1) end)"
        report = self.migrate(body)
        self.assertIn(body, report["output"])
        self.assertEqual([(w["line"], w["column"]) for w in report["warnings"]], [(3, 1)])
        self.assertIn("Timer.define", report["warnings"][0]["message"])
        with tempfile.TemporaryDirectory() as work:
            path = Path(work, "timer.luau")
            path.write_text(f"--!strict\n--@sim\n{body}\n", encoding="utf-8")
            run = subprocess.run([sys.executable, "-ISB", str(MIGRATE_CLI), "--source", str(path)],
                                 capture_output=True, text=True, timeout=60)
            self.assertEqual(run.returncode, 0)
            self.assertIn("timer.luau:3:1: warning: Timer.after", run.stderr)

    def test_semantic_equivalence_of_migrated_v4_starters_in_v5_harness(self):
        """Execute BOTH original v4 starters and their migrated v5 outputs inside v5_harness.luau."""
        harness = (TESTS_DIR / "v5_harness.luau").read_text(encoding="utf-8")

        knell_v4 = _strip_header((LUAU_DIR / "knell.luau").read_text(encoding="utf-8"))
        knell_v5 = _strip_header(m7_migrate_v5.migrate_source(
            (LUAU_DIR / "knell.luau").read_text(encoding="utf-8"), filename="knell.luau", binary=self.parser
        )["output"])

        ward_v4 = _strip_header((LUAU_DIR / "ward.luau").read_text(encoding="utf-8"))
        ward_v5 = _strip_header(m7_migrate_v5.migrate_source(
            (LUAU_DIR / "ward.luau").read_text(encoding="utf-8"), filename="ward.luau", binary=self.parser
        )["output"])

        whistle_v4 = _strip_header((LUAU_DIR / "whistle.luau").read_text(encoding="utf-8"))
        whistle_v5 = _strip_header(m7_migrate_v5.migrate_source(
            (LUAU_DIR / "whistle.luau").read_text(encoding="utf-8"), filename="whistle.luau", binary=self.parser
        )["output"])

        witness_v4 = _strip_header((LUAU_DIR / "witness.luau").read_text(encoding="utf-8"))
        witness_v5 = _strip_header(m7_migrate_v5.migrate_source(
            (LUAU_DIR / "witness.luau").read_text(encoding="utf-8"), filename="witness.luau", binary=self.parser
        )["output"])

        parity_script = f"""
-- Parity 1: knell v4 (Tx.run) vs knell v5 (atomic-by-default Rule.on)
local function runKnell(installFn: (any) -> ()): (number, number, number)
    local h = V5.createSimHost()
    installFn(h.env)
    local boss = h.spawnActor(1, V5.vec3(0, 0, 0), 500, "boss")
    h.setFaultOnMove(true)
    h.deliver(h.env.Events.phase, {{ actor = boss, phase = 1, health = 500 }}, true)
    local rbAfterDeny = h.rollbacks()
    local jAfterDeny = #h.journal()
    h.setFaultOnMove(false)
    h.deliver(h.env.Events.phase, {{ actor = boss, phase = 1, health = 500 }}, true)
    return rbAfterDeny, jAfterDeny, #h.journal()
end

local k4a, k4b, k4c = runKnell(function(env)
    local Rule, Events, Tx, Ai, Combat = env.Rule, env.Events, env.Tx, env.Ai, env.Combat
{knell_v4}
end)
local k5a, k5b, k5c = runKnell(function(env)
    local Rule, Events, Tx, Ai, Combat = env.Rule, env.Events, env.Tx, env.Ai, env.Combat
{knell_v5}
end)
assert(k4a == 1 and k4b == 0 and k4c == 2, "knell v4 baseline")
assert(k4a == k5a and k4b == k5b and k4c == k5c, "knell v4/v5 parity mismatch")

-- Parity 2: ward v4 (numeric World.flag) vs ward v5 (World.counter)
local function runWardV4(): number
    local h = V5.createSimHost({{ compatNumericFlags = true }})
    local Rule, Events, World = h.env.Rule, h.env.Events, h.env.World
{ward_v4}
    h.deliver(Events.beat, {{}}, true)
    assert(World.flag("ward_answered") == 0)
    World.set_flag("ward_lit", 1)
    h.deliver(Events.beat, {{}}, true)
    return World.flag("ward_answered")
end
local function runWardV5(): number
    local h = V5.createSimHost()
    local Rule, Events, World = h.env.Rule, h.env.Events, h.env.World
{ward_v5}
    h.deliver(Events.World.beat, {{}}, true)
    assert(World.counter("ward_answered") == 0)
    World.set_counter("ward_lit", 1)
    h.deliver(Events.World.beat, {{}}, true)
    return World.counter("ward_answered")
end
assert(runWardV4() == 1 and runWardV5() == 1, "ward v4/v5 parity mismatch")

-- Parity 3: whistle v4 vs whistle v5
local function runWhistle(isV5: boolean): boolean
    local h = V5.createSimHost()
    local Rule, Events, World = h.env.Rule, h.env.Events, h.env.World
    if isV5 then
{whistle_v5}
    else
{whistle_v4}
    end
    h.deliver(Events.Coop.action_pressed, {{ key = "other" }}, true)
    assert(World.flag("signal_heard") == false)
    h.deliver(Events.Coop.action_pressed, {{ key = "whistle" }}, true)
    return World.flag("signal_heard")
end
assert(runWhistle(false) == true and runWhistle(true) == true, "whistle v4/v5 parity mismatch")

-- Parity 4: witness v4 vs witness v5
local function runWitness(isV5: boolean): boolean
    local h = V5.createSimHost()
    local Save, Rule, Events, Social, World = h.env.Save, h.env.Rule, h.env.Events, h.env.Social, h.env.World
    if isV5 then
{witness_v5}
    else
{witness_v4}
    end
    local a1 = h.spawnActor(1, V5.vec3(0, 0, 0), 100, "npc")
    local c1 = h.bindCitizen(a1, 10)
    local f1 = V5.makeHandle("FactId", 1, 1)
    local f2 = V5.makeHandle("FactId", 2, 1)
    h.grantKnownFact(c1, f1)
    h.deliver(Events.Social.fact_learned, {{ citizen = c1, fact = f1 }}, true)
    assert(World.flag("shared_witness") == false)
    h.deliver(Events.Social.fact_learned, {{ citizen = c1, fact = f2 }}, true)
    return World.flag("shared_witness")
end
assert(runWitness(false) == true and runWitness(true) == true, "witness v4/v5 parity mismatch")

print("v4_v5_parity OK")
"""
        assembled = harness.replace("-- <suite>", parity_script)
        run = subprocess.run([self.runner, "pilot", "v4_v5_parity.luau"], input=assembled,
                             capture_output=True, text=True, timeout=30)
        self.assertEqual(run.returncode, 0, f"parity execution failed:\n{run.stderr}")
        self.assertEqual(run.stdout.strip(), "v4_v5_parity OK")


if __name__ == "__main__":
    unittest.main()
