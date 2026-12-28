#!/usr/bin/env python3
"""List, bundle or print the offline Luau context packs and starter edit views."""
import argparse
from collections import defaultdict
from hashlib import sha256
import json
from pathlib import Path
import re
import sys

if __package__:
    from . import m7_api as api
    from . import m7_harbor, m7_signal, m7_ward
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api as api
    import m7_harbor
    import m7_signal
    import m7_ward


CAP = 28_000
TITLES = {
    "contract": "Choose a mode and handle results, transactions, saves and clocks",
    "migration": "Port an M6 fight, move v4 calls to v5, and review offline cook and test examples",
    "diagnostics": "Check an edit and distinguish pilot errors from planned SDK checks",
    "sim-domains": "Find Sim, cook and test names by domain",
    "stage-domains": "Find Stage, cook and dev names, haptics and mapped actions",
    "sim": "Use Sim starters and trace signals to their producers",
    "stage": "Use Stage starters and check registration and delivery requirements",
    "v5-api": f"Use SapphireHostApi v{api.API_VERSION} domains, Handle64, Rule.on and PredOp8 ISA",
    "v5-sim": f"Use v{api.API_VERSION} Sim, cook and test showcases with Rule.on, Physics, Jobs, Living-World, Co-op/LiveOps, ProcGen/WFC and QueryBuffer64",
    "v5-stage": f"Use v{api.API_VERSION} Stage showcases, RenderCore v2, UX/Audio/A11y/Studio/Debug, ProcGen Mesh/Tex, Stage.jobs and strict Stage types",
}
LIMITS = ("Sapphire v4/v5 design pilot. No SDK bindings, profile checks or authorization. "
          "Sizes count UTF-8 bytes only. Tokens are unmeasured.")
PROJECTS = (m7_harbor, m7_signal, m7_ward)


class Document:
    """Locate visible section boundaries and retain the original examples between them."""

    def __init__(self, path, source):
        self.path = path.relative_to(api.m7.D.parent)
        self.source = source
        self.offsets = [0, *(match.end() for match in re.finditer("\n", source))]
        self.prose = api.check_links.prose_lines(source)

    def section(self, start, stop, modes=()):
        def locate(prefix):
            hits = [i for i, line in enumerate(self.prose) if line.startswith(prefix)]
            if len(hits) != 1:
                raise ValueError(f"Expected one visible {prefix!r} in {self.path}")
            return hits[0]

        first, end = locate(start), locate(stop)
        if first >= end or not self.source[self.offsets[first + 1]:self.offsets[end]].strip():
            raise ValueError(f"Empty or reversed section at {start!r} in {self.path}")
        body = self.source[self.offsets[first]:self.offsets[end]].rstrip()
        blocks = []
        api.check_links.prose_lines(body, code_blocks=blocks)
        scripts = [code for language, code in blocks if language.casefold() == "luau"]
        if len(scripts) != len(modes) or any(
                not code.startswith(f"--!strict\n--@{mode}\n") for code, mode in zip(scripts, modes)):
            raise ValueError(f"Unexpected Luau example count or mode at {start!r} in {self.path}")
        return f"From {self.path}#L{first + 1}\n\n{body}"


canonical_members = api.canonical_members


def domain_table(bank, domains, canonical):
    yield (f"Each row gives the {bank} bank bit, namespace, mode and D35 line, followed by "
           "discovery names. Cook and test are offline. Dev requires a development build. "
           "A leading : needs a builder. See the matching mode pack for event producers. "
           "Check each member for additional requirements before using it.")
    by_owner = defaultdict(list)
    for row in canonical:
        by_owner[row["namespace"]].append(row["canonical_member"])
    for row in domains:
        if row["bank"] != bank or row["mode"] == "legacy":
            continue
        names = by_owner[row["namespace"]]
        if not names:
            raise ValueError(f"Empty domain {row['namespace']}")
        yield (f"{row['bit']:2} {row['namespace']} {row['mode']} {row['source'].split('#')[-1]}\n"
               + " ".join(names))
    for row in canonical:
        if row["bank"] == bank and "required_capability" in row:
            barrier = " It also requires complete inputs." if row.get("complete_input_barrier") else ""
            yield f"{row['canonical_member']} requires {row['required_capability']}.{barrier}"


def starter_section(entry):
    row, _, offset, lines = entry
    wrapper = api.STARTERS[row["name"]].wrapper
    masks = "".join(f"  {key} {row[key]}" for key in ("namespace_mask", "stage_event_mask") if key in row)
    return (f"## {row['name']} — {row['purpose']}\n\n{row['source']}#L{offset + 1}{masks}\n"
            f"Fixture designs/luau/tests/{wrapper}.luau\n\n"
            "```luau\n" + "\n".join(lines) + "\n```")


def starters_for(mode, starters):
    selected = [entry for entry in starters if entry[0]["mode"] == mode]
    expected_count = sum(1 for spec in api.STARTERS.values() if spec.mode == mode)
    if len(selected) != expected_count:
        raise ValueError(f"Unexpected {mode} starter count")
    unique = {name for row, *_ in selected for name in row["members"]}
    yield (f"These {len(selected)} starters use {len(unique)} distinct names directly. "
           "Use one starter per file. Export it with python3 -ISB designs/tools/m7_api.py "
           "--starter NAME and check edits against that same fixture. Masks estimate direct "
           "uses only. Verify grants, subscriptions, disclosure and commit separately.")
    yield from map(starter_section, selected)

    path = api.m7.D / "tools" / "luau_types" / f"{mode}.d.luau"
    probe = path.read_text(encoding="utf-8")
    expected = "\ndeclare Rule:" if mode == "sim" else "\ndeclare Stage:"
    if not probe.startswith("--!strict\n") or expected not in probe:
        raise ValueError(f"Expected strict probe declarations in {path.name}")
    applies = "the sim and atomic starters" if mode == "sim" else "the stage starter"
    yield (f"## Separate Luau 0.740 type probe\n\nUse these hand-written definitions "
           f"only with {applies}.\n{path.relative_to(api.m7.D.parent)}\n\n"
           f"```text\n{probe.rstrip()}\n```")


