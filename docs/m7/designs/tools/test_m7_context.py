"""Check the context packs as consumed, including exact stdout bytes and source locations."""
from contextlib import redirect_stderr, redirect_stdout
from hashlib import sha256
from io import StringIO
import json
from pathlib import Path
import re
import subprocess
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_api as api, m7_context as context
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api as api
    import m7_context as context


class ContextPacks(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.outputs = context.packs()
        cls.text = {name: data.decode("utf-8") for name, data in cls.outputs.items()}
        cls.domains, cls.members = api.inventory()

    def test_v5_packs_state_the_current_version_and_every_ai_pack(self):
        for name in ("v5-api", "v5-sim", "v5-stage"):
            text = self.outputs[name].decode("utf-8")
            self.assertIn(f"v{api.API_VERSION} ", text.split("\n\n")[2], name)
            self.assertNotRegex(text, r"## Strict v(?!%s )" % re.escape(api.API_VERSION))
        listed = self.outputs["v5-api"].decode("utf-8")
        for name in api.ai_packs():
            self.assertIn(f"`{name}`", listed)
        self.assertIn("v4/v5", context.LIMITS)

    def test_index_hashes_exact_cli_output_including_metadata_and_final_lf(self):
        command = [sys.executable, "-ISB", context.__file__]
        index = json.loads(subprocess.check_output([*command, "--json"]))
        self.assertEqual(set(index), {"contract", "migration", "diagnostics", "sim-domains",
                                      "stage-domains", "sim", "stage", "v5-api", "v5-sim", "v5-stage"})
        summary = subprocess.check_output(command).decode("utf-8")
        for name, row in index.items():
            with self.subTest(name=name):
                data = subprocess.check_output([*command, name])
                self.assertEqual(data, self.outputs[name])
                self.assertIn(context.LIMITS.encode(), data[:180])
                self.assertIn(row["purpose"], summary)
                self.assertIn(row["purpose"], data.decode())
                self.assertTrue(data.endswith(b"\n"))
                self.assertLess(len(data), context.CAP)
                self.assertEqual(row["bytes"], len(data))
                self.assertEqual(row["sha256"], sha256(data).hexdigest())

    def test_bundles_round_trip_all_outputs_and_index_fields_in_order(self):
        command = [sys.executable, "-ISB", context.__file__]
        for kind, outputs, flags in [("packs", self.outputs, []), ("edits", context.packs(edits=True), ["--json"])]:
            with self.subTest(kind=kind):
                rows = json.loads(subprocess.check_output([*command, *flags, "--bundle", kind]))
                self.assertEqual(list(rows), list(outputs))
                for name, row in rows.items():
                    data = row.pop("text").encode("utf-8")
                    self.assertEqual(data, outputs[name])
                    self.assertEqual(row["bytes"], len(data))
                    self.assertEqual(row["sha256"], sha256(data).hexdigest())
                self.assertEqual(rows, context.manifest(outputs, edits=kind == "edits"))

    def test_bundle_selection_preserves_full_rows_and_publication_order(self):
        for kind, flags, selection in (
                ("packs", [], ["stage", "contract", "sim-domains"]),
                ("edits", [], ["signal_hud", "whistle_input", "signal_quest", "whistle_map"]),
                ("edits", ["--scope"], ["ward_panel", "ward_order"])):
            with self.subTest(kind=kind, names=selection):
                command = [sys.executable, "-ISB", context.__file__, "--bundle", kind, *flags]
                full = json.loads(subprocess.check_output(command))
                expected = {name: row for name, row in full.items() if name in selection}
                selected = subprocess.check_output([*command, "--only", *selection, "--json"])
                self.assertEqual(selected, (json.dumps(expected, indent=2, ensure_ascii=False) + "\n").encode())
                self.assertEqual(len(expected), len(selection))
                self.assertEqual(selected, subprocess.check_output([*command, "--only", *reversed(selection)]))

    def test_bundle_names_fail_before_loading_documents(self):
        with patch.object(api, "inventory", side_effect=AssertionError):
            for args, reason in (
                    (["--only", "stage"], "requires --bundle"),
                    (["--bundle", "edits", "--only"], "expected at least one"),
                    (["--bundle", "edits", "--only", "whistle", "whistle"], "duplicate"),
                    (["--bundle", "packs", "--only", "sim", "--only", "stage"], "exactly one --only"),
                    (["--bundle", "edits", "--only", "sim", "Sim"], "unknown"),
                    (["--bundle", "packs", "--only", "ward_order"], "unknown"),
                    (["--bundle", "edits", "--only", "migration"], "unknown")):
                out, err = StringIO(), StringIO()
                with self.subTest(args=args), redirect_stdout(out), redirect_stderr(err):
                    with self.assertRaises(SystemExit) as failure:
                        context.main(args)
                    self.assertEqual((failure.exception.code, out.getvalue()), (2, ""))
                    self.assertIn(reason, err.getvalue())

    def test_every_nonlegacy_domain_and_canonical_member_exactly_once(self):
        seen = []
        for bank, count in (("sim", 31), ("stage", 24)):
            text = self.text[bank + "-domains"]
            rows = re.findall(r"^ *(\d+) (\S+) (\w+) L(\d+)\n([^\n]+)", text, re.M)
            self.assertEqual(len(rows), count)
            for bit, namespace, mode, line, names in rows:
                owner, = (r for r in self.domains if r["namespace"] == namespace)
                self.assertEqual((bank, int(bit), mode), (owner["bank"], owner["bit"], owner["mode"]))
                self.assertTrue(owner["source"].endswith("#L" + line))
                self.assertNotEqual(mode, "legacy")
                expected = {r["canonical_member"] for r in self.members.values()
                            if r["namespace"] == namespace and "migration_target" not in r}
                self.assertEqual(names.split(), sorted(expected))
                seen.extend(names.split())
        self.assertCountEqual(seen, {r["canonical_member"] for r in self.members.values()
                                     if "migration_target" not in r})
        self.assertIn("Save.kv_get requires DesktopAAA.", self.text["sim-domains"])
        self.assertIn("Save.kv_set requires DesktopAAA. It also requires complete inputs.", self.text["sim-domains"])

    def test_runtime_fences_match_only_the_selected_starters(self):
        for mode, count in (("sim", 10), ("stage", 7)):
            text = self.text[mode]
            blocks = []
            api.check_links.prose_lines(text, code_blocks=blocks)
            scripts = [source for lang, source in blocks if lang == "luau"]
            starters = list(api.list_starters(mode))
            self.assertEqual(len(scripts), count)
            self.assertEqual(scripts, [api.starter(r["name"]) for r in starters])
            direct = {site["member"] for source in scripts for site in api.literal_sites(source)}
            self.assertIn(f"{len(direct)} distinct names directly", text)
            probe = api.m7.D / "tools" / "luau_types" / f"{mode}.d.luau"
            self.assertEqual([body for lang, body in blocks if lang == "text"],
                             [probe.read_text(encoding="utf-8")])
            for row, script in zip(starters, scripts):
                section = text.split(f"## {row['name']} — ", 1)[1].split("\n## ", 1)[0]
                source = (api.m7.D.parent / row["source"]).read_text(encoding="utf-8")
                line = source.count("\n", 0, source.index(script)) + 1
                self.assertIn(f"{row['source']}#L{line}", section)
                self.assertIn("namespace_mask " + row["namespace_mask"], section)
                fixture = api.PILOT / "tests" / (api.STARTERS[row["name"]].wrapper + ".luau")
                self.assertTrue(fixture.is_file())
                self.assertIn(str(fixture.relative_to(api.m7.D.parent)), section)
                if mode == "stage":
                    self.assertIn("stage_event_mask " + row["stage_event_mask"], section)

    def test_checked_call_rows_follow_their_runtime_mode(self):
        source = api.D35.read_text(encoding="utf-8").splitlines()
        checked = [row for row in api.canonical_members(self.members) if "signature" in row]
        self.assertEqual(len(checked), 11)
        for row in checked:
            line, = (line for line in source if line.startswith(f"| `{row['signature']}` |"))
            self.assertEqual(self.text[row["mode"]].count(line), 1)
            other = "stage" if row["mode"] == "sim" else "sim"
            self.assertNotIn(line, self.text[other])

    def test_signal_producers_and_subscription_bits(self):
        events = {r["event"]: r for r in self.members.values()
                  if "event" in r and "migration_target" not in r}
        sim = self.text["sim"].split("## Rule.when signals by producer", 1)[1]
        self.assertEqual(sim.count("(bit "), 131)
        self.assertCountEqual(re.findall(r"Events\.\w+", sim),
                              [name for name, r in events.items() if r["mode"] == "sim"])
        for name, row in events.items():
            bit = row["subscription_bit"]
            owner = row["producer"]["namespace"]
            if row["mode"] == "sim":
                line = sim.split(f"\n{owner}\n", 1)[1].splitlines()[0]
                term = name if bit is None else f"{name} (bit {bit})"
                self.assertIn(term + " ", line + " ")
            else:
                self.assertIn(f"| `{row['registration']}` | `{bit}` | `{owner}` |", self.text["stage"])

    def test_offline_examples_and_planned_diagnostics_remain_labeled(self):
        self.assertIn("### 2.1 Authoring contract", self.text["contract"])
        for term in ("SignedFlagValue", "#typed-flags", "#world-slow-motion"):
            self.assertIn(term, self.text["contract"])
        for note in ("HookEnding::Faulted", "signed", "1,000, 500, 500, 1,000"):
            self.assertIn(note, self.text["migration"])
        migration = self.text["migration"].split("## Offline examples outside the runtime starters")[1]
        self.assertEqual(re.findall(r"^--@(\w+)", migration, re.M), ["cook", "test"])
        pilot, sdk = self.text["diagnostics"].split("## Planned SDK diagnostics beyond the pilot")
        self.assertIn("--check-example sim", pilot)
        for i in range(1, 16):
            self.assertEqual(sdk.count(f"| `SAP{i:03}` |"), 1)
        stage = self.text["stage-domains"]
        self.assertIn("### Local haptics", stage)
        self.assertIn("Stage.events.frame_ui(function", stage)
        self.assertIn('Stage.input.send_coop_action("rally", "here")', stage)
        for row in self.members.values():
            if "declaration" in row:
                self.assertIn(row["declaration"], stage)

    def test_every_starter_has_one_complete_example_in_its_primary_pack(self):
        for pack, modes in [("sim", ("sim",)), ("stage", ("stage",)), ("migration", ("cook", "test"))]:
            blocks = []
            api.check_links.prose_lines(self.text[pack], code_blocks=blocks)
            scripts = [source for lang, source in blocks if lang == "luau"]
            expected = [api.starter(name) for name, spec in api.STARTERS.items() if spec.mode in modes]
            if pack == "migration":
                expected.append(api.starter("sim"))  # The M6 port.
            self.assertCountEqual(scripts, expected)

    def test_byte_boundary_never_truncates_multibyte_text(self):
        room = context.CAP - 1 - len(context.bounded("sim", [""]))
        self.assertEqual(len(context.bounded("sim", ["x" * room])), context.CAP - 1)
        for suffix in ("xx", "é", "🪴"):
            with self.assertRaisesRegex(ValueError, "UTF-8 bytes"):
                context.bounded("sim", ["x" * (room - 1) + suffix])

    def test_rejects_empty_reversed_ambiguous_or_hidden_sections(self):
        for source in ("# A\n# B", "# B\nbody\n# A", "# A\nbody\n# B\n# B",
                       "```\n# A\n```\nbody\n# B", "<!--\n# A\n-->\nbody\n# B"):
            with self.subTest(source=source), self.assertRaises(ValueError):
                context.Document(api.D35, source).section("# A", "# B")

    def test_rejects_wrong_modes_missing_canonical_names_and_binary_data(self):
        source = "# A\n```luau\n--!strict\n--@test\n```\n# B"
        with self.assertRaisesRegex(ValueError, "count or mode"):
            context.Document(api.D35, source).section("# A", "# B", ("sim",))
        with self.assertRaisesRegex(ValueError, "canonical entry"):
            list(context.canonical_members({"sapphire.world.tick": self.members["world.tick"]}))
        with self.assertRaisesRegex(ValueError, "NUL"):
            context.bounded("sim", ["binary\0"])

    def test_invalid_cli_and_damaged_inputs_never_emit_partial_output(self):
        def refused(*args):
            out, err = StringIO(), StringIO()
            with redirect_stdout(out), redirect_stderr(err), self.assertRaises(SystemExit) as exit:
                context.main(args)
            self.assertEqual((exit.exception.code, out.getvalue()), (2, ""))
            self.assertIn("error", err.getvalue())
            self.assertNotIn("Traceback", err.getvalue())

        for args in (("unknown",), ("sim", "--json"), ("--js",), ("sim", "stage"),
                     ("--edit", "bad"), ("--edit", "case", "--edit", "sim"), ("--edit", "sim", "--json"),
                     ("--edits", "stage"), ("--edits", "--edit", "case"),
                     ("--bundle", "unknown"), ("--bundle", "packs", "--bundle", "edits"),
                     ("--bundle", "packs", "--edits"), ("--bundle", "edits", "--edit", "stage"),
                     ("--bundle", "packs", "sim"), ("--scope",), ("--scope", "sim"),
                     ("--scope", "--bundle", "packs"), ("--scope", "--scope", "--edits"),
                     ("--sc", "--edit", "case"), ("--scope", "--json"),
                     ("--scope", "--edit", "stage", "--json")):
            refused(*args)
        with patch.object(context, "CAP", 15_000):
            self.assertLess(len(self.text["stage"].encode("utf-8")), context.CAP)
            self.assertGreaterEqual(len(self.text["sim-domains"].encode("utf-8")), context.CAP)
            refused("stage")  # This pack fits. The inventory as a whole does not.
            refused("--bundle", "packs")
            refused("--bundle", "packs", "--only", "stage")
        with patch.object(context, "CAP", 2_000):
            refused("--edit", "stage")  # Stage fits, but another view would overflow.
            refused("--bundle", "edits", "--json")
            refused("--bundle", "edits", "--only", "stage")
        with patch.object(context, "CAP", 4_000):
            refused("--scope", "--bundle", "edits")
            refused("--scope", "--mode", "stage", "--using", "Stage.ui.bind_target")
        with patch.object(Path, "read_bytes", return_value=b""):
            refused("--bundle", "edits")
            refused("--bundle", "packs", "--json")
        with patch.object(Path, "read_text", side_effect=OSError("unreadable input")):
            refused("--json")
        with patch.object(Path, "read_text", return_value="unrelated document"):
            refused()


class StarterViews(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.views = context.packs(edits=True)
        cls.index = api.inventory()

    def test_scoped_edits_append_exact_fixture_prefix_as_text_in_all_modes(self):
        command = [sys.executable, "-ISB", context.__file__, "--scope"]
        index = json.loads(subprocess.check_output([*command, "--edits"]))
        rows = json.loads(subprocess.check_output([*command, "--bundle", "edits", "--json"]))
        self.assertEqual(set(rows), set(api.STARTERS))
        self.assertEqual(list(index), list(rows))
        for name, row in rows.items():
            with self.subTest(starter=name):
                text = row.pop("text")
                data = text.encode()
                self.assertEqual(index[name], row)
                self.assertEqual((row["bytes"], row["sha256"]), (len(data), sha256(data).hexdigest()))
                self.assertLess(len(data), context.CAP)
                self.assertTrue(data.startswith(self.views[name] + b"\n## Offline fixture scope\n"))
                path = api.PILOT / "tests" / (api.STARTERS[name].wrapper + ".luau")
                prefix = path.read_text(encoding="utf-8").split("    -- <author>")[0]
                self.assertIn(f"{path.name}#L1 through line {len(prefix.splitlines())}", text)
                self.assertIn("no SDK ABI", text)
                blocks = []
                api.check_links.prose_lines(text, code_blocks=blocks)
                self.assertEqual(blocks[-1], ("text", prefix))
                self.assertEqual([code for lang, code in blocks if lang == "luau"], [api.starter(name)])
        data = subprocess.check_output([*command, "--edit", "whistle"])
        self.assertIn(b"player_actor: (PlayerSlotId) -> Actor?", data)
        result = json.loads(subprocess.check_output(
            [*command, "--using", "Events.action_pressed", "--mode", "sim", "--json"]))
        self.assertEqual(result["edits"]["whistle"]["text"].encode(), data)
        # Merely appearing in the fixture does not add a direct use or grant.
        self.assertEqual(context.StarterUses(scope=True).find("sim", ["Coop.player_actor"])["status"],
                         "no_direct_use")

    def test_scope_rejects_a_moved_marker_hidden_header_or_embedded_fence(self):
        with self.assertRaisesRegex(ValueError, "requires starter edits"):
            context.packs(scope=True)
        original = api.author_template
        prefix, suffix = original("scene")
        for changed in [prefix + "    print()\n", prefix.replace("local function", "-- local function"),
                        prefix.replace("Stage: StageApi)", "Stage: StageApi"),
                        prefix.replace("local function", "-- ```\nlocal function")]:
            def template(name):
                return (changed, suffix) if name == "scene" else original(name)

            out, err = StringIO(), StringIO()
            with patch.object(api, "author_template", side_effect=template), redirect_stdout(out), \
                    redirect_stderr(err), self.assertRaises(SystemExit) as stop:
                context.main(["--scope", "--edit", "sim"])
            self.assertEqual((stop.exception.code, out.getvalue()), (2, ""))
            self.assertIn("scene", err.getvalue())

    def test_scope_requires_live_module_and_read_spellings_and_refreshes_per_bundle(self):
        read = Path.read_text
        pilot = api.PILOT / "tests"
        path = pilot / "ward.luau"
        original = read(path)
        replacement = original.replace("read flag:", "read flog:")
        self.assertNotEqual(replacement, original)
        self.assertEqual(len(replacement), len(original))
        with patch.object(api, "author_template", wraps=api.author_template) as template, \
                patch.object(api, "estimate_grants", wraps=api.estimate_grants) as estimates:
            views = context.packs(edits=True, scope=True)
            self.assertEqual(template.call_count, len({s.wrapper for s in api.STARTERS.values()}))
            self.assertEqual(estimates.call_count, len(api.RUNTIME_STARTERS))
        self.assertEqual(views["sim"].split(b"## Offline fixture scope")[1],
                         views["atomic"].split(b"## Offline fixture scope")[1])
        for source, missing in (
            (replacement, "World.flag"),
            (read(pilot / "whistle.luau"), "Events.beat"),
            (original.replace("World: WorldApi", "Other: WorldApi") + "-- World: WorldApi\n", "parameter World"),
            (replacement.replace("type Beat", '-- read flag: () -> ()\ntype Beat'), "World.flag"),
        ):
            def changed(target, **kwargs):
                return source if target == path else read(target, **kwargs)

            with self.subTest(missing=missing), patch.object(Path, "read_text", changed):
                with self.assertRaisesRegex(ValueError, f"Fixture scope for ward .*{re.escape(missing)}"):
                    context.StarterUses(scope=True)
        self.assertEqual(views, context.packs(edits=True, scope=True))

    def test_cli_digest_and_single_fence_match_the_export(self):
        command = [sys.executable, "-ISB", context.__file__]
        index = json.loads(subprocess.check_output([*command, "--edits"]))
        self.assertEqual(index, context.manifest(self.views, edits=True))
        self.assertEqual(set(index), set(api.STARTERS))
        self.assertEqual(len(index), 21)
        for name, row in index.items():
            with self.subTest(name=name):
                data = subprocess.check_output([*command, "--edit", name])
                self.assertEqual(data, self.views[name])
                self.assertLess(len(data), context.CAP)
                self.assertEqual(row["bytes"], len(data))
                self.assertEqual(row["sha256"], sha256(data).hexdigest())
                self.assertTrue(data.endswith(b"\n"))
                self.assertIn(context.LIMITS.encode(), data[:180])
                self.assertIn(row["purpose"], data.decode())
                self.assertEqual(row["mode"], api.STARTERS[name].mode)
                blocks = []
                api.check_links.prose_lines(data.decode(), code_blocks=blocks)
                self.assertEqual([source for lang, source in blocks if lang == "luau"], [api.starter(name)])
                commands, *linked = [source for lang, source in blocks if lang == "sh"]
                checker = "m7_needs" if name in api.RUNTIME_STARTERS else "m7_api"
                self.assertIn(f"--starter {name} > my-{name}.luau", commands)
                self.assertIn(f"{checker}.py --check-example {name} --source my-{name}.luau", commands)
                expected = [f"python3 -ISB designs/tools/{script} --check DIR "
                            "--analyzer /path/to/luau-analyze --json\n"
                            for script, members in (("m7_signal.py", context.m7_signal.MODULES),
                                                    ("m7_ward.py", context.m7_ward.MODULES)) if name in members]
                self.assertEqual(linked, expected)

    def test_exact_members_sites_masks_and_prerequisites_as_delivered(self):
        names, count = set(), 0
        for row in api.list_starters():
            name = row["name"]
            text = self.views[name].decode()
            table = text.split("```text\n")[1].split("\n```")[0].splitlines()
            rows = [line.split("  ") for line in table]
            self.assertEqual([r[0] for r in rows], row["members"])
            sites = list(api.literal_sites(api.starter(name)))
            for member, namespace, line, positions in rows:
                term = self.index[1][member.casefold()]
                self.assertEqual((namespace, line), (term["namespace"], term["source"].split("#")[-1]))
                self.assertEqual(positions.split(", "), [f"{s['line']}:{s['column']}" for s in sites
                                                          if s["member"] == member])
                names.add(member)
                count += len(positions.split(", "))
                for field in ("signature", "prerequisite", "requires_handler"):
                    if field in term:
                        self.assertIn(term[field], text.split("\n```")[-1])
            if name in api.RUNTIME_STARTERS:
                self.assertIn("namespace_mask " + row["namespace_mask"], text)
                if row["mode"] == "stage":
                    self.assertIn("stage_event_mask " + row["stage_event_mask"], text)
                report = api.estimate_grants(row["members"], row["mode"], index=self.index)
                self.assertEqual([s for s in text.splitlines() if s.startswith("- ")],
                                 [f"- {g['namespace']} (bit {g['bit']}) for {', '.join(g['members'])}"
                                  for g in report["grants"]])
                for sub in report["subscriptions"]:
                    bit = sub["subscription_bit"]
                    label = "unassigned" if bit is None else str(bit)
                    self.assertIn(f"from {sub['producer']['namespace']} · subscription bit {label}", text)
            else:
                self.assertNotIn("namespace_mask", text)
                self.assertNotIn("stage_event_mask", text)
                self.assertIn("No runtime grants.", text)
        self.assertEqual((len(names), count), (82, 144))

    def test_saddle_requires_a_literal_listener(self):
        view = self.views["saddle"].decode()
        self.assertIn("Mounts.mount(rider, mount, seat, key)", view)
        self.assertIn('Rule.when(Events.mount_result, {key = "take_saddle"})', view)
        self.assertIn(api.registration_hint({"event": "Events.mount_result"}), view)
        self.assertNotIn("Rule.when(Events.mount_result)", view)

    def test_project_links_follow_keys_and_preserve_separate_modes(self):
        for name in ("stage", "receipts"):
            self.assertIn(b"Stage.define.ui for hud_target in --starter cook", self.views[name])
        self.assertIn(b"Stage.define.ui for watch_progress in --starter signal_quest", self.views["signal_hud"])
        self.assertIn(b"Define.quest for signal_watch.answer in --starter signal_quest", self.views["signal_hud"])
        for name in ("whistle_input", "signal_quest"):
            self.assertIn(b"Stage.define.input_map for whistle in --starter whistle_map", self.views[name])
        for name, data in self.views.items():
            for project in (context.m7_harbor, context.m7_signal, context.m7_ward):
                script = Path(project.__file__).name.encode()
                self.assertEqual(script in data, name in project.MODULES)
                if name in project.MODULES:
                    self.assertIn(script + b"` runs the published demo and ignores local edits", data)

    def test_linked_edits_keep_the_project_filenames_and_strict_success_criteria(self):
        self.assertEqual(context.m7_ward.MODULES, ("ward_order", "ward_panel"))
        for name in (*context.m7_signal.MODULES, *context.m7_ward.MODULES):
            with self.subTest(name=name):
                text = self.views[name].decode()
                self.assertIn("single-starter check uses the original keys", text)
                self.assertIn(f"`my-{name}.luau`, save it as `DIR/{name}.luau`", text)
                project = context.m7_ward if name in context.m7_ward.MODULES else context.m7_signal
                if project is context.m7_ward:
                    self.assertIn("only answer writer", text)
                    self.assertIn("released value", text)
                for module in project.MODULES:
                    self.assertIn(f"`{module}.luau`", text)
                    self.assertEqual(api.PILOT / (module + ".luau"), api.STARTERS[module].source)
                self.assertIn("without executing edits", text)
                self.assertIn("both `ok` and `analyzed` to be true", text)
                self.assertIn("`diagnostics`", text)

    def test_bad_keys_decoys_empty_starters_and_broken_fixtures_fail_closed(self):
        read = Path.read_text
        for name, before, after, reason in [
            ("signal_quest", '"answer"', '"wrong"', "signal_watch.answer"),
            ("signal_quest", '"whistle"', '"unknown"', "Stage.define.input_map"),
            ("signal_hud", '"watch_progress"', '"hud_target"', "outside"),
            ("signal_hud", '"watch_progress"', '"watch_progress" .. "more"', "literal"),
            ("signal_quest", 'Stage.define.ui(', 'Stage.define.ui("watch_progress", {})\nStage.define.ui(',
             "found 2"),
            ("whistle_map", 'key = "whistle"', 'key = "other"', "found 0"),
            ("whistle_map", '"project_action"', '"other"', "literal"),
            ("whistle_map", 'Stage.define.input_map', '-- Stage.define.input_map', "found 0"),
            ("beacon", "Events.objective_changed", "Events.quest_failed", "needs .* for Quest.advance"),
            ("consent", 'Stage.ui.bind_consent_prompt', '-- Stage.ui.bind_consent_prompt', "at least one member"),
            ("tests/scene", "-- <author>", "-- omitted", "insertion point"),
        ]:
            target = api.PILOT / (name + ".luau")
            self.assertIn(before, read(target))

            def change(path, **kwargs):
                text = read(path, **kwargs)
                return text.replace(before, after) if path == target else text

            with self.subTest(name=name, after=after), patch.object(Path, "read_text", change), \
                    self.assertRaisesRegex(ValueError, reason):
                context.packs(edits=True)

    def test_an_insertion_marker_cannot_be_hidden_from_the_analyzer(self):
        read = Path.read_text
        target = api.PILOT / "tests" / "scene.luau"
        marker = "    -- <author>"
        for hidden in ("--" + marker, "--[=[\n" + marker + "\n]=]", "local text = [[\n" + marker + "\n]]"):
            def change(path, **kwargs):
                text = read(path, **kwargs)
                return text.replace(marker, hidden) if path == target else text

            with self.subTest(hidden=hidden), patch.object(Path, "read_text", change), \
                    self.assertRaisesRegex(ValueError, "insertion point|literal"):
                context.packs(edits=True)


if __name__ == "__main__":
    unittest.main()
