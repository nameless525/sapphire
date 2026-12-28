"""Exercise the D35 discovery pilot and arithmetic behind its wire contract."""
import re
import struct
import subprocess
import unittest
from pathlib import Path
from unittest.mock import patch

if __package__:
    from . import m7_api
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api


class Discovery(unittest.TestCase):
    def test_event_keys_belong_to_events_not_only_the_producer(self):
        for name in ("quest_started", "dungeon_floor_ready", "field_reaction", "fact_learned",
                     "coop_action_rpc", "coop_action"):
            with self.subTest(name=name):
                row, = m7_api.search("Events." + name, "sim")
                self.assertEqual(row["namespace"], "sapphire.events")
                self.assertFalse(list(m7_api.search("Events." + name, "stage")))

    def test_exact_members_on_shared_domain_bits(self):
        for good, bad in [
            ("Combat.force_move", "Combat.force_mov"),
            ("Stage.ui.bind_target", "Stage.ui..bind_target"),
            ("Timeline.cancel", "Rule.cancel"),
            ("tx:require", "Events.require"),
            ("Ticks.sec", "World.sec"),
            ("t:step_ticks", "t:step"),
            ("Actor.health", "Ai.health"),
            ("Social.knows_fact", "Social.fact_learned"),
            ("Entity.provenance", "Entity.witness_fact_link"),
            ("Politics.filter_top_k", "Politics.filter_top"),
            ("StateMachine.transition", "Timeline.transition"),
        ]:
            with self.subTest(good=good):
                self.assertEqual(len(list(m7_api.search(good))), 1)
                self.assertFalse(list(m7_api.search(bad)))
        self.assertTrue(list(m7_api.search("force_mov", "sim")))

    def test_example_modes_and_domains(self):
        modes = {body.splitlines()[1] for body in m7_api.examples()}
        self.assertTrue({"--@sim", "--@stage", "--@cook", "--@test"} <= modes)
        for source in m7_api.examples():
            mode = source.splitlines()[1][3:]
            calls = re.findall(r"\b[A-Z]\w*(?:\.\w+)+|tx?:\w+", source)
            self.assertTrue(calls)
            for call in calls:
                domain, = m7_api.search(call)
                allowed = {"test", "sim"} if mode == "test" else {mode}
                self.assertIn(domain["mode"], allowed, call)

    def test_an_unrelated_diagnostic_cannot_pass_a_negative_control(self):
        for report in ("bad.luau(7,2): TypeError: unrelated",
                       "bad.luau(8,2): TypeError: expected",
                       "notbad.luau(7,1): TypeError: expected",
                       "bad.luau(7,2): TypeError: unrelated\nbad.luau(9,1): Warning: expected",
                       "bad.luau(7,2): TypeError: expected\nSyntaxError: broken"):
            result = subprocess.CompletedProcess([], 1, "", report)
            with patch.object(m7_api.subprocess, "run", return_value=result), self.assertRaises(ValueError):
                m7_api.typecheck("analyzer", Path("bad.luau"), expected=(7, "expected"))

    def test_multiline_diagnostic_keeps_inferred_value(self):
        report = "bad.luau(7,2): TypeError: Expected this to be\n\tA\nbut got\n\texpected"
        result = subprocess.CompletedProcess([], 1, "", report)
        with patch.object(m7_api.subprocess, "run", return_value=result):
            m7_api.typecheck("analyzer", Path("bad.luau"), expected=(7, "expected"))

    def test_guide_starters_are_complete_visible_blocks(self):
        guide = m7_api.PILOT / "README.md"
        read = Path.read_text
        source = read(guide, encoding="utf-8")
        hud = m7_api.starter("stage")
        block = "```luau\n" + hud + "```"
        self.assertIn(block, source)
        for mutated in (source.replace(hud, hud + "local =\n"),
                        source.replace(block, "<!--\n" + block + "\n-->"),
                        source + "\n" + block):
            def read_fixture(path, **kwargs):
                return mutated if path == guide else read(path, **kwargs)
            with patch.object(Path, "read_text", read_fixture), self.assertRaises(ValueError):
                m7_api.examples()

    def test_hidden_rows_cannot_fill_a_missing_domain(self):
        source = m7_api.D35.read_text(encoding="utf-8")
        row = next(line for line in source.splitlines() if m7_api.DOMAIN.match(line))
        for hidden in ("<!--\n" + row + "\n-->", "```text\n" + row + "\n```"):
            with patch.object(Path, "read_text", return_value=source.replace(row, hidden)), \
                    self.assertRaisesRegex(ValueError, "domain"):
                m7_api.catalog()

    def test_all_probes_must_complete(self):
        result = ("pilot handles\t4353\npilot facts\t32\npilot phases\t195\npilot draws\t122\n"
                  "pilot witnesses\t8\npilot replies\t4\npilot patrols\t2\npilot surge\t16\n"
                  "pilot atomic\t195\npilot signal_quest\t2\npilot signal_hud\t1\npilot consent\t1\t2\npilot receipts\t6\t1\npilot beacons\t3\n"
                  "pilot cook\t1\t1\npilot case\t1\t1\n"
                  "pilot whistle_map\t1\npilot whistle_input\t1\npilot whistle\t2\npilot saddle\t1\n"
                  "pilot ward\t3\t1\npilot ward_order\t10\t7\t1\npilot ward_panel\t1\n")
        m7_api.check_results(result)
        for truncated in ("", result.replace("195", "194"), result.split("pilot draws")[0],
                          result.split("pilot replies")[0], result.replace("witnesses\t8", "witnesses\t7"),
                          result.replace("patrols\t2", "patrols\t1"), result.split("pilot surge")[0],
                          result.replace("surge\t16", "surge\t15"), result.replace("atomic", "phases"),
                          result.replace("atomic\t195", "atomic\t194"), result.split("pilot receipts")[0],
                          result.split("pilot signal_quest")[0], result.replace("signal_hud\t1", "signal_hud\t0"),
                          result.replace("consent\t1\t2", "consent\t1\t1"),
                          result.replace("receipts\t6\t1", "receipts\t6\t0"),
                          result.split("pilot beacons")[0], result.replace("beacons\t3", "beacons\t2"),
                          result.split("pilot cook")[0], result.split("pilot case")[0],
                          result.replace("case\t1\t1", "case\t1\t0"), result.split("pilot whistle")[0],
                          result.replace("whistle\t2", "whistle\t1"), result.split("pilot saddle")[0],
                          result.replace("saddle\t1", "saddle\t0"), result.split("pilot ward")[0],
                          result.replace("ward\t3\t1", "ward\t3\t0"),
                          result.split("pilot ward_order")[0], result.replace("ward_order\t10", "ward_order\t9"),
                          result.split("pilot ward_panel")[0], result.replace("ward_panel\t1", "ward_panel\t0")):
            with self.assertRaises(ValueError):
                m7_api.check_results(truncated)

    def test_knell_requires_the_explicit_outer_check(self):
        original = m7_api.starter("sim")
        for change in ("", "-- if err then return end", "if not err then return end"):
            source = original.replace("if err then return end", change)
            with patch.object(Path, "read_text", return_value=source), \
                    self.assertRaisesRegex(ValueError, "outer Tx.run"):
                m7_api.starter("sim")

    def test_saddle_checks_both_command_results(self):
        original = m7_api.starter("saddle")
        for variable, command in [("mountErr", "Mounts.mount"), ("flagErr", "World.set_flag")]:
            check = f"if {variable} then return end"
            for change in ("", "-- " + check, f"if not {variable} then return end"):
                with self.subTest(variable=variable, change=change), patch.object(
                        Path, "read_text", return_value=original.replace(check, change)), \
                        self.assertRaisesRegex(ValueError, "Saddle must check the result of " + re.escape(command)):
                    m7_api.starter("saddle")

    def test_atomic_knell_uses_the_same_sim_host_without_rewriting(self):
        source = m7_api.atomic_example()
        prefix, suffix = m7_api.author_template("sim")
        self.assertEqual(m7_api.assemble("atomic", author=source),
                         prefix + source.split("\n", 2)[2].rstrip() + suffix)
        for bad in (m7_api.starter("sim"), source.replace("--@sim", "--@stage"),
                    source.replace(":atomic()", ":atomic():atomic()")):
            with patch.object(Path, "read_text", return_value=bad), \
                    self.assertRaisesRegex(ValueError, "atomic Knell"):
                m7_api.atomic_example()

    def test_starter_host_methods_are_read_only(self):
        # Include every exposed scheduling state and the explicit Tx.run.
        for name, methods in {
                "sim": "check where cooldown priority priority confirmed_only confirmed_only confirmed_only "
                       "atomic atomic atomic atomic run run run run run when run set_brain force_move",
                "quest": "where atomic atomic run run run when define is start transition",
                "surge": "where atomic atomic run run run when filter_hostile filter_alive each "
                         "state fork int actors_near damage apply_gauge",
                "stage": "bind_target",
                "witness": "run state when knows_fact set_flag",
                "saddle": "when run mount mount_state set_flag",
                "ward": "when run flag set_flag",
                "ward_order": "when where atomic run flag set_flag by_role is_alive force_move",
                "ward_panel": "bind_panel",
        }.items():
            with self.subTest(name=name):
                prefix, _ = m7_api.author_template(name)
                self.assertCountEqual(re.findall(r"\bread (\w+): (?:(?:<T>)?\(|Subscribe\b)", prefix), methods.split())

    def test_runtime_rejections_need_the_correct_assertion(self):
        hud = "runtime-stage.luau:17: unexpected HUD key hp_foo\n"
        witness = "runtime-witness.luau:99: witness advanced after command rejection\n"
        fixtures = {name: m7_api.starter(name) for name in m7_api.STARTERS}
        patrol = "runtime-quest.luau:117: alternate route released patrol\n"
        surge = ["runtime-surge.luau:17: surge " + reason + "\n" for reason in
                 ("requires atomic scope", "hit limit changed", "RNG outside action")]
        beacon = ["runtime-beacon.luau:17: " + reason + "\n" for reason in
                  ("shortcut before discovery", "unexpected watch count", "stale quest advance", "missing fallback advance")]
        line = next(i for i, text in enumerate(m7_api.assemble("sim").splitlines(), 1) if "ev.health > 0" in text)
        clock = f"runtime-sim.luau:{line}: attempt to index nil with 'time'\n"
        random = f"runtime-sim.luau:{line}: attempt to call a nil value\n"

        def run(code, error):
            return subprocess.CompletedProcess([], code, "", error)

        receipts = ["runtime-receipts.luau:17: " + reason + "\n" for reason in
                    ("duplicate HUD binding", "invalid foley descriptor", "unexpected prompt key decision",
                     "invalid mandate subject", "prompt denial was fatal")]
        signal = [f"runtime-{name}.luau:17: {reason}\n" for name, reason in (
            ("signal_quest", "invalid signal count"), ("signal_quest", "unknown signal action"),
            ("signal_quest", "unexpected signal field advance"),
            ("signal_hud", "unexpected objective binding field callback"),
            ("signal_hud", "unexpected objective binding argument"))]
        consent = [f"runtime-consent.luau:17: {reason}\n" for reason in
                   ("invalid consent prompt kind", "unexpected consent prompt argument",
                    "duplicate consent prompt binding", "missing consent prompt binding")]
        offline = [f"runtime-{key}.luau:17: {reason}\n"
                   for key, _, _, reason in m7_api.m7_cook_pilot.RUNTIME_CONTROLS]
        self.assertEqual(len(offline), 12)
        registrations = "runtime-quest.luau:17: missing patrol registration\n"
        whistle = [f"runtime-{name}.luau:17: {reason}\n" for name, reason in (
            ("whistle_map", "unexpected input map field owner"), ("whistle_map", "duplicate input map"),
            ("whistle_input", "unexpected action route field slot"), ("whistle_input", "duplicate action binding"),
            ("whistle", "unrelated action reached handler"), ("whistle", "whistle denial was fatal"),
            ("whistle", "invalid action command"), ("whistle", "invalid action subscription"))]
        saddle = [f"runtime-saddle.luau:17: {reason}\n" for reason in (
            "invalid saddle subscription", "invalid saddle request", "fatal mount refusal",
            "flag outside saddle result", "stale saddle result", "fatal flag refusal")]
        ward = [f"runtime-ward.luau:17: {reason}\n" for reason in (
            "unexpected ward write count", "unexpected ward write count", "invalid signed flag value",
            "invalid signed flag value", "fatal ward refusal")]
        order = [f"runtime-ward_order.luau:17: {reason}\n" for reason in (
            "unexpected ward predicate", "unexpected ward predicate", "invalid ward actor",
            "order for defeated guard", "answer without ward order", "missing ward answer",
            "invalid signed ward answer", "unexpected ward answer")]
        panel = [f"runtime-ward_panel.luau:17: {reason}\n" for reason in (
            "unexpected ward visibility", "invalid signed panel value", "invalid signed panel value",
            "unexpected ward condition field eq", "unexpected ward panel field draw",
            "unexpected ward panel argument", "duplicate ward panel")]
        expected = [run(1, message) for message in
                    (*whistle, *saddle, *ward, *order, *panel, hud, witness, patrol, *surge, *beacon,
                     registrations, *receipts, *signal, *consent, *offline, clock, random)]
        with patch.object(Path, "write_text"), patch.object(m7_api.subprocess, "run", side_effect=expected) as calls:
            m7_api.runtime_controls(["runner"], Path("."), fixtures)
            self.assertEqual(calls.call_count, len(expected))
        wrong_site = run(1, random.replace(f":{line}:", f":{line + 1}:"))
        with patch.object(Path, "write_text"), patch.object(m7_api.subprocess, "run",
                side_effect=expected[:-1] + [wrong_site]), self.assertRaisesRegex(ValueError, "runtime-sim"):
            m7_api.runtime_controls(["runner"], Path("."), fixtures)
        for result in (run(0, whistle[0]), run(1, witness), run(1, "unrelated error\n" + whistle[0]), run(1, "")):
            with patch.object(Path, "write_text"), patch.object(
                    m7_api.subprocess, "run", return_value=result), self.assertRaises(ValueError):
                m7_api.runtime_controls(["runner"], Path("."), fixtures)

    def test_quest_fixture_uses_one_visible_sim_example(self):
        quest = m7_api.quest_example(m7_api.examples())
        self.assertIn(quest.split("\n", 2)[2].rstrip(), m7_api.assemble("quest", author=quest))
        for bad in ([], [quest, quest], [quest.replace("--@sim", "--@stage")]):
            with self.assertRaisesRegex(ValueError, "patrol example"):
                m7_api.quest_example(bad)

    def test_surge_fixture_uses_one_visible_sim_example(self):
        surge = m7_api.surge_example(m7_api.examples())
        self.assertIn(surge.split("\n", 2)[2].rstrip(), m7_api.assemble("surge", author=surge))
        for bad in ([], [surge, surge], [surge.replace("--@sim", "--@stage")]):
            with self.assertRaisesRegex(ValueError, "surge example"):
                m7_api.surge_example(bad)

    def test_scene_preserves_both_explicit_event_types(self):
        design = m7_api.m7.design_path("m7-d2-multi-actor-scenes.md")
        source = m7_api.scene_example(m7_api.luau_blocks(design))
        for payload in ("StageSequenceReady", "StageSceneAck"):
            for change in ("", ": any"):
                with self.assertRaisesRegex(ValueError, payload):
                    m7_api.scene_example([source.replace(": " + payload, change)])