def sim_signals(canonical):
    yield ("## Rule.when signals by producer\n\nEach registration needs sapphire.flow, "
           "sapphire.events and the producer. Subscription bits are unassigned unless shown.")
    signals = defaultdict(list)
    for row in canonical:
        if row["mode"] == "sim" and "event" in row:
            bit = row["subscription_bit"]
            term = row["event"] if bit is None else f"{row['event']} (bit {bit})"
            signals[row["producer"]["namespace"]].append(term)
    for producer, terms in sorted(signals.items()):
        yield producer + "\n" + " ".join(terms)


def checked_calls(document, canonical):
    """Keep the exact D35 prerequisite rows with the starter pack for their mode."""
    section = document.section("#### Checked call prerequisites", "### 2.1 Authoring contract")
    lines = section.splitlines()
    stage = {row["signature"] for row in canonical if row["mode"] == "stage" and "signature" in row}
    columns = "| Checked call | Required context | Author rule |"
    sim_lines, stage_lines = [], [lines[0], "", "#### Stage call prerequisites", "", columns, "|---|---|---|"]
    for line in lines:
        if line.startswith("| `Stage."):
            signature = line.split("`", 2)[1]
            if signature not in stage:
                raise ValueError(f"Unexpected Stage call requirement {signature}")
            stage.remove(signature)
            stage_lines.append(line)
        else:
            sim_lines.append(line)
    if stage or columns not in sim_lines:
        raise ValueError("Missing checked call prerequisites")
    return "\n".join(sim_lines), "\n".join(stage_lines)


def bounded(name, parts):
    header = (f"# {name}\n\n{LIMITS}\n"
              "Keep modes separate. Never infer signatures from names. For ownership, conditions "
              "and starter sites use python3 -ISB designs/tools/m7_api.py --find NAME --json\n"
              f"D35 = {api.D35.relative_to(api.m7.D.parent)}")
    if name in TITLES:
        header += f"\n\n## {TITLES[name]}"
    data = ("\n\n".join([header, *parts]) + "\n").encode("utf-8")
    if b"\0" in data:
        raise ValueError(f"NUL in {name}")
    if len(data) >= CAP:
        raise ValueError(f"{name} uses {len(data)} UTF-8 bytes. Repartition whole sections below {CAP}.")
    return data


def cook_links(starters, members):
    """Resolve literal keys at real sites in the fixed examples. No search of prose or comments."""
    # Only these pilot declaration shapes are understood. In particular, a
    # Stage.define.ui in another project can declare a different panel.
    key = r'"([a-z_]+)"(?=\s*[,}])'
    shapes = {
        "Stage.define.ui": key,
        "Stage.define.input_map": (r"\{\s*key\s*=\s*" + key
                                   + r',\s*context = "play",\s*route = "project_action"\s*\}\)'),
        "Define.quest": (r"\{\s*key\s*=\s*" + key + r",\s*repeatable = true,\s*"
                         r"objectives = \{\s*\{key = " + key + r", count = \d+, on_action = " + key
                         + r"\s*\},\s*\},\s*\}\)"),
        "Stage.ui.bind_target": key,
        "Stage.ui.bind_objective": key + r",\s*\{\s*quest = " + key + r",\s*objective = " + key + r",\s*\}\)",
        "Stage.input.bind_action": key,
    }
    definitions = defaultdict(list)
    needs = []
    for row, sites, _, lines in starters:
        for site in sites:
            term = members[site["member"].casefold()]
            call = term["canonical_member"]
            dependencies = term.get("definition_dependencies", [])
            if call not in shapes and not dependencies:
                continue
            line = site["line"]
            text = "\n".join(lines[line - 1:]).encode("utf-8")[site["column"] - 1:].decode("utf-8")
            match = re.match(re.escape(call) + r"\(\s*" + shapes[call], text) if call in shapes else None
            if not match:
                raise ValueError(f"Expected literal pilot keys at {row['name']} L{line} for {call}")
            first, *rest = match.groups()
            if row["mode"] == "cook":
                if call == "Define.quest":
                    objective, action = rest
                    needs.append((row["name"], call, "Stage.define.input_map", action))
                    first += "." + objective
                definitions[call, first].append(row["name"])
            for dep in dependencies:
                target = ".".join(rest) if dep == "Define.quest" else first
                needs.append((row["name"], call, dep, target))
    links = defaultdict(list)
    for name, call, dependency, target in needs:
        matches = definitions[dependency, target]
        if len(matches) != 1:
            raise ValueError(f"{name} needs one {dependency} for {target}, found {len(matches)}")
        for project in PROJECTS:
            if name in project.MODULES and matches[0] not in project.MODULES:
                raise ValueError(f"{dependency} for {target} in {matches[0]} is outside {name}'s project")
        links[name].append(f"{call} needs {dependency} for {target} in --starter {matches[0]}")
    return links


def fixture_scope(name, prefix, members):
    """Show the actual template up to the author's insertion point, without inferring types."""
    # Guard the excerpt boundary. Only the edit check runs the Luau analyzer.
    code = api.starter_code(prefix)
    head, found, params = code.partition("\nlocal function install(")
    if ("```" in prefix or not found or not re.match(r"\s*[A-Z]\w*:", params)
            or re.search(r"\b(?:function|local|end|return)\b", head + params)):
        raise ValueError(f"Unexpected fixture scope for {name}")
    depth = 1  # install( ... ) can include function types.
    end = None
    for match in re.finditer(r"[()]", params):
        depth += 1 if match[0] == "(" else -1
        if depth == 0:
            end = match.end()
            break
    if end is None or params[end:] != "\n":
        raise ValueError(f"Expected the author slot immediately after install parameters for {name}")
    # A different starter's well-formed template could otherwise pass the
    # boundary check. Test spellings in the fixed pilot, never infer a type
    # or assume a field is reachable on a particular receiver.
    roots = set(re.findall(r"\b([A-Z]\w*)\s*:", params))
    fields = set(re.findall(r"\bread\s+(\w+)\s*:", code))
    for member in members:
        path = member.partition("(")[0]
        if ":" in path:
            required = [path.split(":")[-1]]
        else:
            root, *required = path.split(".")
            if root not in roots:
                raise ValueError(f"Fixture scope for {name} lacks parameter {root} for {member}")
        if not fields.issuperset(required):
            raise ValueError(f"Fixture scope for {name} lacks a read field for {member}")
    wrapper = api.STARTERS[name].wrapper
    lines = prefix.count("\n")
    return ("## Offline fixture scope\n\n"
            f"designs/luau/tests/{wrapper}.luau#L1 through line {lines}. "
            "Your edit goes inside `install`. Keep this excerpt out of your source. "
            "These types describe only this fixture. They establish no SDK ABI, grants or runtime behavior. "
            "Run the edit check for Luau 0.740 diagnostics.\n\n"
            f"```text\n{prefix}```")


def linked_edit(name, project, title, lesson, checks):
    files = ", ".join(f"`{module}.luau`" for module in project.MODULES)
    return (f"## Check linked {title} edits\n\n"
            f"Copy these files from `designs/luau/` into a fresh `DIR` and edit them there — {files}. "
            f"If you already edited `my-{name}.luau`, save it as `DIR/{name}.luau`.\n\n"
            f"{lesson}\n\n"
            f"```sh\npython3 -ISB designs/tools/{Path(project.__file__).name} --check DIR "
            "--analyzer /path/to/luau-analyze --json\n```\n\n"
            f"{checks} without executing edits. Require both `ok` and `analyzed` to be true. "
            "See `diagnostics` for failures. Omit `--json` for plain text.")


def edit_parts(entry, index, links, prefix, *, scope=False):
    row, sites, _, _ = entry
    name = row["name"]
    if not sites:
        raise ValueError(f"No direct uses in {name}")
    yield starter_section(entry)
    checker = "m7_needs" if name in api.RUNTIME_STARTERS else "m7_api"
    yield "## Export and check a trusted local edit with Luau 0.740"
    if name in m7_signal.MODULES:
        yield "The single-starter check uses the original keys. For renames, use the linked Signal Watch check below."
    if name in m7_ward.MODULES:
        yield "The single-starter check uses the original keys. Check the answer and panel together below."
    yield (f"```sh\npython3 -ISB designs/tools/m7_api.py --starter {name} > my-{name}.luau\n"
           f"python3 -ISB designs/tools/{checker}.py --check-example {name} "
           f"--source my-{name}.luau --analyzer /path/to/luau-analyze\n```")
    if name in m7_signal.MODULES:
        yield linked_edit(name, m7_signal, "Signal Watch",
                          "`whistle_map` defines the action used by `whistle_input` and `signal_quest`. "
                          "`signal_quest` defines the quest, objective and panel keys used by `signal_hud`.",
                          "This checks five references")
    if name in m7_ward.MODULES:
        yield linked_edit(name, m7_ward, "Ward Order",
                          "Use `ward_order` as the only answer writer. Keep the standalone `ward` lesson separate. "
                          "Match the answer flag and its nonzero signed value in `ward_panel`. "
                          "The panel sees only the released value for this viewer.",
                          "This checks the two files against the lesson")
    uses = defaultdict(list)
    for site in sites:
        uses[site["member"]].append(f"{site['line']}:{site['column']}")
    yield "## Direct names · owner · D35 line · exported line and UTF-8 byte column"
    rows = []
    notes = []
    for member, positions in uses.items():
        term = index[1][member.casefold()]
        rows.append(f"{member}  {term['namespace']}  {term['source'].split('#')[-1]}  {', '.join(positions)}")
        if "signature" in term:
            notes.append(f"{term['signature']}\n{term['prerequisite']}")
        handlers = term.get("quest_events", [])
        if "requires_handler" in term:
            handlers = [term["requires_handler"]]
        if handlers:
            options = " or ".join(handlers)
            if not any(handler in uses for handler in handlers):
                raise ValueError(f"{name} needs {options} for {member}")
            notes.append(f"Use {member} inside {options}.")
    yield "```text\n" + "\n".join(rows) + "\n```"
    if name in api.RUNTIME_STARTERS:
        yield "## Direct grant estimate only · verify access and commit separately"
        yield "\n".join(f"- {g['namespace']} (bit {g['bit']}) for {', '.join(g['members'])}"
                        for g in row["grants"])
        for sub in row["subscriptions"]:
            bit = sub["subscription_bit"]
            registration = api.registration_hint(sub)
            number = "unassigned" if bit is None else str(bit)
            yield f"{registration} from {sub['producer']['namespace']} · subscription bit {number}"
    else:
        yield "Offline fixture only. No runtime grants."
    yield from notes
    yield from links
    for project in PROJECTS:
        if name in project.MODULES:
            yield (f"`python3 -ISB designs/tools/{Path(project.__file__).name}` runs the published demo "
                   f"and ignores local edits. Modules — {', '.join(project.MODULES)}.")
    if scope:
        yield fixture_scope(name, prefix, row["members"])