class Wire(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.spec = m7_api.D35.read_text(encoding="utf-8")

    def test_combat_masks_use_the_same_actor_and_argument_order(self):
        design = m7_api.m7.design_path("m7-d36-action-combat-battalions-dungeons.md")
        source = design.read_text(encoding="utf-8")
        row, = m7_api.search("Combat", "sim")
        for name in ("set_iframes", "cleanse_status"):
            pattern = name + r"\(([\w, ]+)\)"
            args, = re.findall(pattern, row["description"])
            self.assertEqual(args.split(",")[0], "actor")
            self.assertEqual({args}, set(re.findall(r"Combat\." + pattern, source)))

    def test_reconstruct_handles_at_generation_and_slot_boundaries(self):
        kinds = {name: int(code) for code, name in re.findall(r"`(\d+)=([A-Z]\w+)`", self.spec)}
        self.assertEqual(len(kinds), 63)
        self.assertEqual(set(kinds.values()), set(range(1, 33)) | set(range(128, 140)) | set(range(192, 211)))
        # v5.2 MeshBatchHandle (kind=140) is strictly Handle64-only (LUTAG 4) and excluded from the frozen 63-kind 0x433 table.
        self.assertNotIn(140, kinds.values())
        self.assertNotIn("MeshBatchHandle", kinds)
        idl_tags = {t["tag"]: t for t in m7_api.load_idl()["handle_tags"]}
        for stage_handle in ("DecalHandle", "LightHandle", "MaterialInstHandle", "MeshBatchHandle"):
            self.assertIn(stage_handle, idl_tags[4]["aliases"])
        self.assertIn("`MeshBatchHandle` (`140`, strictly outside the frozen legacy `63`-kind `v4.0` `0x433` table", self.spec)
        bases = [int(x) for x in re.findall(r"(\d{16}) \+ buffer\.readu", self.spec)]
        self.assertEqual(len(bases), 3)
        for name, base in zip(("Actor", "CitizenId"), bases[:2]):
            for generation in ((0, 1, 4095) if name == "Actor" else (0,)):
                for slot in (1, 0x80000000, 0xfffffffe):
                    wire = (0x433 << 52) | (kinds[name] << 44) | (generation << 32) | slot
                    value = float(base) + ((wire >> 32) & 4095) * 4294967296 + slot
                    self.assertEqual(struct.pack("<d", value), struct.pack("<Q", wire))
                    self.assertNotEqual(int(value), wire)

        kind = kinds["FactId"]
        self.assertEqual(kind, 203)
        base = bases[2]
        for gen in (1, 65535, 65536, 524287, 524288, 524289, 2**30, 2**31 - 1):
            for slot in (0, 4095, 4096, 8191):
                wire = (0x433 << 52) | (kind << 44) | (gen << 13) | slot
                low, high = struct.unpack("<II", struct.pack("<Q", wire))
                value = float(base) + (high & 4095) * 2**32 + low
                self.assertEqual(struct.pack("<d", value), struct.pack("<Q", wire))
                self.assertNotEqual(int(value), wire)
                if gen == 524288 and slot == 0:
                    self.assertEqual(low, 0)
                    self.assertIn(f"0x{wire:016_X}", self.spec)

    def test_masks_derive_from_runtime_eligibility(self):
        rows = m7_api.catalog()
        active = [sum(1 << r["bit"] for r in rows if r["mode"] == mode) for mode in ("sim", "stage")]
        for mask in active:
            self.assertIn(f"0x{mask >> 16:04X}_{mask & 65535:04X}", self.spec)
        forbidden = re.search(r"forbidden mask `([^`]+)`", self.spec)[1]
        denied = 0
        for bits, shift in re.findall(r"(0x[\da-fA-F]+|\d+)u64<<(\d+)", forbidden):
            denied |= int(bits, 0) << int(shift)
        allowed = active[0] | active[1] << 32 | 63 << 56
        self.assertEqual(denied, 2**64 - 1 - allowed)

    def test_time_volume_two_records_with_out_of_line_wide_mask(self):
        record = struct.Struct("<BBH20s")
        self.assertEqual(record.size, 24)
        kind = 2
        caster = (0x433 << 52) | (kind << 44) | 1
        params = struct.pack("<Q5h3H", caster, -32768, 32767, 1, -1, 0, 65535, 512, 65535)
        offset = int(re.search(r"At payload offset (\d+)", self.spec)[1])
        self.assertEqual(len(params), offset)
        wide = struct.pack("<4Q", 0, 0, 0, 1 << 63)
        self.assertGreater(len(params + wide), 40)
        for mask in (struct.pack("<Q", 1 << 63), struct.pack("<I", 4)):
            payload = params + mask
            pair = record.pack(1, 1, 42, payload[:20]) + record.pack(2, 0, 42, payload[20:])
            self.assertEqual(len(pair), 48)
            restored = b"".join(fields[3] for fields in record.iter_unpack(pair))
            self.assertEqual(restored, payload.ljust(40, b"\0"))

    def test_kv_raw_frame_fits_only_with_explicit_proof_space(self):
        match = re.search(r"([\d,]+) B. resident .ScriptKvStore", self.spec)
        size = int(match[1].replace(",", ""))
        header = struct.calcsize("<4s4H IQQ32s")
        frame = struct.calcsize("<4I") + ((size + 511) // 512) * (struct.calcsize("<IH") + 512)
        outboard = 64 * ((frame - 1) // 65536)
        self.assertEqual(outboard, 64)
        self.assertIn(f"{header + frame:,} B", self.spec)
        self.assertIn(f"{header + frame + outboard:,} B", self.spec)


if __name__ == "__main__":
    unittest.main()