def _starters(documents, *, edits):
    index = api.inventory(documents=documents)
    starters = list(api.published_starters(None, index, documents, include_requirements=edits))
    return index, starters, cook_links(starters, index[1])


def _edits(index, starters, links, *, scope=False, verified=None):
    outputs, templates = {}, {}
    for entry in starters:
        row = entry[0]
        name = row["name"]
        # Sim and atomic share a wrapper. Read each fixture once per bundle
        # so the same insertion point cannot describe two different scopes.
        wrapper = api.STARTERS[name].wrapper
        if wrapper not in templates:
            templates[wrapper] = api.author_template(name)
        template = templates[wrapper]
        if verified is not None and name in EDIT_EXAMPLES:
            if _example_digest(entry[3], template) == EDIT_EXAMPLES[name]:
                verified.add(name)
        parts = edit_parts(entry, index, links[name], template[0], scope=scope)
        outputs[name] = bounded(f"Edit a {row['mode']} starter", parts)
    return outputs


# These starters stay out of the v5 packs, which must fit CAP. The domain packs of
# m7_api.py --ai-packs cover their members, and m7_api.py --starter NAME prints them.
_V5_EXTERNAL_PACK_STARTERS = frozenset({
    "v5_anim_character_batch",
    "v5_physics_batch_sensors",
    "v5_physics_vehicles_contraption",
    "v5_stage_physics_debug_fx",
    "v5_sim_jobs_seekers_struct",
    "v5_stage_parallel_visual_flock",
    "v5_cook_living_world_valley",
    "v5_living_society_economy_batch",
    "v5_living_kernel_vm_district",
    "v5_stage_living_world_map_debug",
    "v5_cook_ux_audio_a11y_studio",
    "v5_stage_kinetic_ui_audio_a11y_batch",
    "v5_stage_studio_causal_debug_mcp",
    "v5_coop_save_liveops_telemetry",
    "v5_cook_procgen_world_shaders",
    "v5_sim_pcg_wfc_settlement",
    "v5_stage_procgen_mesh_tex_wfc",
    "v5_sim_nav_tactical_ai_batch",
    "v5_sim_world_weather_wyvern_swarm",
    "v5_stage_cinema_anime_hero_rig",
    "v5_stage_openworld_env_crowd_splats",
})


def _v5_starter_sections(modes):
    selected = [
        (name, spec) for name, spec in api.V5_STARTERS.items()
        if spec.mode in modes and name not in _V5_EXTERNAL_PACK_STARTERS
    ]
    yield (f"These {len(selected)} core SapphireHostApi v{api.API_VERSION} showcases cover modes "
           f"{', '.join(modes)} (see `m7_api.py --ai-packs` `v5-physics`, `v5-jobs-structs`, `v5-living-world`, `v5-polity-economy`, `v5-ui-audio-a11y`, `v5-studio-debug-coop`, `v5-procgen-graphics`, `v5-world-nav-creatures` & `v5-cinema-vfx-env` for the domains of the other {len(_V5_EXTERNAL_PACK_STARTERS)} showcases, which `m7_api.py --starter NAME` prints). "
           f"Check IDL parity with python3 -ISB designs/tools/m7_api.py --check-idl.")
    for name, spec in selected:
        src = spec.source.read_text(encoding="utf-8").rstrip()
        rel = spec.source.relative_to(api.m7.D.parent)
        yield f"## {name} — {spec.purpose}\n\n{rel}\n\n```luau\n{src}\n```"


def _v5_api_parts(d35):
    idl = api.load_idl()
    meta = idl["meta"]
    ai_names = list(api.ai_packs(idl))
    summary = (
        f"## Canonical IDL summary (`designs/tools/luau_api_idl.toml`)\n\n"
        f"- API `{meta['api_version']}` / ABI `{meta['abi_version']}` (`compat_v4 = {str(meta['compat_v4']).lower()}`)\n"
        f"- Domains: `{meta['sim_domain_count']}` Sim (`0..=31`, bit 31 `sapphire.inventory`) + "
        f"`{meta['stage_domain_count']}` Stage (`0..=23`, 21 runtime + debug/define/profiler)\n"
        f"- `SharedHostPage`: `{meta['shared_host_page_bytes']} B`, Wasm window `{meta['wasm_pinned_window']}` "
        f"(`{meta['wasm_pinned_bytes']} B`), `StageFastBindEngine`: `{meta['stage_fast_bind_slots']}x{meta['stage_fast_bind_slot_bytes']} B`\n"
        f"- Frozen `PredOp8`: `{len(idl['pred_vm_ops'])}` opcodes (`0x00..=0x17`), "
        f"`Handle64` tags: `{len(idl['handle_tags'])}` (`0..=10`), "
        f"starters: `{sum(1 for s in idl['starters'] if s['api_version'] == 'v4')}` v4 + "
        f"`{sum(1 for s in idl['starters'] if s['api_version'] == 'v5')}` v5\n"
        f"- RenderCore v2 (`§5.6`), Physics v5.3 (`§5.7`), Jobs/Structs v5.4 (`§5.8`), Living-World v5.5 (`§5.9`), UX/Audio/Studio/A11y/Co-op v5.6 (`§5.10`), ProcGen/PCG v5.7 (`§5.11`), & Pillar-02 Rendering/World/Nav/AI/Creatures/Cinema v5.8 (`§5.12`, `SAP001`–`SAP072`): "
        f"{len(ai_names)} `<=16 KiB` AI packs ({', '.join(f'`{name}`' for name in ai_names)}) via `m7_api.py --ai-packs`"
    )
    pred_ops = "\n".join(
        f"- `0x{op['opcode']:02X}` `{op['mnemonic']}`: {op['semantics']}"
        for op in idl["pred_vm_ops"]
    )
    pred_section = (
        f"## Frozen 24-Op `PredOp8 v2.2` ISA (`0x00..=0x17`, `8 B` fixed-width, from `luau_api_idl.toml`)\n\n"
        f"{pred_ops}"
    )
    return [
        summary,
        d35.section("### 5.1 Canonical `SapphireHostApi v5.2`", "### 5.2 Frozen 24-Op", ("sim",)),
        pred_section,
    ]


def _v5_sim_parts():
    sim_types = (api.LUAU_TYPES_DIR / "v5_sim.d.luau").read_text(encoding="utf-8")
    # Keep core Units, Enums, Handle64, BitMask64, CollisionLayer, QueryBuffer64, BatchView,
    # PhysicsBatchView, Rule, and Tx while leaving v5.5-v5.7 extended enums/handles to AI packs.
    lw_start = sim_types.index("-- Living-World HandleKinds")
    lw_end = sim_types.index("-- LUTAG 9 (StructRef64)")
    core_head = sim_types[:lw_start].rstrip() + "\n-- (24 v5.5 LW + 7 v5.6 Stage + 5 v5.7 ProcGen HandleKinds omitted; see v5_sim.d.luau & AI packs)\n" + sim_types[lw_end:]
    pf_start = core_head.index("export type PolityForm =")
    cl_start = core_head.index("export type CollisionLayer =")
    trimmed = core_head[:pf_start].rstrip() + "\n-- (v5.5-v5.7 Living-World, Co-op & WFC enums omitted; see v5-core / AI packs)\n" + core_head[cl_start:]
    head_end = trimmed.index("declare extern type TimerHandle")
    qb_start = trimmed.index("-- Pinned reusable SoA buffer userdata")
    qb_end = trimmed.index("export type TransformView =")
    rule_start = trimmed.index("declare Rule:")
    rule_end = trimmed.index("declare Events:")
    preamble = (
        trimmed[:head_end].rstrip()
        + "\n\n"
        + trimmed[qb_start:qb_end].rstrip()
        + "\n\n-- (Domain DTOs & 6-state Rule FSM omitted; see v5_sim.d.luau & m7_api.py --ai-packs)\n\n"
        + trimmed[rule_start:rule_end].rstrip()
    )
    return [
        *_v5_starter_sections(("sim", "cook", "test")),
        f"## Strict v{api.API_VERSION} Sim core preamble (`designs/tools/luau_types/v5_sim.d.luau`)\n\n```text\n{preamble}\n```",
    ]


def _v5_stage_parts():
    stage_types = (api.LUAU_TYPES_DIR / "v5_stage.d.luau").read_text(encoding="utf-8")
    # Keep core Units, Enums, Handle64, BitMask64, PhysicsDebugFlag, and StageSignal/events
    # while leaving RenderCore v2 / Living-World DTOs to `m7_api.py --ai-packs`.
    lw_start = stage_types.index("-- Living-World HandleKinds")
    lw_end = stage_types.index("-- LUTAG 9 (StructRef64)")
    trimmed = stage_types[:lw_start].rstrip() + "\n-- (24 v5.5 LW + 7 v5.6 Stage + 5 v5.7 ProcGen HandleKinds omitted; see v5_stage.d.luau & AI packs)\n" + stage_types[lw_end:]
    head_end = trimmed.index("-- Zero-alloc MaterialParamBlock128")
    sig_start = trimmed.index("export type StageSignal<")
    sig_end = trimmed.index("declare Stage:")
    preamble = (
        trimmed[:head_end].rstrip()
        + "\n\n-- (MaterialParam & RenderCore/AnimCore DTOs omitted; see v5_stage.d.luau & m7_api.py --ai-packs)\n\n"
        + trimmed[sig_start:sig_end].rstrip()
    )
    return [
        *_v5_starter_sections(("stage",)),
        f"## Strict v{api.API_VERSION} Stage core preamble (`designs/tools/luau_types/v5_stage.d.luau`)\n\n```text\n{preamble}\n```",
    ]


def packs(*, edits=False, scope=False):
    """Build a complete set before emitting output. Reuse D35 for lookups and examples."""
    if scope and not edits:
        raise ValueError("Fixture scope requires starter edits")
    documents = {}
    index, starters, links = _starters(documents, edits=edits)
    source = None if edits else documents[api.D35][0]
    del documents
    if edits:
        return _edits(index, starters, links, scope=scope)
    domains, members = index
    canonical = list(canonical_members(members))
    del members, index  # Drop lookup-only aliases before constructing the larger packs.
    d35 = Document(api.D35, source)
    sim_calls, stage_calls = checked_calls(d35, canonical)
    path = api.PILOT / "README.md"
    guide = Document(path, path.read_text(encoding="utf-8"))
    parts = {
        "contract": [d35.section("### 2.1 Authoring contract", "### 2.2 Authoritative", ("sim",))],
        "migration": [d35.section("### Porting a fight script", "### Architectural Summary", ("sim",)),
                      d35.section("### 5.5 Deterministic `v4.0", "### 5.6 `SapphireHostApi v5.2`"),
                      "## Cook a whistle action and an objective in separate files",
                      *(starter_section(entry) for entry in starters
                        if entry[0]["mode"] == "cook" and entry[0]["name"] != "cook"),
                      "## Offline examples outside the runtime starters",
                      d35.section("**Cook and test.**", "**AAA Ergonomics", ("cook", "test"))],
        "diagnostics": [guide.section("## Check your first edit", "## Find a feature"),
                        "## Planned SDK diagnostics beyond the pilot",
                        d35.section("**Version-Gated", "#### Admission and isolation")],
        "sim-domains": list(domain_table("sim", domains, canonical)),
        "stage-domains": [*domain_table("stage", domains, canonical),
                          d35.section("### Local haptics", "**Capture once.**"),
                          "## Direct UI request (SDK example only)",
                          d35.section("**Separate UI requests.**", "**Shared checks for control commands.**",
                                      ("stage",)),
                          d35.section("**Native prompt.**", "**Listener form.**")],
        "sim": [*starters_for("sim", starters), sim_calls, *sim_signals(canonical)],
        "stage": [*starters_for("stage", starters), stage_calls,
                  d35.section("### Stage subscriptions", "## 4. Runtime Mechanics")],
        "v5-api": _v5_api_parts(d35),
        "v5-sim": _v5_sim_parts(),
        "v5-stage": _v5_stage_parts(),
    }
    return {name: bounded(name, content) for name, content in parts.items()}


def manifest(outputs, *, edits=False):
    result = {}
    for name, data in outputs.items():
        row = dict(bytes=len(data), sha256=sha256(data).hexdigest())
        if edits:
            row.update(mode=api.STARTERS[name].mode, purpose=api.STARTERS[name].purpose)
        else:
            row["purpose"] = TITLES[name]
        result[name] = row
    return result


def bundle(outputs, *, edits=False):
    """Attach each complete checked view to the same metadata as its index."""
    rows = manifest(outputs, edits=edits)
    for name, data in outputs.items():
        rows[name]["text"] = data.decode("utf-8")
    return rows


# Only these specific starter edits have strict-analysis witnesses. Recheck
# every variant before renewing a digest after a starter or fixture changes.
EDIT_EXAMPLES = {
    "whistle": "d2c87c5be45eb194d110bacf2a71e16c46cf236fb76910848ceb20c2caa7d7ea",
    "sim": "81bba1f6f5a02cccd4a258363c11c5706b2365a56eaf7cfd6a138e616677332c",
    "atomic": "dd828930348ac70376e7f2eabee5076041134ecf5467230847ae0316e8777066",
}
SCHEDULING = {":cooldown": ":cooldown(3)", ":priority": ":priority(1)", ":confirmed_only": ":confirmed_only()"}
PLAYER_CHECK = ("Coop.player_actor", "Actor.is_alive")


def _example_digest(lines, template):
    return sha256("\0".join(("\n".join(lines), *template)).encode("utf-8")).hexdigest()


def _suggestion(name, direct, extra):
    """Render only after matching the pinned starter and the entire requested set."""
    if name == "whistle":
        adds = list(PLAYER_CHECK)
        before = ":run(function()"
        after = (":run(function(ev)\n"
                 "        local actor = Coop.player_actor(ev.slot)\n"
                 "        if actor == nil or not Actor.is_alive(actor) then return end")
    else:
        adds = [term for term in SCHEDULING if term in extra]
        before = ":atomic()" if name == "atomic" else ":run(function(ev)"
        after = "".join(SCHEDULING[term] for term in adds) + before
    return dict(starter=name, direct_requested=direct, adds=adds, replace=before, replacement=after,
                inspect=f"python3 -ISB designs/tools/m7_context.py --scope --edit {name}")


class StarterUses:
    """Search one validated snapshot. Rebuild after changing the published corpus."""

    def __init__(self, *, scope=False):
        index, starters, links = _starters({}, edits=True)
        self.members = index[1]
        self._hint_cache = {}
        self._metadata = {}
        verified = set()
        self.views = _edits(index, starters, links, scope=scope, verified=verified)
        self.uses = defaultdict(set)
        self.rank = {}
        compatible = {}
        for row, sites, _, lines in starters:
            name = row["name"]
            self.rank[name] = len(row["members"]), len(lines), name
            if name in verified:
                additions = PLAYER_CHECK if name == "whistle" else SCHEDULING
                compatible[name] = set(row["members"]).union(additions)
            for site in sites:
                self.uses[row["mode"], site["member"]].add(name)
        self._compatible = [(name, compatible[name]) for name in sorted(compatible, key=self.rank.__getitem__)]
        # Keep site coverage separate per runtime mode. Inspection includes
        # all project files, even cook declarations that cannot supply a hit.
        self._projects = defaultdict(list)
        for project in PROJECTS:
            modules = tuple(project.MODULES)
            registered = set(modules)
            if len(registered) != len(modules) or not registered.issubset(self.views):
                continue
            for mode in ("sim", "stage"):
                active = {name for name in modules if api.STARTERS[name].mode == mode}
                if len(active) < 2:
                    continue
                covered = {term for (bank, term), names in self.uses.items()
                           if bank == mode and not names.isdisjoint(active)}
                self._projects[mode].append((covered, Path(project.__file__).stem, modules))

    def find(self, mode, terms):
        """Match exact site names, including selectors. Never combine modules."""
        if mode not in ("sim", "stage") or isinstance(terms, str):
            raise ValueError("expected a runtime mode and a list of exact Luau names")
        requested = set(terms)
        terms = sorted(requested)
        if not terms:
            raise ValueError("supply at least one Luau name")
        try:
            rows = {term: api.grant_member(term, self.members, mode, hint_cache=self._hint_cache)
                    for term in terms}
        except ValueError as error:
            message = str(error).removesuffix(" Try --find for discovery.")
            raise ValueError(f"{message} Use m7_api.py --find NAME --json for discovery.") from error
        matches = [self.uses.get((mode, term), set()) for term in terms]
        missing = [term for term, names in zip(terms, matches) if not names]
        common = set.intersection(*matches)
        if not common:
            import shlex

            result = dict(status="no_direct_use" if missing else "no_joint_use", mode=mode, terms=terms,
                          scope="Starter coverage only. SDK availability and authorization remain unknown.")
            if missing:
                result["missing"] = missing
                offline = {term: sorted(names) for term in missing
                           if (names := self.uses.get(("test", term)))}
                if offline:
                    result["offline_test_examples"] = offline
            else:
                # No arbitrary project choice when several cover the same terms.
                related = [(name, modules) for covered, name, modules in self._projects[mode]
                           if requested.issubset(covered)]
                if len(related) == 1:
                    project, modules = related[0]
                    result["related_project"] = dict(
                        project=project, starter_modules=list(modules),
                        scope="Separate modules. No common handler or combined grants.",
                        inspect=f"python3 -ISB designs/tools/m7_context.py --bundle edits --only {shlex.join(modules)}")
            lookup = missing or terms
            flag = "--find" if len(lookup) == 1 else "--find-many"
            result["discovery"] = f"python3 -ISB designs/tools/m7_api.py {flag} {shlex.join(lookup)} --json"
            if mode == "sim":
                for name, allowed in self._compatible:
                    if not requested.issubset(allowed):
                        continue
                    direct = [term for term, names in zip(terms, matches) if name in names]
                    suggestion = _suggestion(name, direct, requested.difference(direct))
                    result.setdefault("fixture_suggestions", []).append(suggestion)
                if "fixture_suggestions" in result:
                    result["scope"] += " Suggested edits target offline fixtures only. Check your edited file separately."
        else:
            # All candidates contain every term, so minimizing distinct members
            # minimizes unrelated names. Keep a deterministic tie break.
            name = min(common, key=self.rank.__getitem__)
            result = dict(status="same_module", mode=mode, terms=terms,
                          scope="Direct uses in one published module. Calls may be in different handlers. "
                                "Check edits, SDK availability and authorization separately.")
        self._requirements(result, rows)
        if common:
            # Keep just the digest and metadata for each requested view in
            # this snapshot. Decoded text belongs to the caller.
            data = self.views[name]
            if name not in self._metadata or self._metadata[name][0] is not data:
                self._metadata[name] = data, manifest({name: data}, edits=True)[name]
            result["edits"] = {name: dict(self._metadata[name][1], text=data.decode("utf-8"))}
        return result

    @staticmethod
    def _requirements(result, rows):
        events = {term: row.get("registration", "").partition("(")[0]
                  for term, row in rows.items() if row.get("event") == term}
        miss = result["status"] != "same_module"
        requirements, notes, contexts = {}, [], {}
        for term, row in rows.items():
            fields = {key: row[key][:] for key in ("quest_events", "requires_handler", "requires_result")
                      if key in row}
            if miss:
                for key in ("signature", "prerequisite", "required_capability", "definition_dependencies",
                            "literal_key_type", "signal_example"):
                    if key in row:
                        fields[key] = row[key][:]
                if "prerequisite" in fields:
                    notes.append(f"{fields['signature']} — {fields['prerequisite']}")
                if row.get("complete_input_barrier"):
                    fields["complete_input_barrier"] = True
                    if "prerequisite" not in fields:
                        notes.append(f"{term} requires complete confirmed inputs.")
                if "required_capability" in fields:
                    notes.append(f"{term} requires {fields['required_capability']}.")
                if "definition_dependencies" in fields:
                    notes.append(f"Cook {api.grant_list(fields['definition_dependencies'])} for {term}.")
            if term in api.CLAIM_RESULTS.values():
                fields["keyed_result"] = api.keyed_result_hint(row)
                notes.append(fields["keyed_result"])
            if fields:
                requirements[term] = fields
            required = row.get("quest_events", ())
            if "requires_handler" in row:
                required = [row["requires_handler"]]
            if required:
                contexts.setdefault(tuple(required), []).append(term)
                if miss and "literal_key_type" in row:
                    notes.append(f"Use one literal {row['literal_key_type']} with {row['grant_context']}.")
            if "requires_result" in row:
                notes.append(f"Handle {row['requires_result']} in a separate keyed listener for {term}.")
        for required, commands in contexts.items():
            # Stage.events.when is the registration function for several
            # distinct signals. Group commands sharing the same constraints.
            incompatible = sorted(event for event, handler in events.items()
                                  if event not in required and handler not in required)
            if miss and incompatible:
                incompatible = [", ".join(incompatible)]
            names = ", ".join(commands)
            for event in incompatible:
                notes.append(f"{event} cannot supply the context for {names}. Use {' or '.join(required)}.")
            if miss and not incompatible:
                notes.append(f"Use {names} inside {' or '.join(required)}.")
        if miss and ":atomic" in rows and rows.keys() & {"Tx.run", "tx:check", "tx:require"}:
            notes.append("Keep Tx.run and its transaction checks outside :atomic handlers. Transactions cannot nest.")
        if requirements:
            result["requirements"] = requirements
        if notes:
            result["notes"] = notes


def _using_text(result):
    if result["status"] == "same_module":
        view, = result["edits"].values()
        return "\n\n".join([result["scope"], *result.get("notes", ()), view["text"]])
    mode = result["mode"]
    if "missing" in result:
        lines = [f"No published {mode} starter directly uses {term}." for term in result["missing"]]
        for term, names in result.get("offline_test_examples", {}).items():
            lines.append(f"For offline reading only, {term} appears in test starter {', '.join(names)}.")
    else:
        lines = [f"No {mode} starter contains every requested name ({', '.join(result['terms'])})."]
    lines.extend([result["scope"], *result.get("notes", ())])
    if "related_project" in result:
        project = result["related_project"]
        lines.extend([f"Related project {project['project']}. {project['scope']}", project["inspect"]])
    for hint in result.get("fixture_suggestions", ()):
        lines.extend([f"An edit to {hint['starter']} adds {', '.join(hint['adds'])}.", hint["inspect"],
                      f"Replace `{hint['replace']}` with the following fragment.", hint["replacement"]])
    return "\n".join([*lines, result["discovery"]]) + "\n"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    choice = parser.add_mutually_exclusive_group()
    choice.add_argument("name", nargs="?", choices=TITLES, help="print a single pack")
    parser.add_argument("--json", action="count", help="print the index, bundle or --using result as JSON")
    parser.add_argument("--mode", choices=("sim", "stage"), action=api.SingleValue,
                        help="select the runtime mode for --using")
    choice.add_argument("--using", metavar="NAME", nargs="+", action=api.SingleValue,
                        help="find exact direct uses in one --mode starter, possibly in different handlers. "
                             "Misses may include known requirements, a related project or specific offline edits")
    choice.add_argument("--bundle", choices=("packs", "edits"), action=api.SingleValue,
                        help="include complete text with every row of the selected JSON index")
    parser.add_argument("--only", nargs="+", metavar="NAME", action=api.SingleValue,
                        help="return these exact --bundle names in publication order after validating the full set")
    choice.add_argument("--edit", choices=api.STARTERS, action="append", metavar="NAME",
                        help="print one starter with direct uses, prerequisites and edit commands")
    choice.add_argument("--edits", action="store_true", help="index all edit views as JSON")
    parser.add_argument("--scope", action="count",
                        help="include the offline fixture types in --edit, --edits, --bundle edits or --using views")
    args = parser.parse_args(argv)
    if args.only:
        if not args.bundle:
            parser.error("--only requires --bundle packs or --bundle edits")
        available = api.STARTERS if args.bundle == "edits" else TITLES
        selected = set()
        for name in args.only:
            if name not in available:
                parser.error(f"unknown --bundle {args.bundle} name {name!r}. Choose from {', '.join(available)}")
            if name in selected:
                parser.error(f"duplicate --only name {name!r}")
            selected.add(name)
    edits = args.edits or bool(args.edit) or args.bundle == "edits"
    if args.scope and (args.scope != 1 or not (edits or args.using)):
        parser.error("supply --scope once with --edit, --edits, --bundle edits or --using")
    if bool(args.using) != bool(args.mode):
        parser.error("use --using NAME ... with --mode sim or --mode stage")
    if args.using and args.json and args.json > 1:
        parser.error("supply --json only once")
    if args.json and (args.name or args.edit or args.edits):
        parser.error("--json accepts only the index, --bundle or --using")
    if args.edit and len(args.edit) != 1:
        parser.error("supply exactly one --edit")
    try:
        if args.using:
            result = StarterUses(scope=bool(args.scope)).find(args.mode, args.using)
            text = json.dumps(result, indent=2, ensure_ascii=False) + "\n" if args.json else _using_text(result)
            if len(text.encode("utf-8")) >= CAP:
                raise ValueError(f"--using response must fit below {CAP} UTF-8 bytes. Request fewer terms.")
            sys.stdout.write(text)
            return 0 if result["status"] == "same_module" else 1
        outputs = packs(edits=edits, scope=bool(args.scope))
    except (OSError, ValueError) as error:
        parser.error(str(error))
    if args.bundle:
        if args.only:
            outputs = {name: data for name, data in outputs.items() if name in selected}
        json.dump(bundle(outputs, edits=args.bundle == "edits"), sys.stdout, indent=2, ensure_ascii=False)
        print()
    elif args.edit:
        sys.stdout.buffer.write(outputs[args.edit[0]])
    elif args.name:
        sys.stdout.buffer.write(outputs[args.name])
    elif args.json or args.edits:
        print(json.dumps(manifest(outputs, edits=args.edits), indent=2))
    else:
        print(LIMITS)
        for name, row in manifest(outputs).items():
            print(f"{name:14} {row['bytes']:5} B  {row['purpose']}")
        print("Pass one name to print the pack or --json for the index with SHA-256 digests.")
        print("Use --edit NAME for one starter or --edits for the JSON starter index.")


if __name__ == "__main__":
    sys.exit(main())
