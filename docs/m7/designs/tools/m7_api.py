#!/usr/bin/env python3
"""Find an M7 domain, show a starter or exercise the Luau 0.740 authoring pilot.

The index reads D35 directly. It is design metadata, not a list of installed
runtime bindings. The pilot scripts use only their small typed interfaces.
"""
import argparse
from collections import defaultdict
from functools import cached_property, lru_cache
from hashlib import sha256
import json
import marshal
from pathlib import Path
import re
import subprocess
import sys
from typing import Callable, NamedTuple, Optional

if __package__:
    from . import check_links, m7, m7_cook_pilot
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import check_links
    import m7
    import m7_cook_pilot

PILOT = m7.D / "luau"
SURFACE = PILOT / "surface.sha256"
IDL = Path(__file__).resolve().with_name("luau_api_idl.toml")
LUAU_TYPES_DIR = Path(__file__).resolve().with_name("luau_types")
# The IDL is the only place that states the API version.
API_VERSION = re.search(r'^api_version = "([\d.]+)"', IDL.read_text(encoding="utf-8"), re.M).group(1)
# Members and events added after v5.0 name the minor version that added them.
V5_MINORS = tuple(f"5.{n}" for n in range(1, int(API_VERSION.partition(".")[2]) + 1))
D2 = m7.design_path("m7-d2-multi-actor-scenes.md")
D35 = m7.design_path("m7-d35-luau-scripting-unified-host-abi.md")
STATIC_EVENTS = {"Combat.on_parry_clash": "Events.parry_clash"}
QUEST_UPDATES = ("Quest.advance", "Quest.complete", "Quest.fail")
CLAIM_RESULTS = {"Mounts.mount": "Events.mount_result", "Mounts.dismount": "Events.mount_result",
                 "Ai.reserve_affordance": "Events.affordance_result"}
SCENE_CONTROLS = ("Stage.anim.start_scene", "Stage.anim.set_scene_tempo",
                  "Stage.anim.set_scene_intensity", "Stage.anim.stop_scene")
DOMAIN = re.compile(r"^\| `(\d+)` \| (?:\*\*)?`(sapphire\.\w+|Stage\.\w+|legacy_m6_flat)`")
V5_PROGRESSION_REDIRECTS = (
    ("Progression.evolve_entity", "Actor.evolve"),
    ("Progression.possess_entity", "Actor.possess"),
)


def _strip_toml_comment(line):
    """Strip an unquoted TOML comment while respecting basic and literal strings."""
    in_quote = None
    escaped = False
    for i, ch in enumerate(line):
        if in_quote == '"':
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == '"':
                in_quote = None
        elif in_quote == "'":
            if ch == "'":
                in_quote = None
        else:
            if ch in ('"', "'"):
                in_quote = ch
            elif ch == "#":
                return line[:i]
    return line


def _split_toml_items(text, line_no):
    """Split top-level comma-separated TOML array or inline-table items."""
    items, start, depth = [], 0, 0
    in_quote, escaped = None, False
    for i, ch in enumerate(text):
        if in_quote == '"':
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == '"':
                in_quote = None
        elif in_quote == "'":
            if ch == "'":
                in_quote = None
        else:
            if ch in ('"', "'"):
                in_quote = ch
            elif ch in "[{":
                depth += 1
            elif ch in "]}":
                depth -= 1
                if depth < 0:
                    raise ValueError(f"TOML line {line_no}: unexpected closing delimiter {ch!r}")
            elif ch == "," and depth == 0:
                piece = text[start:i].strip()
                if piece:
                    items.append(piece)
                start = i + 1
    if in_quote or depth != 0:
        raise ValueError(f"TOML line {line_no}: unclosed string or delimiter")
    tail = text[start:].strip()
    if tail:
        items.append(tail)
    return items


def _parse_toml_string(raw, line_no):
    if raw.startswith("'") and raw.endswith("'") and len(raw) >= 2:
        return raw[1:-1]
    if not (raw.startswith('"') and raw.endswith('"') and len(raw) >= 2):
        raise ValueError(f"TOML line {line_no}: invalid string {raw!r}")
    out, i, body = [], 0, raw[1:-1]
    escapes = {"n": "\n", "t": "\t", "r": "\r", "b": "\b", "f": "\f", '"': '"', "\\": "\\"}
    while i < len(body):
        ch = body[i]
        if ch != "\\":
            out.append(ch)
            i += 1
            continue
        i += 1
        if i >= len(body):
            raise ValueError(f"TOML line {line_no}: trailing backslash in string")
        esc = body[i]
        if esc in escapes:
            out.append(escapes[esc])
            i += 1
        elif esc == "u" and i + 5 <= len(body):
            out.append(chr(int(body[i + 1:i + 5], 16)))
            i += 5
        elif esc == "U" and i + 9 <= len(body):
            out.append(chr(int(body[i + 1:i + 9], 16)))
            i += 9
        else:
            raise ValueError(f"TOML line {line_no}: invalid escape \\{esc}")
    return "".join(out)


def _parse_toml_value(raw, line_no):
    raw = raw.strip()
    if not raw:
        raise ValueError(f"TOML line {line_no}: empty value")
    if raw[0] in ('"', "'"):
        return _parse_toml_string(raw, line_no)
    if raw == "true":
        return True
    if raw == "false":
        return False
    if raw.startswith("[") and raw.endswith("]"):
        inner = raw[1:-1].strip()
        return [_parse_toml_value(item, line_no) for item in _split_toml_items(inner, line_no)] if inner else []
    if raw.startswith("{") and raw.endswith("}"):
        inner = raw[1:-1].strip()
        table = {}
        if inner:
            for item in _split_toml_items(inner, line_no):
                k, sep, v = item.partition("=")
                if not sep:
                    raise ValueError(f"TOML line {line_no}: invalid inline table item {item!r}")
                key = _parse_toml_string(k.strip(), line_no) if k.strip()[:1] in ('"', "'") else k.strip()
                if key in table:
                    raise ValueError(f"TOML line {line_no}: duplicate inline key {key!r}")
                table[key] = _parse_toml_value(v, line_no)
        return table
    clean = raw.replace("_", "")
    if re.fullmatch(r"[+-]?0x[0-9a-fA-F]+", clean):
        return int(clean, 16)
    if re.fullmatch(r"[+-]?0o[0-7]+", clean):
        return int(clean, 8)
    if re.fullmatch(r"[+-]?0b[01]+", clean):
        return int(clean, 2)
    if re.fullmatch(r"[+-]?\d+", clean):
        return int(clean, 10)
    if re.fullmatch(r"[+-]?(?:\d+\.\d*|\d*\.\d+|\d+)(?:[eE][+-]?\d+)?", clean):
        return float(clean)
    raise ValueError(f"TOML line {line_no}: unsupported value {raw!r}")


def _load_toml(path):
    """Zero-dependency strict TOML subset parser compatible with Python 3.9+."""
    text = Path(path).read_text(encoding="utf-8")
    root = {}
    target = root
    lines = text.splitlines()
    i = 0
    while i < len(lines):
        line_no = i + 1
        line = _strip_toml_comment(lines[i]).strip()
        i += 1
        if not line:
            continue
        if line.startswith("[[") and line.endswith("]]"):
            path_keys = [k.strip() for k in line[2:-2].split(".")]
            if not all(re.fullmatch(r"[A-Za-z0-9_-]+", k) for k in path_keys):
                raise ValueError(f"TOML line {line_no}: invalid array-of-tables header {line!r}")
            node = root
            for k in path_keys[:-1]:
                node = node.setdefault(k, {})
            arr = node.setdefault(path_keys[-1], [])
            if not isinstance(arr, list):
                raise ValueError(f"TOML line {line_no}: {path_keys[-1]!r} is not an array of tables")
            entry = {}
            arr.append(entry)
            target = entry
            continue
        if line.startswith("[") and line.endswith("]"):
            path_keys = [k.strip() for k in line[1:-1].split(".")]
            if not all(re.fullmatch(r"[A-Za-z0-9_-]+", k) for k in path_keys):
                raise ValueError(f"TOML line {line_no}: invalid table header {line!r}")
            node = root
            for k in path_keys:
                node = node.setdefault(k, {})
                if not isinstance(node, dict):
                    raise ValueError(f"TOML line {line_no}: {k!r} is not a table")
            target = node
            continue
        key_part, sep, val_part = line.partition("=")
        if not sep:
            raise ValueError(f"TOML line {line_no}: expected key = value, got {line!r}")
        key = key_part.strip()
        if key[:1] in ('"', "'"):
            key = _parse_toml_string(key, line_no)
        elif not re.fullmatch(r"[A-Za-z0-9_-]+", key):
            raise ValueError(f"TOML line {line_no}: invalid key {key!r}")
        if key in target:
            raise ValueError(f"TOML line {line_no}: duplicate key {key!r}")
        val_raw = val_part.strip()
        # Accumulate multi-line arrays cleanly.
        if val_raw.startswith("["):
            while True:
                try:
                    _split_toml_items(val_raw[1:-1] if val_raw.endswith("]") else val_raw[1:], line_no)
                    if val_raw.endswith("]"):
                        break
                except ValueError:
                    pass
                if i >= len(lines):
                    raise ValueError(f"TOML line {line_no}: unclosed array")
                val_raw += " " + _strip_toml_comment(lines[i]).strip()
                i += 1
        target[key] = _parse_toml_value(val_raw, line_no)
    return root


load_toml = _load_toml


def load_idl(path=None):
    return _load_toml(IDL if path is None else path)


def _surface_groups(domains, members):
    """Project one domain at a time, independent of descriptions and line numbers."""
    def identity(fields, inherited=None):
        # Project each row once, keeping only overrides of the common fields.
        return {k: v for k, v in fields.items()
                if k not in {"source", "description", "migration_note", "event_note"}
                and (inherited is None or k not in inherited or v != inherited[k])}

    owners = {row["namespace"]: row for row in domains}
    by_owner = {name: {} for name in owners}
    for spelling, row in members.items():
        by_owner[row["namespace"]][spelling] = row
    for name, domain in owners.items():
        terms = by_owner.pop(name)
        group = dict(identity(domain), terms=terms)
        for spelling, row in terms.items():
            if "producer" in row:
                row = dict(row, producer=identity(row["producer"]))
            elif "canonical_member" in row:
                # Most terms add only their name. Check the entire remainder
                # before taking this path so a changed grant cannot disappear.
                inherited = row.copy()
                member = inherited.pop("canonical_member")
                if inherited == domain:
                    terms[spelling] = {"canonical_member": member}
                    continue
            terms[spelling] = identity(row, group)
        yield name, group


def surface_records(domains, members):
    return dict(_surface_groups(domains, members))


def _surface_line(namespace, records):
    data = json.dumps(records, sort_keys=True, separators=(",", ":")).encode("utf-8")
    return f"{sha256(data).hexdigest()}  {namespace}"


def surface_lines(groups):
    for namespace, records in sorted(groups.items()):
        yield _surface_line(namespace, records)


# At most one successful D35 parse lives between requests. Only this process
# writes and reads the in-memory copy. No serialized data comes from disk.
_last_inventory = None


def inventory(*, documents=None):
    """Reread both inputs. Reuse the parse only for identical source and provenance."""
    global _last_inventory
    text = D35.read_text(encoding="utf-8")
    identity = D35, m7.D, text.encode("utf-8")
    previous = _last_inventory
    if previous is not None and identity == previous[0]:
        actual, snapshot = previous[1:]
        del identity  # Drop the duplicate UTF-8 source before restoring the index.
    else:
        docs = {} if documents is None else documents
        try:
            index = _read_inventory(docs, text=text)
        except KeyError as error:
            raise ValueError(f"Missing D35 domain or referenced term {error}") from error
        blocks = docs[D35][1]
        del docs, text  # A caller requesting only the index needs no full Markdown copy.
        ordered = sorted(index[0], key=lambda row: row["namespace"])
        actual = [_surface_line(name, group) for name, group in _surface_groups(ordered, index[1])]
        snapshot = None
    expected = SURFACE.read_bytes().decode("ascii").splitlines()
    if actual != expected:
        changed = sorted({line.partition("  ")[2] for line in set(actual) ^ set(expected)})
        names = ", ".join(changed) or "entry order or repetition"
        raise ValueError(f"Unreviewed D35 discovery changes in {names}. "
                         "Inspect --review-surface --json before updating luau/surface.sha256")
    if snapshot is None:
        # Separate all caller-owned mutable records, including shared grants,
        # aliases and Luau fences, without retaining a second mutable index.
        _last_inventory = identity, actual, marshal.dumps((index, blocks))
    else:
        index, blocks = marshal.loads(snapshot)
        if documents is not None:
            documents[D35] = text, blocks
    return index


def _read_inventory(documents, *, text=None):
    """Read the domain rows and exact member index from the same D35 revision."""
    source = D35.relative_to(m7.D.parent)
    result = []
    migrations = []
    builder_migrations = []
    registrations = []
    bindings = []
    haptics = []
    subscriptions = []
    requirements = []
    in_requirements = False
    legacy = []
    in_checklist = False
    v5_event_bits = {}
    in_event_bits_table = False
    for line_no, line in enumerate(read_design(D35, documents, text=text), 1):
        if "`EventSubscriptionMask`:" in line:
            subscriptions.extend(re.findall(r"`bit (0|[1-9][0-9]{0,2}) = ([a-z][a-z0-9_]*)`", line))
        if not line.startswith("|"):
            in_requirements = in_checklist = in_event_bits_table = False
            if line.startswith("Call `Stage.input.play_haptic("):
                haptics.append((line_no, line))
            continue
        if line.startswith("| Bit Range | Domain Bank | Explicit Static Bit Assignments"):
            in_event_bits_table = True
            continue
        elif in_event_bits_table and line.startswith("| `"):
            cells = [s.strip() for s in m7.split_table_cells(line)]
            if len(cells) == 3:
                for segment in cells[2].split(";"):
                    rng = re.search(r"`(\d+)(?:\.\.=(\d+))?`", segment)
                    if not rng:
                        continue
                    lo = int(rng.group(1))
                    hi = int(rng.group(2)) if rng.group(2) is not None else lo
                    names_in_seg = re.findall(r"`([a-z][a-z0-9_]*)`", segment[rng.end():])
                    if len(names_in_seg) == hi - lo + 1 and hi < 224:
                        for offset, ev_name in enumerate(names_in_seg):
                            bit_num = lo + offset
                            if bit_num in v5_event_bits or ev_name in v5_event_bits.values():
                                raise ValueError(f"Duplicate v5 EventSubscriptionMask bit {bit_num} ({ev_name})")
                            v5_event_bits[bit_num] = ev_name
            continue
        if line.startswith("| Checked call | Required context | Author rule |"):
            in_requirements = True
        elif in_requirements and line.startswith("| `"):
            requirements.append(line)
        if line.startswith("| Flat `sapphire` entry or returned hook |"):
            in_checklist = True
        elif in_checklist and line.startswith("| `"):
            legacy.append((line_no, line))
        if line.startswith("| `Stage.events."):
            registrations.append((line_no, line))
        if line.startswith(("| `Stage.input.bind_action", "| `Stage.ui.bind_target")):
            bindings.append((line_no, line))
        if line.startswith("| `SAP009` |"):
            migrations.extend(re.findall(r"`([a-z]\w*)` → `([a-z]\w*)`", line))
        if line.startswith("| `SAP011` |"):
            old, _, new = line.partition(" → ")
            target = re.match(r"`(:\w+)\(`", new)
            if target:
                builder_migrations.extend((alias, target[1]) for alias in re.findall(r"`([.:]\w+)\(`", old))
        match = DOMAIN.match(line)
        if not match:
            continue
        bit, namespace = int(match[1]), match[2]
        cells = [s.strip() for s in m7.split_table_cells(line)]
        stage = namespace.startswith("Stage.")
        if len(cells) != (3 if stage else 5):
            raise ValueError(f"Unexpected D35 domain row width for {namespace}")
        aliases = re.findall(r"`([A-Z]\w*)`", cells[1])
        mode = {"Stage.define": "cook", "sapphire.define": "cook",
                "sapphire.test": "test", "Stage.debug": "dev",
                "Stage.profiler": "dev",
                "legacy_m6_flat": "legacy"}.get(namespace, "stage" if stage else "sim")
        description = " ".join(cells[2 if stage else 3:])
        if not stage:
            heading = {"sim": "Sim + `W4`", "cook": "**`--@cook` ONLY**",
                       "test": "**`--@test` / `IS_DEV`**", "legacy": "**`G1` LOCKED**"}[mode]
            if cells[2].split(" (", 1)[0] != heading:
                raise ValueError(f"Unexpected D35 mode for {namespace}")
        elif (("`--@cook` ONLY" in description) != (mode == "cook")
              or ("Dev-only" in description) != (mode == "dev")):
            raise ValueError(f"Unexpected D35 mode for {namespace}")
        description = re.sub(r"\[([^]]+)\]\([^)]+\)", r"\1", description)
        result.append(dict(namespace=namespace, modules=aliases or [namespace], mode=mode,
                           bank="stage" if stage else "sim", bit=bit,
                           wasm=(mode == "sim"), description=description.replace("**", ""),
                           source=f"{source}#L{line_no}"))
    for bank, width in (("sim", 32), ("stage", 24)):
        rows = [row for row in result if row["bank"] == bank]
        if [row["bit"] for row in rows] != list(range(width)):
            raise ValueError(f"Missing, duplicate or reordered {bank} domain")
    names = set()
    for row in result:
        aliases = {name.casefold() for name in (row["namespace"], *row["modules"])}
        if aliases & names:
            raise ValueError(f"Ambiguous owner for {row['namespace']}")
        names.update(aliases)
    domains = {row["namespace"]: row for row in result}
    members = {}
    for term, namespace, canonical in qualified_terms(result):
        row = domains[namespace].copy()
        row["canonical_member"] = canonical
        if term in members and members[term] != row:
            raise ValueError(f"Ambiguous owner for {term}")
        members[term] = row
    flow = domains["sapphire.flow"]
    for alias, target in builder_migrations:
        if alias in members or members.get(target) != dict(flow, canonical_member=target):
            raise ValueError(f"Invalid SAP011 redirect {alias} to {target}")
        members[alias] = dict(members[target], migration_target=target)
    # Fsm denotes StateMachine, never the other modules sharing Flow's bit.
    if "`Fsm` migration spelling" in flow["description"]:
        if "fsm" in names or "StateMachine" not in flow["modules"]:
            raise ValueError("Ambiguous Fsm migration spelling")
        members["fsm"] = dict(flow, migration_target="StateMachine")
        for term in tuple(members):
            if term.startswith("statemachine."):
                method = term.removeprefix("statemachine.")
                members[f"fsm.{method}"] = dict(members[term], migration_target=f"StateMachine.{method}")
    index_stage_bindings(domains, members, bindings)
    for alias, target in migrations:
        # SAP009 spells the verbs without owners. Require a unique declaration.
        owners = [module for row in result for module in row["modules"]
                  if f"{module.casefold()}.{target}" in members]
        if len(owners) != 1:
            raise ValueError(f"Expected one owner for SAP009 target {target}")
        canonical = f"{owners[0]}.{target}"
        row = members[canonical.casefold()]
        redirect = dict(row, migration_target=canonical)
        for key in {alias, f"{owners[0]}.{alias}", f"{row['namespace']}.{alias}"}:
            if key.casefold() in members:
                raise ValueError(f"Ambiguous SAP009 spelling {key}")
            members[key.casefold()] = redirect
    index_events(domains, members, subscriptions, v5_event_bits)
    index_stage_events(domains, members, registrations)
    # Register v5 Progression discovery redirects declared in D35.
    prog_desc = domains["sapphire.progression"]["description"]
    for alias, target in V5_PROGRESSION_REDIRECTS:
        if f"{alias} to {target}" in prog_desc:
            target_row = members.get(target.casefold())
            if not target_row or alias.casefold() in members:
                raise ValueError(f"Invalid v5 redirect {alias} to {target}")
            redirect = dict(target_row, migration_target=target)
            members[alias.casefold()] = redirect
            members[f"sapphire.progression.{alias.split('.', 1)[1]}"] = redirect
    index_call_contexts(domains, members, haptics)
    index_grants(domains, members)
    index_prerequisites(domains, members, requirements)
    index_legacy(domains["legacy_m6_flat"], members, legacy)
    return result, members


def catalog():
    return inventory()[0]


def index_legacy(domain, members, checklist):
    """Keep the M6 spelling and its migration advice on the legacy side of discovery."""
    source = D35.relative_to(m7.D.parent)
    keys = set()
    for line_no, line in checklist:
        old, new, note = [cell.strip() for cell in m7.split_table_cells(line)]
        names = re.findall(r"`([a-z]\w*)`", old)
        signatures = re.findall(r"`([^`]+)`", new)
        if not names or len(names) != len(signatures):
            raise ValueError(f"Invalid legacy mapping at D35 line {line_no}")
        for name, signature in zip(names, signatures):
            key = name if name.startswith("on_") else "sapphire." + name
            if key in keys or key in members:
                raise ValueError(f"Ambiguous legacy mapping for {key}")
            keys.add(key)
            target = signature.partition(" -> ")[0]
            if target.casefold() not in members:
                target = target.partition("(")[0]
            # A checklist mention cannot declare a removed v4 member or hook.
            if target.casefold() in members:
                members[key] = dict(domain, canonical_member=members[target.casefold()]["canonical_member"],
                                    migration_target=target, migration_signature=signature,
                                    migration_note=note, source=f"{source}#L{line_no}")
    if len(keys) != 24 or sum(key.startswith("on_") for key in keys) != 5:
        raise ValueError("Expected 19 M6 flat calls and 5 returned hooks in the D35 migration checklist")


def grant_list(names):
    if len(names) == 1:
        return names[0]
    return ", ".join(names[:-1]) + " and " + names[-1]


def index_call_contexts(domains, members, haptics):
    """Keep cook and profile prerequisites separate from runtime namespace bits."""
    save = domains["sapphire.save"]
    for verb in ("kv_get", "kv_set"):
        name = f"Save.{verb}"
        declaration = f"`--@capability(DesktopAAA)` `{verb}`"
        if verb == "kv_set":
            declaration += " (complete-input barrier)"
        if declaration not in save["description"]:
            raise ValueError(f"Missing D35 DesktopAAA requirement for {name}")
        for key in (name.casefold(), f"sapphire.save.{verb}"):
            if members.get(key) != dict(save, canonical_member=name):
                raise ValueError(f"Missing D35 declaration for {name}")
            members[key] = dict(members[key], grant_context="DesktopAAA key-value storage",
                                required_capability="DesktopAAA", complete_input_barrier=verb == "kv_set")

    # Check the documented example against the registration table. Other
    # cooked bindings can use different when signals and producer grants.
    name = "Stage.input.play_haptic"
    handler = "Stage.events.when"
    example = "Stage.events.craft_station_beat"
    signal = members.get(example.casefold())
    owner = domains["Stage.input"]
    if (len(haptics) != 1 or members.get(name.casefold()) != dict(owner, canonical_member=name)
            or not signal or signal.get("registration") != f"{handler}({example}, fn)"
            or members.get("stage.define.input_map", {}).get("mode") != "cook"):
        raise ValueError(f"Missing D35 binding dependency for {name}")
    line_no, line = haptics[0]
    mask = (1 << owner["bit"]) | sum(1 << grant["bit"] for grant in signal["required_grants"])
    if any(fragment not in line for fragment in (
            f"`{name}(key: HapticKey) -> SapphireError?` inside a newly released `{handler}` signal",
            f"`{example}` handler", f"`0x{mask:08X}` total here, event bit {signal['subscription_bit']})",
            "`Stage.define.input_map`")):
        raise ValueError(f"Inconsistent D35 binding for {name}")
    members[name.casefold()] = dict(
        members[name.casefold()], grant_context="a newly released signal matching the cooked haptic binding",
        requires_handler=handler, signal_example=example, literal_key_type="HapticKey",
        definition_dependencies=["Stage.define.input_map"], source=f"{D35.relative_to(m7.D.parent)}#L{line_no}")


def index_grants(domains, members):
    """Bind D35's contextual requirements to exact terms, never whole domains."""
    cases = (
        ("Actor filters", "sapphire.query", "sapphire.actor", (":filter_hostile", ":filter_alive")),
        ("Entity.pos(Actor)", "sapphire.entity", "sapphire.actor", ("Entity.pos", "sapphire.entity.pos")),
        ("D2 scene control", "Stage.events", "Stage.anim",
         ("Stage.events.sequence_ready", "Stage.events.scene_ack", *SCENE_CONTROLS)),
    )
    for context, first, second, terms in cases:
        if first not in domains or second not in domains:
            raise ValueError(f"Missing D35 grant domain for {context}")
        grants = [dict(namespace=name, bit=domains[name]["bit"]) for name in (first, second)]
        declaration = re.compile(re.escape(context) + r"`? requires? " + re.escape(f"`{first}` and `{second}`"))
        for term in terms:
            key = term.casefold()
            row = members.get(key)
            if (not row or row["namespace"] not in (first, second)
                    or ("registration" not in row and not declaration.search(row["description"]))
                    or ("registration" in row and row["required_grants"] != grants)
                    or row["mode"] != domains[first]["mode"] or row["mode"] != domains[second]["mode"]):
                raise ValueError(f"Missing or inconsistent D35 grant context for {term}")
            members[key] = dict(row, grant_context=context, required_grants=grants)
    # Accept this exact documented signature without parsing arbitrary calls.
    members["entity.pos(actor)"] = members["entity.pos"]

    # Contacts borrow the callback's receipt batch. They require all three
    # grants even though only the explicit callback subscribes to deliveries.
    foley = domains["Stage.foley"]
    handler = "Stage.events.tick_receipts"
    callback = members.get(handler.casefold())
    if not callback or callback.get("producer", {}).get("namespace") != "Stage.sim_read":
        raise ValueError(f"Missing Stage receipt producer for {handler}")
    # Both consent paths use the native receipt projection. Only an explicit
    # listener participates in the VM event mask.
    ui = domains["Stage.ui"]
    prompt_grants = [dict(namespace=row["namespace"], bit=row["bit"])
                     for row in (domains["Stage.sim_read"], ui, domains["Stage.events"])]
    prompt_mask = sum(1 << g["bit"] for g in prompt_grants)
    policy = ("Both consent forms require `Stage.ui`, `Stage.sim_read` and `Stage.events` "
              f"(`0x{prompt_mask:08X}`)")
    for term in ("Stage.ui.bind_consent_prompt", "Stage.ui.request_consent_dialog"):
        key = term.casefold()
        if members.get(key) != dict(ui, canonical_member=term) or policy not in ui["description"]:
            raise ValueError(f"Missing or inconsistent D35 grant context for {term}")
        members[key].update(grant_context="native consent prompt", required_grants=prompt_grants)
    members["stage.ui.request_consent_dialog"]["requires_handler"] = handler
    members["stage.ui.bind_consent_prompt"].update(
        declaration='Stage.ui.bind_consent_prompt("hierarchical_mandate")',
        grant_context="Stage.ui.bind_consent_prompt", namespace_mask=f"0x{prompt_mask:08X}")
    grants = [*callback["required_grants"],
              dict(namespace=foley["namespace"], bit=foley["bit"])]
    mask = sum(1 << grant["bit"] for grant in grants)
    if (members.get("stage.foley.contacts") != dict(foley, canonical_member="Stage.foley.contacts")
            or handler not in foley["description"]
            or f"`0x{mask:08X}`" not in foley["description"]):
        raise ValueError("Missing or inconsistent D35 grant context for Stage.foley.contacts")
    members["stage.foley.contacts"] = dict(members["stage.foley.contacts"], grant_context="borrowed receipt contacts",
                                           requires_handler=handler, required_grants=grants)

    # This static registration has the same prerequisites as its expansion.
    # Do not treat the other on_* declarations as event subscriptions.
    context = "Combat.on_parry_clash"
    combat = domains["sapphire.combat"]
    event = members.get(STATIC_EVENTS[context].casefold())
    if (not event or event.get("producer", {}).get("namespace") != combat["namespace"]
            or members.get("rule.when", {}).get("canonical_member") != "Rule.when"
            or members.get(":run") != dict(domains["sapphire.flow"], canonical_member=":run")):
        raise ValueError(f"Missing D35 expansion dependency for {context}")
    expansion = f"Rule.when({event['event']}):run(fn)"
    grants = event["rule_when_grants"]
    names = [f"`{grant['namespace']}`" for grant in grants]
    declaration = (f"At module scope `{context}(fn)` expands to `{expansion}` "
                   f"and requires {grant_list(names)}.")
    for key in (context.casefold(), "sapphire.combat.on_parry_clash"):
        if members.get(key) != dict(combat, canonical_member=context) or declaration not in combat["description"]:
            raise ValueError(f"Missing or inconsistent D35 grant context for {context}")
        members[key] = dict(members[key], grant_context=context, expansion=expansion, required_grants=grants)


def index_prerequisites(domains, members, requirements):
    """Read author-facing conditions once. Only explicit registrations consume event bits."""
    by_member = {}
    required = {"Quest.get": "definition", "Quest.start": "quest activation",
                **dict.fromkeys(QUEST_UPDATES, "quest occurrence"),
                **CLAIM_RESULTS,
                "Stage.ui.bind_objective": "released objective",
                "Actor.by_role": "scenario role",
                "Stage.ui.bind_panel": "released flag"}
    for line in requirements:
        cells = m7.split_table_cells(line)
        if len(cells) != 3:
            raise ValueError("Malformed D35 call requirement")
        signature, label, rule = (cell.strip() for cell in cells)
        match = re.fullmatch(r"`(([A-Za-z.]+\w*)\([^`]*\) -> [^`]+)`", signature)
        if not match:
            raise ValueError(f"Malformed D35 signature {signature}")
        signature, name = match.groups()
        label = label.strip("`")
        if required.pop(name, None) != label or not rule or name.casefold() not in members:
            raise ValueError(f"Missing or inconsistent D35 call requirement for {name}")
        details = dict(signature=signature, prerequisite=rule, grant_context=label)
        if name in QUEST_UPDATES or name == "Quest.start":
            if "complete confirmed inputs" not in rule:
                raise ValueError(f"Missing D35 input barrier for {name}")
            details["complete_input_barrier"] = True
        events = []
        if name in QUEST_UPDATES:
            # A terminal event can still retire a machine. Its objective
            # cannot be updated, even if the definition has restarted.
            events = ["Events.quest_started", "Events.objective_changed"]
            details["quest_events"] = events
        elif label.startswith("Events."):
            events = [label]
            details["requires_result"] = label
        for event in events:
            signal = members[event.casefold()]
            if signal["producer"]["namespace"] != members[name.casefold()]["namespace"]:
                raise ValueError(f"Wrong D35 producer for {name}")
            details["required_grants"] = signal["rule_when_grants"]
        if name in ("Stage.ui.bind_objective", "Stage.ui.bind_panel"):
            ui = domains["Stage.ui"]
            binding = name.rsplit(".", 1)[1]
            if f"For `{binding}` require `Stage.ui` and `Stage.sim_read` (`0x00000021`)" not in ui["description"]:
                raise ValueError(f"Missing D35 HUD grants for {name}")
            details["required_grants"] = [dict(namespace=k, bit=domains[k]["bit"])
                                          for k in ("Stage.sim_read", "Stage.ui")]
            if name == "Stage.ui.bind_objective":
                details["definition_dependencies"] = ["Define.quest", "Stage.define.ui"]
        by_member[name] = details
    if required:
        raise ValueError(f"Missing D35 call requirements for {sorted(required)}")
    # Apply all requirements to canonical names and their aliases in one pass.
    for spelling, row in members.items():
        if details := by_member.get(row.get("canonical_member")):
            members[spelling] = dict(row, **details)


def qualified_terms(rows):
    """Index explicit code names, keeping event names separate from their producers."""
    declaration = re.compile(r"(?:(\w+(?:\.\w+)*)([.:]))?([a-z]\w*)(?:\(|$)")
    for row in rows:
        owner = row["modules"][0]
        modules = {value.casefold() for value in row["modules"]}
        namespace = row["namespace"]
        prefix = namespace.casefold() + "."
        builder = namespace in ("sapphire.query", "sapphire.flow")
        aliases = {}
        description = row["description"]
        if row["mode"] == "sim":
            description = description.partition("hooks:")[0]
        elif row["mode"] == "stage":
            description = description.partition("Discovery redirects:")[0]
        for fragment in re.findall(r"`([^`]+)`", description):
            # Builders use receiver syntax, in separate fragments or chained
            # after Rule.when(...). They have no static module or IDL alias.
            if builder:
                for method in re.findall(r"(?:^|\))(:[a-z]\w*)(?=\(|$)", fragment):
                    yield method, namespace, method
            # Avoid backtracking through the optional owner for bare names.
            if fragment.isascii() and fragment[0].islower() and fragment.isidentifier():
                module, separator, name = None, ".", fragment
            # Multi-module rows spell out the secondary module in the table.
            elif match := declaration.match(fragment):
                module, separator, name = match.groups()
            else:
                continue
            if module == "Events":
                # The Events row cites a sample signal. Only its producer
                # declares the key. Never fall back to an unqualified grant.
                continue
            if module and not (module == "t" and row["mode"] == "test") and module.casefold() not in modules:
                continue
            canonical = (module or owner) + (separator or ".") + name
            term = canonical.casefold()
            yield term, namespace, canonical
            alias = prefix + name
            if alias != term:
                previous = aliases.get(alias, canonical)
                aliases[alias] = canonical if previous == canonical else None
        # Multiple references to Entity.pos are fine. Timeline.start and
        # StateMachine.start cannot share a single exact IDL spelling.
        for alias, canonical in aliases.items():
            if canonical is not None:
                yield alias, namespace, canonical


def index_events(domains, members, subscriptions, v5_event_bits=None):
    """Route Sim hooks through Events, retaining the source and grant of each producer."""
    events = domains["sapphire.events"]
    flow = domains["sapphire.flow"]
    subscribed = {}
    name_to_bit = {name: bit for bit, name in (v5_event_bits or {}).items()}
    for producer in domains.values():
        if producer["mode"] != "sim":
            continue
        description, marker, hooks = producer["description"].partition("hooks:")
        grants = [dict(namespace=row["namespace"], bit=row["bit"])
                  for row in (flow, events, producer)]
        owner = dict(grants[-1], module=producer["modules"][0], source=producer["source"])
        for hook in re.split(r"[,/]", hooks) if marker else ():
            # Consume the whole entry so a malformed bit or missing separator
            # cannot silently turn a numbered hook into an unnumbered one.
            match = re.fullmatch(
                r"`([a-z][a-z0-9_]*)`(?: \((?:(full `FactId`)(?:, bit `(0|[1-9][0-9]{0,2})`)?|bit `(0|[1-9][0-9]{0,2})`)\))?",
                hook.strip())
            if not match:
                raise ValueError(f"Invalid Sim hook or subscription bit in {producer['namespace']}: {hook!r}")
            name, note, bit_a, bit_b = match.groups()
            bit = bit_a or bit_b
            event = f"Events.{name}"
            if event.casefold() in members:
                raise ValueError(f"Duplicate producer for {event}")
            inline_bit = int(bit) if bit else None
            if inline_bit is not None:
                if inline_bit in subscribed or inline_bit >= 224:
                    raise ValueError(f"Invalid engine subscription bit {inline_bit}")
                subscribed[inline_bit] = name
                if name in name_to_bit and name_to_bit[name] != inline_bit:
                    raise ValueError(f"Conflicting subscription bit for {event}: {inline_bit} vs {name_to_bit[name]}")
            subscription = inline_bit if inline_bit is not None else name_to_bit.get(name)
            if subscription is not None and subscription >= 224:
                raise ValueError(f"Invalid engine subscription bit {subscription}")
            domain_alias = f"Events.{owner['module']}.{name}"
            row = dict(events, canonical_member=event, event=event, domain_alias=domain_alias,
                       producer=owner, rule_when_grants=grants, subscription_bit=subscription)
            if note:
                row["event_note"] = note
            members[event.casefold()] = members[f"sapphire.events.{name}"] = row
            members[domain_alias.casefold()] = row
        for target, alias in re.findall(r"`(Events\.\w+)`, migration spelling `Events\.(\w+)`", description):
            row = members.get(target.casefold())
            if not row or row.get("producer", {}).get("namespace") != producer["namespace"]:
                raise ValueError(f"Missing event producer for {target}")
            if f"events.{alias}" in members:
                raise ValueError(f"Ambiguous migration spelling Events.{alias}")
            redirect = dict(row, migration_target=target)
            members[f"events.{alias}"] = members[f"sapphire.events.{alias}"] = redirect
    if len(subscriptions) < 3 or len(subscribed) != len(subscriptions) or subscribed != {int(b): n for b, n in subscriptions}:
        raise ValueError("Sim subscription bits disagree with D35's EventSubscriptionMask")
    if v5_event_bits:
        missing = [r["event"] for k, r in members.items()
                   if r.get("event", "").casefold() == k and r["mode"] == "sim"
                   and "migration_target" not in r and r["subscription_bit"] is None]
        if missing:
            raise ValueError(f"Sim events missing EventSubscriptionMask bit assignment: {missing}")


def index_stage_events(domains, members, registrations):
    """Validate the Stage registration table against the domain inventory."""
    events = domains["Stage.events"]
    pending = {key for key, row in members.items() if row["namespace"] == events["namespace"]}
    if "stage.events.when" not in pending:
        raise ValueError("Missing Stage.events.when")
    pending.remove("stage.events.when")
    bits = set()
    for line_no, line in registrations:
        match = re.fullmatch(
            r"\| `(Stage\.events\.(?:when\(Stage\.events\.([a-z_]\w*), fn\)|([a-z_]\w*)\(fn\)))`"
            r" \| `(\d+)` \| `(Stage\.\w+)` \| `(0x[0-9A-F]{8})` \| (.+) \|", line)
        if not match:
            raise ValueError(f"Invalid Stage registration at D35 line {line_no}")
        registration, signal, direct, bit, namespace, mask, note = match.groups()
        note = re.sub(r"\[([^]]+)\]\([^)]+\)", r"\1", note)
        event = f"Stage.events.{signal or direct}"
        key = event.casefold()
        if key not in pending:
            raise ValueError(f"Unknown or duplicate Stage registration for {event}")
        pending.remove(key)
        bit = int(bit)
        if bit >= 32 or bit in bits:
            raise ValueError(f"Invalid Stage subscription bit {bit}")
        bits.add(bit)
        producer = domains.get(namespace)
        if (not producer or producer["mode"] != "stage"
                or int(mask, 16) != (1 << events["bit"] | 1 << producer["bit"])):
            raise ValueError(f"Invalid Stage producer or grant mask for {event}")
        grants = [dict(namespace=name, bit=domains[name]["bit"])
                  for name in dict.fromkeys((events["namespace"], namespace))]
        owner = dict(grants[-1], module=namespace, source=producer["source"])
        members[key] = dict(events, canonical_member=event, event=event, producer=owner, registration=registration,
                            grant_context=registration, required_grants=grants, subscription_bit=bit,
                            event_note=note, source=f"{D35.relative_to(m7.D.parent)}#L{line_no}")
    if pending:
        raise ValueError(f"Missing Stage registration for {sorted(pending)}")
    for producer in domains.values():
        redirects = producer["description"].partition("Discovery redirects:")[2]
        for alias, signal in re.findall(r"`(Stage\.\w+\.(\w+))`", redirects):
            row = members.get(f"stage.events.{signal}")
            if (alias.casefold() in members or not alias.startswith(producer["namespace"] + ".")
                    or not row or row.get("producer", {}).get("namespace") != producer["namespace"]):
                raise ValueError(f"Invalid Stage redirect {alias}")
            members[alias.casefold()] = dict(row, migration_target=row["event"])


def index_stage_bindings(domains, members, bindings):
    """Validate the D35 selector, example and Stage grants as a single declaration."""
    target, action = "Stage.ui.bind_target", "Stage.input.bind_action"
    expected = {
        f"{target}(prompt)": "Stage.input.action_glyph",
        f"{action}(project_action)": action,  # static routing only, no callable emitter
        f"{action}(send_coop_action)": "Stage.input.send_coop_action",
        f"{action}(request_skip_vote)": "Stage.cinema.request_skip_vote",
        f"{action}(request_line_skip)": "Stage.narrative.request_line_skip",
    }
    selectors = {target: [], action: []}
    for line_no, line in bindings:
        match = re.fullmatch(
            r'\| `((Stage\.\w+\.\w+)\((\w+)\))` \| `(0x[0-9A-F]{8})` \| '
            r'`(\2\("\w+", \{([^{}]+)\}\))` \|', line)
        if not match:
            raise ValueError(f"Invalid Stage binding at D35 line {line_no}")
        selector, member, op, mask, declaration, fields = match.groups()
        dependency = expected.pop(selector, None)
        if not dependency:
            raise ValueError(f"Unknown or duplicate Stage binding {selector}")
        if member == target:
            shape = r'prompt = "\w+"'
        else:
            shape = f'op = "{op}"'
            if op == "send_coop_action":
                shape += r', key = "\w+", variant = "\w+"'
        if not re.fullmatch(shape, fields):
            raise ValueError(f"Inconsistent Stage binding declaration for {selector}")
        # The descriptor needs the named operation's grant, even with no VM listener.
        grants = []
        for name in (member, dependency):
            owner = domains.get(name.rsplit(".", 1)[0])
            if (not owner or owner["mode"] != "stage"
                    or members.get(name.casefold()) != dict(owner, canonical_member=name)):
                raise ValueError(f"Missing Stage binding dependency {name}")
            grant = dict(namespace=owner["namespace"], bit=owner["bit"])
            if grant not in grants:
                grants.append(grant)
        if sum(1 << grant["bit"] for grant in grants) != int(mask, 16):
            raise ValueError(f"Invalid Stage binding mask for {selector}")
        definitions = ["Stage.define.input_map"]
        if member == target:
            definitions.insert(0, "Stage.define.ui")
        for name in definitions:
            if members.get(name.casefold(), {}).get("mode") != "cook":
                raise ValueError(f"Missing Stage binding definition {name}")
        selectors[member].append(selector)
        members[selector.casefold()] = dict(
            members[member.casefold()], grant_context=selector, canonical_member=member,
            declaration=declaration, required_grants=grants, namespace_mask=mask,
            definition_dependencies=definitions, source=f"{D35.relative_to(m7.D.parent)}#L{line_no}")
    if expected:
        raise ValueError(f"Missing Stage binding selectors {sorted(expected)}")
    for member, choices in selectors.items():
        key = member.casefold()
        members[key] = dict(members[key], grant_selectors=choices, selector_required=member == action)
    members[target.casefold()].update(grant_context="target fields without prompt",
                                      definition_dependencies=["Stage.define.ui"])
    # The prompt descriptor above resolves the same cooked action as a
    # direct glyph read. Only the descriptor needs a UI target.
    members["stage.input.action_glyph"].update(grant_context="a cooked action in the focused local context",
                                               literal_key_type="ActionKey",
                                               definition_dependencies=["Stage.define.input_map"])
    # Direct requests are valid only inside this callback. The named-call
    # estimate counts the registration only when the caller lists it.
    for name in ("Stage.input.submit_intent", "Stage.input.send_coop_action",
                 "Stage.cinema.request_skip_vote", "Stage.narrative.request_line_skip", "Stage.photo.enter"):
        key = name.casefold()
        if key not in members:
            raise ValueError(f"Missing Stage UI request {name}")
        members[key] = dict(members[key], grant_context="direct UI request",
                            requires_handler="Stage.events.frame_ui", definition_dependencies=["Stage.define.ui"])


def one_typo(left, right):
    """One missing, extra, substituted or transposed character, after case folding."""
    if len(left) > len(right):
        left, right = right, left
    if len(right) - len(left) > 1:
        return False
    i = next((i for i, (a, b) in enumerate(zip(left, right)) if a != b), len(left))
    if len(left) < len(right):
        return left[i:] == right[i+1:]
    return i < len(left) and (left[i+1:] == right[i+1:] or
                              left[i:i+2] == right[i:i+2][::-1] and left[i+2:] == right[i+2:])


def canonical_members(members):
    """Drop redirects, IDL aliases and lookup selectors. Keep the exact public case."""
    names = {row["canonical_member"] for row in members.values() if "migration_target" not in row}
    for name in sorted(names):
        row = members.get(name.casefold())
        if not row or row.get("canonical_member") != name or "migration_target" in row:
            raise ValueError(f"Missing canonical entry for {name}")
        yield row


def _spellings(members, mode):
    """Keep exact IDL alternatives separate from public receivers."""
    receivers, aliases = defaultdict(list), defaultdict(list)
    for term, row in members.items():
        if (mode and row["mode"] != mode) or "migration_target" in row:
            continue
        canonical = row["canonical_member"]
        if term != canonical.casefold():
            continue
        prefix, separator, name = term.rpartition(":" if ":" in term else ".")
        entry = name, canonical
        receivers[prefix + separator].append(entry)
        if "." in prefix:
            # Also cover a missing second dot, e.g. Stage.uibind_target.
            root, _, rest = term.partition(".")
            receivers[root + "."].append((rest, canonical))
        if separator == ".":
            aliases[row["namespace"].casefold()].append(entry)
    return receivers, aliases


def _matching_spellings(verb, candidates, members):
    """Prefer exact names. Allow a missing past-tense ending only for events."""
    exact, near = set(), set()
    for name, canonical in candidates:
        if name == verb:
            exact.add(canonical)
        elif len(verb) >= 4 and (one_typo(verb, name) or
                                 name == verb + "ed" and "event" in members[canonical.casefold()]):
            near.add(canonical)
    return exact or near


def when_key_error(name, members, mode):
    """Validate the event slot before general lookup can suggest a command."""
    when, owner = ("Rule.when", "Events") if mode == "sim" else ("Stage.events.when", "Stage.events")
    key = name.casefold()
    receiver, _, verb = key.rpartition(".")

    def allowed(row):
        return ("event" in row and row["mode"] == mode and
                (mode == "sim" or row["registration"].startswith(when + "(")))

    row = members.get(key, {})
    if allowed(row) and name in (row["event"], row.get("domain_alias")) and "migration_target" not in row:
        return None

    def candidates():
        for term, row in members.items():
            if not allowed(row) or term != row["event"].casefold():
                continue
            producer = row["producer"]
            module = producer["module"].casefold()
            prefix, _, signal = term.rpartition(".")
            if receiver in (module, producer["namespace"].casefold()):
                # Quest.completed omits the producer prefix in quest_completed.
                if signal.startswith(module + "_"):
                    yield signal.removeprefix(module + "_"), row["event"]
            elif receiver != prefix:
                continue
            yield signal, row["event"]

    hints = {row["event"]} if allowed(row) else _matching_spellings(verb, candidates(), members)
    if len(hints) == 1:
        advice = f"Check {hints.pop()}."
    else:
        advice = f"Browse keys with python3 -ISB designs/tools/m7_api.py --members {owner}"
    return f"Expected an event key for {when}, got {name!r}. {advice}"


def spelling_hints(key, members, mode, *, spellings=None):
    """Suggest only public spellings under an exact receiver. Never resolve a grant."""
    match = re.fullmatch(r"((?:[a-z]\w*\.){1,2}|(?:[a-z]\w*)?:)([a-z]\w*)", key, re.ASCII)
    if not match:
        return []
    owner, verb = match.groups()
    receivers, aliases = spellings if spellings is not None else _spellings(members, mode)
    # IDL domains shared by multiple modules (e.g. sapphire.flow.start)
    # can have several exact verbs. Show them without adding an alias.
    exact = [canonical for name, canonical in aliases.get(owner[:-1], ()) if verb == name]
    if exact:
        return sorted(exact)[:3]
    return sorted(_matching_spellings(verb, receivers.get(owner, ()), members))[:3]


def search(query="", mode=None, *, hints=None):
    """A single lookup observes a fresh, validated design snapshot."""
    suggestions = [] if hints is not None else None
    result, = search_many([query], mode, hints=suggestions)
    if hints is not None:
        hints.extend(suggestions[0])
    yield from result["results"]


def _copy_json(value):
    """Detach the lists and objects in an acyclic discovery response."""
    if type(value) is dict:
        return {key: _copy_json(item) for key, item in value.items()}
    if type(value) is list:
        return [_copy_json(item) for item in value]
    return value


def search_many(queries, mode=None, *, hints=None):
    """Return ordered query/results pairs, appending one optional hint list per query on success."""
    reports = _search_reports(queries, mode, hints)
    # The API hands out independent mutable results. CLI output can borrow
    # the validated snapshot directly, including repeated starter sites.
    if len(reports) > 1:
        for i, report in enumerate(reports):
            reports[i] = _copy_json(report)
    return reports


def _search_reports(queries, mode, hints):
    documents = {}
    rows, members = inventory(documents=documents)
    lookup = _Lookup(rows, members, mode)
    reports, pending, suggestions = [], {}, []
    for query in queries:
        nearby = [] if hints is not None else None
        results = lookup.find(query, nearby)
        if hints is not None:
            suggestions.append(nearby)
        reports.append(dict(query=query, results=results))
        for row in results:
            if "canonical_member" in row:
                if row.get("event") in CLAIM_RESULTS.values():
                    row["keyed_result"] = keyed_result_hint(row)
                # A specific selector must never inherit a default binding's examples.
                name = row["grant_context"] if "declaration" in row else row["canonical_member"]
                # Legacy discovery rows keep their v1 mode and grants. Their
                # examples illustrate the v4 replacement, including selectors.
                mode_for_site = row["mode"]
                if mode_for_site == "legacy":
                    target = members[row["migration_target"].casefold()]
                    mode_for_site = target["mode"]
                    if "declaration" in target:
                        name = target["grant_context"]
                pending.setdefault((mode_for_site, name), []).append(row)
    if pending:
        attach_examples(pending, (rows, members), documents)
    if hints is not None:
        hints.extend(suggestions)
    return reports


class _Lookup:
    """Build the two optional indexes only on demand, within one verified batch."""

    def __init__(self, rows, members, mode):
        self.rows = rows
        self.members = members
        self.mode = mode
        self.owners = {name.casefold(): row for row in rows
                       for name in (row["namespace"], *row["modules"])}

    @cached_property
    def spellings(self):
        return _spellings(self.members, self.mode)

    @cached_property
    def corpus(self):
        return [(row, " ".join([row["namespace"], *row["modules"], row["description"]]).casefold())
                for row in self.rows if not self.mode or row["mode"] == self.mode]

    def producer_hint(self, key):
        """On an exact producer-qualified miss, suggest the public event key."""
        owner, _, verb = key.rpartition(".")
        domain = self.owners.get(owner)
        if not domain or (self.mode and domain["mode"] != self.mode):
            return None
        prefix = {"sim": "events.", "stage": "stage.events."}.get(domain["mode"])
        if not prefix:
            return None
        row = self.members.get(prefix + verb)
        if not row or "event" not in row or "migration_target" in row:
            return None
        # A sibling module sharing the producer's namespace is not the producer.
        producer = row["producer"]
        if owner in (producer["module"].casefold(), producer["namespace"].casefold()):
            return row["event"]
        return None

    def find(self, query, hints):
        key = query.strip().casefold()
        if key in self.owners:
            row = self.owners[key]
            return [row] if not self.mode or row["mode"] == self.mode else []
        qualified = key if key.endswith(")()") else key.removesuffix("()")
        if "." in key or ":" in key or qualified in self.members:
            # Never degrade a misspelled owner or partial member to full text.
            row = self.members.get(qualified)
            if not row and hints is not None:
                event = self.producer_hint(qualified)
                if event:
                    hints.append(event)
                else:
                    hints.extend(spelling_hints(qualified, self.members, self.mode, spellings=self.spellings))
            return [dict(row)] if row and (not self.mode or row["mode"] == self.mode) else []
        terms = re.findall(r"\w+", key)
        if not terms:
            return [] if key else [row for row in self.rows if not self.mode or row["mode"] == self.mode]
        first, *rest = terms
        return [row for row, text in self.corpus
                if first in text and (not rest or all(word in text for word in rest))]


def grant_member(name, members, mode, *, hint_cache=None):
    """Require a public Luau spelling, even though discovery folds case and indexes IDL aliases."""
    key = name.casefold()
    row = members.get(key)
    if row:
        if "migration_target" in row:
            raise ValueError(f"Migrate {name} to {row['migration_target']}")
        canonical = (row["grant_context"] if key == row.get("grant_context", "").casefold()
                     else row["canonical_member"])
        if name == canonical or (name == row.get("domain_alias") and "event" in row):
            if row["mode"] != mode:
                raise ValueError(f"{name} belongs to {row['mode']} mode, incompatible with --mode {mode}")
            if row.get("selector_required"):
                raise ValueError(f"{name} needs a route. Choose one of {', '.join(row['grant_selectors'])}")
            return row
    if row:
        suggestions = [canonical] if row["mode"] == mode else []
    else:
        # A batch may retain suggestions' source index for its own snapshot.
        # Only exact membership above can accept a grant.
        spellings = None
        if hint_cache is not None:
            if mode not in hint_cache:
                hint_cache[mode] = _spellings(members, mode)
            spellings = hint_cache[mode]
        suggestions = spelling_hints(key, members, mode, spellings=spellings)
    hint = " Check " + ", ".join(suggestions) + "." if suggestions else ""
    raise ValueError(f"Expected an exact Luau member name, got {name!r}.{hint} Try --find for discovery.")


def estimate_grants(names, mode, *, index=None):
    """Estimate only the supplied members, including D35's documented contexts."""
    if mode not in ("sim", "stage"):
        raise ValueError("--grants requires --mode sim or --mode stage")
    if not names:
        raise ValueError("--grants requires at least one member")
    rows, members = index if index is not None else inventory()
    reasons, contexts, subscriptions = {}, [], {}
    for name in sorted(set(names)):
        row = grant_member(name, members, mode)
        for grant in (row, *row.get("required_grants", []), *row.get("rule_when_grants", [])):
            reasons.setdefault(grant["namespace"], set()).add(name)
        event = row
        if "grant_context" in row and row["grant_context"] != row.get("registration"):
            context = dict(member=name, grant_context=row["grant_context"])
            if "definition_dependencies" in row or "required_capability" in row:
                context["source"] = row["source"]
            for field in ("definition_dependencies", "declaration", "requires_handler", "signal_example",
                          "literal_key_type", "required_capability", "complete_input_barrier",
                          "signature", "prerequisite", "requires_result", "quest_events"):
                if field in row:
                    context[field] = row[field]
            if "expansion" in row:
                context["expansion"] = row["expansion"]
                event = members[STATIC_EVENTS[row["grant_context"]].casefold()]
            contexts.append(context)
        if "event" in event:
            subscription = subscriptions.setdefault(event["event"], dict(
                event=event["event"], producer=event["producer"],
                subscription_bit=event["subscription_bit"], members=[]))
            subscription["members"].append(name)
            if mode == "stage":
                subscription["registration"] = event["registration"]
            elif event["event"] in CLAIM_RESULTS.values():
                subscription["keyed_result"] = keyed_result_hint(event)

    grants = []
    mask = 0
    for row in rows:  # D35 inventory is validated in bit order within each bank.
        namespace = row["namespace"]
        if namespace in reasons:
            if row["mode"] != mode:
                raise ValueError(f"Incompatible {namespace} dependency for --mode {mode}")
            grants.append(dict(namespace=namespace, bit=row["bit"], source=row["source"],
                               members=sorted(reasons[namespace])))
            mask |= 1 << row["bit"]
    combined = mask << 32 if mode == "stage" else mask
    report = dict(scope="Estimate for named calls only", mode=mode,
                  namespace_mask=f"0x{mask:08X}", combined_mask=f"0x{combined:016X}",
                  grants=grants, contexts=contexts,
                  subscriptions=[subscriptions[key] for key in sorted(subscriptions)])
    if mode == "stage":
        stage_mask = sum(1 << s["subscription_bit"] for s in subscriptions.values())
        report["stage_event_mask"] = f"0x{stage_mask:016X}"
    return report


def print_binding(context, handlers=()):
    if "prerequisite" in context:
        print(f"  {context['signature']}")
        print(f"  {context['prerequisite']}")
        if "quest_events" in context:
            events = context["quest_events"]
            print(f"  Use :confirmed_only() on a matching {' or '.join(events)} handler.")
            if not any(event in handlers for event in events):
                print("  List the signal separately in --grants.")
        if "requires_result" in context:
            print(f"  Required result {context['requires_result']} with the same literal key")
    if "declaration" in context:
        label = "Luau declaration example" if context.get("declaration_is_example") else "Luau declaration"
        print(f"  {label} {context['declaration']}")
    if "required_capability" in context:
        print(f"  Requires --@capability({context['required_capability']}) in the SDK. "
              "The pilot does not verify profile access.")
        if context["complete_input_barrier"]:
            print("  Writes publish only at complete-input commit.")
    if "signal_example" in context:
        print(f"  Use one literal {context['literal_key_type']} inside {context['requires_handler']} "
              "on a newly released signal. The pilot cannot verify the cooked key and signal pair.")
        if context["requires_handler"] not in handlers:
            print(f"  List the signal separately in --grants, for example {context['signal_example']}.")
    elif "literal_key_type" in context:
        print(f"  Use one literal {context['literal_key_type']}. The pilot cannot verify the cooked key.")
    elif "requires_handler" in context:
        handler = context["requires_handler"]
        hint = "" if handler in handlers else " List the handler separately in --grants."
        prerequisite = "a native UI activation" if handler == "Stage.events.frame_ui" else "a borrowed receipt batch"
        print(f"  Requires {prerequisite} inside {handler}.{hint}")
    if "definition_dependencies" in context:
        print(f"  Cook separately with {grant_list(context['definition_dependencies'])}")


def registration_hint(row):
    """Never suggest an unkeyed result subscription in a name-only estimate."""
    event = row["event"]
    if event in CLAIM_RESULTS.values():
        return f"Rule.when on {event} with the request's literal key"
    return row.get("registration", f"Rule.when({event})")


def keyed_result_hint(row):
    """Keep owner browsing, exact discovery and subscription estimates in agreement."""
    commands = " or ".join(command for command, event in CLAIM_RESULTS.items() if event == row["event"])
    return (f"For {commands}, register exactly one {registration_hint(row)} on the issuing scope. "
            f"Omit :where and :cooldown. Branch inside :run. See {D35.relative_to(m7.D.parent)}#claim-results.")


def print_estimate(report):
    print(f"{report['scope']} ({report['mode']})")
    print(f"Namespace mask {report['namespace_mask']}    Combined mask {report['combined_mask']}")
    if "stage_event_mask" in report:
        print(f"StageEventMask {report['stage_event_mask']}")
    for grant in report["grants"]:
        print(f"  {grant['namespace']} (bit {grant['bit']}) for {', '.join(grant['members'])}")
    handlers = {item["event"] for item in report["subscriptions"]}
    if any(item.get("registration", "").startswith("Stage.events.when(") for item in report["subscriptions"]):
        handlers.add("Stage.events.when")
    for context in report["contexts"]:
        if "expansion" in context:
            print(f"  {context['member']} expands to {context['expansion']}")
        elif "literal_key_type" in context or "required_capability" in context or "prerequisite" in context:
            print(f"  Requirements for {context['member']}")
        elif "declaration" not in context:
            print(f"  Assuming {context['grant_context']} for {context['member']}")
        print_binding(context, handlers)
    for event in report["subscriptions"]:
        bit = event["subscription_bit"]
        if "keyed_result" in event:
            print("  " + event["keyed_result"])
        registration = event["event"] if "keyed_result" in event else registration_hint(event)
        print(f"  {registration} from {event['producer']['module']}, "
              f"subscription bit {bit if bit is not None else 'unassigned'}")


def starter(name, *, blocks=None):
    spec = STARTERS.get(name) or V5_STARTERS[name]  # STARTERS can hold a replacement in a test.
    if spec.select:
        snippets = blocks[spec.source] if blocks is not None else luau_blocks(spec.source)
        text = spec.select(snippets)
        # The identifiers used to locate D35 fences must be real call sites.
        # Checking the raw substring alone would also accept a quoted copy.
        if name in FENCE_CALLS:
            call = FENCE_CALLS[name]
            start = text.find(call)
            if (start < 0 or text.count(call) != 1 or not starter_code(text).startswith(call, start)
                    or (start and text[start - 1] not in " \t\n")):
                raise ValueError(f"Expected one direct {call[:-1]} call in {name}")
    else:
        text = spec.source.read_text(encoding="utf-8")
    header = f"--!strict\n--@{spec.mode}\n"
    # The published examples must demonstrate live calls. A comment or
    # quoted copy of a removed guard must not certify the exported script.
    if name == "atomic" and (not text.startswith(header) or starter_code(text).count(":atomic()") != 1):
        raise ValueError("Expected one strict atomic Knell example")
    if not text.startswith(header) or not text[len(header):].strip():
        raise ValueError(f"Expected a strict {spec.mode} script for {name} in {spec.source}")
    if "\0" in text or re.search(r"--(?:!|@(?!(?:grants|job)\b))", text[len(header):]):
        raise ValueError(f"Unexpected NUL or extra directive in {name}")
    # Pin the published Knell idiom. Its final early return has no observable
    # side effect in the VM. General error-flow analysis belongs to SDK SAP013.
    if name == "sim":
        code = starter_code(text)
        if (code.count("local err = Tx.run(function(tx)") != 1 or
                not code.rstrip().endswith("        end)\n        if err then return end\n    end)")):
            raise ValueError("Knell must check the outer Tx.run result")
    if name == "whistle" and not text.rstrip().endswith(
            '        local err = World.set_flag("signal_heard", true)\n        if err then return end\n    end)'):
        raise ValueError("Whistle must check the flag result")
    if name == "ward" and not starter_code(text).rstrip().endswith("    if err then return end\nend)"):
        raise ValueError("Ward must check the flag result")
    if name in ("ward_order", "ward_panel"):
        code = starter_code(text)
        calls = ("Stage.ui.bind_panel(",)
        if name == "ward_order":
            calls = ("Rule.when(Events.beat)", ":atomic()", "Actor.by_role(", "Actor.is_alive(",
                     "Combat.force_move(", "World.set_flag(")
        for call in calls:
            if code.count(call) != 1:
                raise ValueError(f"Expected one direct {call} in {name}")
    if name == "saddle":
        # A grant estimate cannot distinguish a subscription for another
        # request. Pin the matching site before exporting the fixed lesson.
        code = starter_code(text)
        registration = 'Rule.when(Events.mount_result, {key = "take_saddle"}):run(function(ev)'
        site = re.search(r"^Rule\.when\(Events\.mount_result,", code, re.MULTILINE)
        if not site or code.count("Events.mount_result") != 1 or not text.startswith(registration, site.start()):
            raise ValueError("Saddle needs one direct result listener for take_saddle")
        # Both checks end their callbacks, so removing either return is invisible to the VM.
        for variable, call in (("mountErr", 'Mounts.mount(ev.rider, ev.mount, 1, "take_saddle")'),
                               ("flagErr", 'World.set_flag("first_ride", true)')):
            check = f"\n    local {variable} = {call}\n    if {variable} then return end\nend)"
            if text.count(check) != 1 or not code.startswith(f"\n    local {variable} = ", text.index(check)):
                raise ValueError(f"Saddle must check the result of {call}")
    return text


def author_template(name):
    wrapper = STARTERS[name].wrapper
    template = (PILOT / "tests" / (wrapper + ".luau")).read_text(encoding="utf-8")
    marker = "    -- <author>"
    before, found, after = template.partition(marker)
    if (not found or marker in after or not before.startswith("--!strict\n")
            or not before.endswith("\n") or not after.startswith("\n") or "\0" in template):
        raise ValueError(f"Expected one insertion point for {name} in {wrapper}.luau")
    # A marker inside a multiline comment or string would hide the edit
    # from the analyzer. Its prefix must end outside any literal.
    if re.search(r"\[=*\[|\\|\x60", before):
        starter_code(before)
    return [before, after]


def assemble(name, *, mutation=None, author=None):
    before_author, after_author = author_template(name)
    source = (author if author is not None else starter(name)).split("\n", 2)[2].rstrip()
    if mutation:
        before, after = mutation
        if source.count(before) != 1 or before == after:
            raise ValueError(f"Expected one author mutation for {before!r}")
        source = source.replace(before, after)
    return before_author + source + after_author


def typecheck(analyzer, path, *, expected=None):
    check = subprocess.run([analyzer, "--mode=strict", "--solver=new", str(path)],
                           capture_output=True, text=True, timeout=30)
    report = "\n".join((check.stdout, check.stderr))
    if expected:
        line, token = expected
        tokens = (token,) if isinstance(token, str) else token
        location = re.compile(rf"^{re.escape(str(path))}\({line},\d+\): TypeError:")
        # Luau may put the inferred value on a continuation line.
        diagnostics = re.split(r"\n(?=(?:[^\n]*\(\d+,\d+\): )?\w+:)", report)
        errors = [item[match.end():] for item in diagnostics if (match := location.match(item))]
        if (check.returncode != 1 or report.count("TypeError:") != len(tokens) or
                "SyntaxError:" in report or len(errors) != len(tokens) or
                any(token not in error for token, error in zip(tokens, errors))):
            raise ValueError(f"{path.name} did not produce the expected type error. {report}")
    elif check.returncode or report.strip():
        raise ValueError(report or f"{path.name} failed analysis")


def read_design(path, documents, *, text=None):
    """Keep prose, published locations and selected fences on one snapshot."""
    source = path.read_text(encoding="utf-8") if text is None else text
    if "\0" in source:
        raise ValueError(f"NUL in {path}")
    blocks = [] if documents is not None else None
    lines = check_links.prose_lines(source, code_blocks=blocks)
    if documents is not None:
        documents[path] = source, [body for lang, body in blocks if lang.casefold() == "luau"]
    return lines


def luau_blocks(path):
    documents = {}
    read_design(path, documents)
    return documents[path][1]


def examples():
    """Extract visible, complete examples, including those outside the pilot."""
    snippets = luau_blocks(D35)
    for source in snippets:
        if not re.match(r"^--!strict\n--@(sim|stage|shared|cook|test)\n", source):
            raise ValueError("Each D35 example needs strict analysis and a mode")
    sim, stage, witness = starter("sim"), starter("stage"), starter("witness")
    v4_readme = [b for b in luau_blocks(PILOT / "README.md")
                 if not re.match(r"^--!strict\n--@(?:sim|stage|cook|test)\n--@grants\b", b)]
    if v4_readme != [sim, stage, starter("consent"), witness]:
        raise ValueError("Luau guide examples must match sim, stage, consent and witness exactly")
    # D35 continues the HUD example with a second static binding and a callback.
    if (snippets.count(sim) != 1 or snippets.count(witness) != 1 or
            sum(body.startswith(stage + "Stage.foley.bind_receipt(") for body in snippets) != 1):
        raise ValueError("Published D35 examples and starters disagree")
    modes = [source.splitlines()[1] for source in snippets]
    if modes.count("--@sim") < 4 or not {"--@stage", "--@test", "--@cook"} <= set(modes):
        raise ValueError("Missing D35 example")
    return snippets


def check_results(output):
    # A truncated but syntactically valid probe still exits successfully.
    reports = [line.split() for line in output.splitlines() if line.startswith("pilot ")]
    traces = ["handles 4353", "facts 32", *(spec.trace for spec in STARTERS.values())]
    if reports != [["pilot", *trace.split()] for trace in traces]:
        raise ValueError(f"Missing or incomplete pilot results: {reports}")


def runtime_controls(runner, work, fixtures):
    # These failures depend on the reference host. Require the exact failed
    # assertion, so a syntax error or unrelated runner failure cannot pass.
    controls = [
        ("whistle_map", 'context = "play"', 'context = "play", owner = "foreign"', "unexpected input map field owner"),
        ("whistle_map", "Stage.define.input_map",
         'Stage.define.input_map({key = "whistle", context = "play", route = "project_action"})\n'
         "Stage.define.input_map", "duplicate input map"),
        ("whistle_input", 'op = "project_action"', 'op = "project_action", slot = 0', "unexpected action route field slot"),
        ("whistle_input", "Stage.input.bind_action",
         'Stage.input.bind_action("whistle", {op = "project_action"})\nStage.input.bind_action',
         "duplicate action binding"),
        ("whistle", '"whistle"', '"wave"', "unrelated action reached handler"),
        ("whistle", "if err then return end", 'if err then error("whistle denial was fatal") end',
         "whistle denial was fatal"),
        ("whistle", "true)", "true, 1)", "invalid action command"),
        ("whistle", "Events.action_pressed", '{kind = "action_pressed"}', "invalid action subscription"),
        ("saddle", 'key = "take_saddle"', 'key = "wrong"', "invalid saddle subscription"),
        ("saddle", "ev.rider, ev.mount, 1", "ev.mount, ev.rider, 1", "invalid saddle request"),
        ("saddle", "if mountErr then return end", 'if mountErr then error("fatal mount refusal") end',
         "fatal mount refusal"),
        ("saddle", "if mountErr then return end",
         'if mountErr then return end\n    World.set_flag("first_ride", true)', "flag outside saddle result"),
        ("saddle", "not ev.current or ", "", "stale saddle result"),
        ("saddle", "if flagErr then return end", 'if flagErr then error("fatal flag refusal") end',
         "fatal flag refusal"),
        ("ward", 'World.flag("ward_lit") < 1', 'not World.flag("ward_lit")', "unexpected ward write count"),
        ("ward", 'World.flag("ward_answered") ~= 0', 'World.flag("ward_answered") > 0',
         "unexpected ward write count"),
        ("ward", '"ward_answered", 1', '"ward_answered", 1.5', "invalid signed flag value"),
        ("ward", '"ward_answered", 1', '"ward_answered", 2147483648', "invalid signed flag value"),
        ("ward", "if err then return end", 'if err then error("fatal ward refusal") end', "fatal ward refusal"),
        ("ward_order", 'World.flag("ward_lit") >= 1', 'World.flag("ward_lit")', "unexpected ward predicate"),
        ("ward_order", 'World.flag("ward_answered") == 0', 'World.flag("ward_answered") <= 0',
         "unexpected ward predicate"),
        ("ward_order", 'Actor.by_role("ward_guard")', '({kind = "Actor" :: "Actor"})', "invalid ward actor"),
        ("ward_order", "if not guard or not Actor.is_alive(guard)", "if not guard", "order for defeated guard"),
        ("ward_order", 'Combat.force_move(guard, "overhead")', "", "answer without ward order"),
        ("ward_order", 'World.set_flag("ward_answered", 1)', "", "missing ward answer"),
        ("ward_order", '"ward_answered", 1', '"ward_answered", 1.5', "invalid signed ward answer"),
        ("ward_order", '"ward_answered", 1', '"ward_answered", 2', "unexpected ward answer"),
        ("ward_panel", 'equals = 1', 'equals = 0', "unexpected ward visibility"),
        ("ward_panel", 'equals = 1', 'equals = 1.5', "invalid signed panel value"),
        ("ward_panel", 'equals = 1', 'equals = 2147483648', "invalid signed panel value"),
        ("ward_panel", 'equals = 1', 'equals = 1, eq = 1', "unexpected ward condition field eq"),
        ("ward_panel", 'visible_when =', 'draw = true, visible_when =', "unexpected ward panel field draw"),
        ("ward_panel", '})', '}, function() end)', "unexpected ward panel argument"),
        ("ward_panel", 'Stage.ui.bind_panel',
         'Stage.ui.bind_panel("ward_reply", {visible_when = {flag = "ward_answered", equals = 1}})\nStage.ui.bind_panel',
         "duplicate ward panel"),
        ("stage", 'hp = "hp_ratio"', 'hp = "hp_ratio", hp_foo = "bad"', "unexpected HUD key hp_foo"),
        ("witness", "if err then return end", "", "witness advanced after command rejection"),
        ("quest", "Events.quest_failed", "Events.objective_changed", "alternate route released patrol"),
        ("surge", ":atomic()", "", "surge requires atomic scope"),
        ("surge", "max_hits = 8", "max_hits = 9", "surge hit limit changed"),
        ("surge", ":atomic()", ":where(function() return Rng.int(stream, 0, 6) >= 0 end):atomic()",
         "surge RNG outside action"),
        ("beacon", 'if not Codex.is_discovered("beacon_diagram") then return end', "", "shortcut before discovery"),
        ("beacon", "journal.watches += 1", "journal.watches += 2", "unexpected watch count"),
        ("beacon", "if not Quest.is_active(ev.quest) then return end", "", "stale quest advance"),
        ("beacon", 'ev.outcome == "failed"', 'ev.outcome == "progress"', "missing fallback advance"),
        ("quest", 'Rule.when(Events.quest_completed, { key = "harbor_watch" })\n'
                  '    :where(watching):atomic():run(finish)', "", "missing patrol registration"),
        ("receipts", "Stage.foley.bind_receipt",
         'Stage.ui.bind_target("hud_target", {hp = "hp_ratio", name = "name_loc_id"})\n'
         "Stage.foley.bind_receipt", "duplicate HUD binding"),
        ("receipts", "chatter_ms = 60", "chatter_ms = 61", "invalid foley descriptor"),
        ("receipts", "player_slot = slot", "player_slot = slot, decision = true", "unexpected prompt key decision"),
        ("receipts", "subject = info.external_party", 'subject = {kind = "Party"}', "invalid mandate subject"),
        ("receipts", "if err then return end", 'if err then error("prompt denial was fatal") end',
         "prompt denial was fatal"),
        ("signal_quest", "count = 2", "count = 0", "invalid signal count"),
        ("signal_quest", 'on_action = "whistle"', 'on_action = "wave"', "unknown signal action"),
        ("signal_quest", "count = 2", "count = 2, advance = true", "unexpected signal field advance"),
        ("signal_hud", 'objective = "answer"', 'objective = "answer", callback = function() end',
         "unexpected objective binding field callback"),
        ("signal_hud", "})", "}, function() end)", "unexpected objective binding argument"),
        ("consent", '"hierarchical_mandate"', '"other"', "invalid consent prompt kind"),
        ("consent", '"hierarchical_mandate"', '"hierarchical_mandate", true', "unexpected consent prompt argument"),
        ("consent", 'Stage.ui.bind_consent_prompt("hierarchical_mandate")',
         'Stage.ui.bind_consent_prompt("hierarchical_mandate")\nStage.ui.bind_consent_prompt("hierarchical_mandate")',
         "duplicate consent prompt binding"),
        ("consent", 'Stage.ui.bind_consent_prompt("hierarchical_mandate")', "-- absent",
         "missing consent prompt binding"),
        *m7_cook_pilot.RUNTIME_CONTROLS,
        ("sim", "ev.health > 0", "ev.health > 0 and os.time() > 0", "attempt to index nil with 'time'"),
        ("sim", "ev.health > 0", "ev.health > 0 and math.random() > 0", "attempt to call a nil value"),
    ]
    # Batch execution via luau_check.run_batch (single luau_runner --batch process) when invoked
    # with the real luau_check.py --pilot runner; custom/mock runners in unit tests use subprocess.run.
    use_batch = (
        len(runner) >= 2
        and any("luau_check.py" in str(arg) for arg in runner)
        and "--pilot" in runner
    )
    run_batch = None
    if use_batch:
        if __package__:
            from . import luau_check as _lc
        else:
            import luau_check as _lc
        run_batch = getattr(_lc, "run_batch", None)

    if callable(run_batch):
        items = []
        meta = []
        for idx, (name, before, after, message) in enumerate(controls):
            path = work / f"runtime-{idx:02d}-{name}.luau"
            mutated = assemble(name, mutation=(before, after), author=fixtures[name])
            path.write_text(mutated, encoding="utf-8")
            line = str(mutated.count("\n", 0, mutated.index(after)) + 1) if name == "sim" else r"\d+"
            items.append((str(path), mutated.encode("utf-8")))
            meta.append((path, line, message))
        binary = _lc.build(quiet=True)
        results = run_batch("pilot", items, binary=binary, timeout=60.0)
        for (path, line, message), (rc, _out, err_b) in zip(meta, results):
            stderr = err_b.decode("utf-8", errors="replace")
            if rc != 1 or not re.fullmatch(
                    rf"{re.escape(str(path))}:{line}: {re.escape(message)}\n?", stderr):
                raise ValueError(f"Expected {message!r} in {path.name}. {stderr}")
    else:
        for name, before, after, message in controls:
            path = work / f"runtime-{name}.luau"
            mutated = assemble(name, mutation=(before, after), author=fixtures[name])
            path.write_text(mutated, encoding="utf-8")
            line = str(mutated.count("\n", 0, mutated.index(after)) + 1) if name == "sim" else r"\d+"
            res = subprocess.run([*runner, str(path)], capture_output=True, text=True, timeout=60)
            if res.returncode != 1 or not re.fullmatch(
                    rf"{re.escape(str(path))}:{line}: {re.escape(message)}\n?", res.stderr):
                raise ValueError(f"Expected {message!r} in {path.name}. {res.stderr}")
    return len(controls)


def quest_example(snippets):
    patrols = [body for body in snippets if 'StateMachine.define("harbor_patrol"' in body]
    if len(patrols) != 1 or not patrols[0].startswith("--!strict\n--@sim\n"):
        raise ValueError("Expected one strict D35 patrol example")
    return patrols[0]


def surge_example(snippets):
    surges = [body for body in snippets if 'Save.state("rift_surge"' in body]
    if len(surges) != 1 or not surges[0].startswith("--!strict\n--@sim\n"):
        raise ValueError("Expected one strict D35 surge example")
    return surges[0]


def scene_example(snippets):
    if len(snippets) != 1 or not snippets[0].startswith("--!strict\n--@stage\n"):
        raise ValueError("Expected one strict D2 Stage example")
    code = "\n".join(line.rstrip() for line in starter_code(snippets[0]).split("\n"))
    # Stock Luau can lose callback inference through the overloaded registration.
    # Keep the explicit payload types on these two published declarations.
    for signal, payload in (("sequence_ready", "StageSequenceReady"), ("scene_ack", "StageSceneAck")):
        site = f"Stage.events.when(Stage.events.{signal}, function(ev: {payload})"
        if code.splitlines().count(site) != 1:
            raise ValueError(f"Expected one D2 {signal} callback annotated with {payload}")
    # A final return on submission failure is invisible to the VM. Pin each
    # published guard separately, allowing changes to the fallback comments.
    for call in ("Stage.anim.start_scene(ev.sequence, ev.binding)", "Stage.anim.set_scene_tempo(sequence, 1.0)"):
        guard = f"\n    local err = {call}\n    if err ~= nil then\n        return\n    end\nend)"
        if code.count(call) != 1 or code.count(guard) != 1:
            raise ValueError(f"D2 must check the result of {call}")
    return snippets[0]


def receipt_example(snippets):
    site = "Stage.events.tick_receipts(function(receipts)"
    presentation = [body for body in snippets if site in body]
    if len(presentation) != 1 or not presentation[0].startswith("--!strict\n--@stage\n"):
        raise ValueError("Expected one strict D35 receipt listener")
    code = starter_code(presentation[0])
    if code.count(site) != 1:
        raise ValueError("Expected one strict D35 receipt listener")
    if (code.count("local err = Stage.ui.request_consent_dialog({") != 1 or
            not code.rstrip().endswith("    })\n    if err then return end\nend)")):
        raise ValueError("Receipt listener must check the prompt result")
    return presentation[0]


def atomic_example():
    return starter("atomic")


class Starter(NamedTuple):
    mode: str
    purpose: str
    wrapper: str
    trace: str
    source: Path
    select: Optional[Callable[[list[str]], str]] = None


# Each host prints its closing trace after the final assertion. Both Knell forms share a host.
STARTERS = {
    "sim": Starter("sim", "Change a boss phase with explicit error handling",
                   "sim", "phases 195", PILOT / "knell.luau"),
    "stage": Starter("stage", "Bind a HUD to the current target",
                     "stage", "draws 122", PILOT / "hud.luau"),
    "witness": Starter("sim", "Remember a public fact across events",
                       "witness", "witnesses 8", PILOT / "witness.luau"),
    "scene": Starter("stage", "Adjust scene tempo after a successful start",
                     "scene", "replies 4", D2, scene_example),
    "quest": Starter("sim", "Start and release a patrol with its quest",
                     "quest", "patrols 2", D35, quest_example),
    "surge": Starter("sim", "Damage nearby enemies with a named random stream",
                     "surge", "surge 16", D35, surge_example),
    "atomic": Starter("sim", "Change a boss phase with :atomic()",
                      "sim", "atomic 195", PILOT / "knell_atomic.luau"),
    "signal_quest": Starter("cook", "Count a neutral project action against an active objective",
                            "signal_quest", "signal_quest 2", PILOT / "signal_quest.luau"),
    "signal_hud": Starter("stage", "Show released objective progress with no listener",
                          "signal_hud", "signal_hud 1", PILOT / "signal_hud.luau"),
    "consent": Starter("stage", "Request the native mandate prompt for a local participant",
                       "consent", "consent 1 2", PILOT / "consent.luau"),
    "receipts": Starter("stage", "Show a consent prompt from tick receipts",
                        "receipts", "receipts 6 1", D35, receipt_example),
    "beacon": Starter("sim", "Use a codex discovery to recover a failed quest objective",
                      "beacon", "beacons 3", PILOT / "beacon.luau"),
    "cook": Starter("cook", "Resolve a loot patch and define the HUD at cook time",
                    "cook", "cook 1 1", D35, m7_cook_pilot.cook_example),
    "case": Starter("test", "Check an interaction denial and advance a Stage fixture",
                    "case", "case 1 1", D35, m7_cook_pilot.case_example),
    "whistle_map": Starter("cook", "Declare a project action for the play context",
                           "whistle_map", "whistle_map 1", PILOT / "whistle_map.luau"),
    "whistle_input": Starter("stage", "Route a mapped press without a per-frame listener",
                             "whistle_input", "whistle_input 1", PILOT / "whistle_input.luau"),
    "whistle": Starter("sim", "React to a player action in solo or co-op",
                       "whistle", "whistle 2", PILOT / "whistle.luau"),
    "saddle": Starter("sim", "Request a seat and record a first ride after confirmation",
                      "saddle", "saddle 1", PILOT / "saddle.luau"),
    "ward": Starter("sim", "Port a signed flag check and write from an M6 beat hook",
                    "ward", "ward 3 1", PILOT / "ward.luau"),
    "ward_order": Starter("sim", "Order a living guard by role and record the answer atomically",
                          "ward_order", "ward_order 10 7 1", PILOT / "ward_order.luau"),
    "ward_panel": Starter("stage", "Show a panel when the released ward flag matches",
                          "ward_panel", "ward_panel 1", PILOT / "ward_panel.luau"),
}
RUNTIME_STARTERS = {name: spec for name, spec in STARTERS.items() if spec.mode in ("sim", "stage")}
# The v5 suites run most v5 starters. "v5_native" marks the ones that only
# test_m7_luau_v5_native.py runs, with selected events.
V5_STARTERS = {
    "v5_combat_boss": Starter("sim", "Multi-phase boss + 8-target SoA rift_surge with Rule.on and QueryBuffer64",
                              "v5_sim_suite", "v5_combat_boss", PILOT / "v5" / "combat_boss.luau"),
    "v5_physics_grapple": Starter("sim", "Jolt capsule sweep, keyed Physics.request_joint, Save.state_v2, CollisionMask, deterministic Math and Timer.define",
                                  "v5_sim_suite", "v5_physics_grapple", PILOT / "v5" / "physics_grapple.luau"),
    "v5_ai_squad": Starter("sim", "Coalesced stealth anomaly response with EQS flank, squad order and time volume",
                           "v5_sim_suite", "v5_ai_squad", PILOT / "v5" / "ai_squad.luau"),
    "v5_inventory_trade": Starter("sim", "Inventory bit-31 container ops, ObjectCore wear inspection, market trade and craft",
                                  "v5_sim_suite", "v5_inventory_trade", PILOT / "v5" / "inventory_trade.luau"),
    "v5_dialogue_quest": Starter("sim", "Inline on_result claim continuation and witness-gated quest advance",
                                 "v5_sim_suite", "v5_dialogue_quest", PILOT / "v5" / "dialogue_quest.luau"),
    "v5_coop_raid": Starter("sim", "4-player confirmed raid rally with exact u48 resource pool, rollback anchor and realm hop",
                            "v5_sim_suite", "v5_coop_raid", PILOT / "v5" / "coop_raid.luau"),
    "v5_stage_hud_vfx": Starter("stage", "Zero-VM HUD/VFX fast-binds and thermal-aware combat presentation across 11 Stage domains",
                                "v5_stage_suite", "v5_stage_hud_vfx", PILOT / "v5" / "stage_hud_vfx.luau"),
    "v5_stage_profiler_debug": Starter("stage", "Dev-only Stage.profiler bit-19 and Stage.debug overlay gated by Stage.IS_DEV",
                                       "v5_stage_suite", "v5_stage_profiler_debug", PILOT / "v5" / "stage_profiler_debug.luau"),
    "v5_cook_action_bundle": Starter("cook", "Single-file Define.action replacing v4 3-file whistle ceremony plus quest/boss/UI cook",
                                     "v5_cook_test_suite", "v5_cook_action_bundle", PILOT / "v5" / "cook_action_bundle.luau"),
    "v5_test_combat_suite": Starter("test", "Deterministic v5 test suite verifying RuleIr lowering, cycle budget, SO6 and zero allocs",
                                    "v5_cook_test_suite", "v5_test_combat_suite", PILOT / "v5" / "test_combat_suite.luau"),
    "v5_anim_character_batch": Starter("sim", "AAA v5.1 Character controller, BatchView ECS buffer, Physics.raycast_batch & deterministic Timer.define",
                                       "v5_sim_suite", "v5_anim_character_batch", PILOT / "v5" / "anim_character_batch.luau"),
    "v5_stage_anim_v51": Starter("stage", "AAA v5.1 Stage.anim AnimCore v2: Motion Matching, Chooser, Warping, Dead Blending, PBIK, 52-FACS, Cadence & batch_submit",
                                 "v5_stage_suite", "v5_stage_anim_v51", PILOT / "v5" / "stage_anim_v51.luau"),
    "v5_stage_pbr_lighting_post": Starter("stage", "AAA v5.2 multi-workflow PBR/anime lighting, GI1 v3, AtmoLutV2, AgX post, HeroLightRig16 & ST8-safe thermal scaling",
                                          "v5_stage_suite", "v5_stage_pbr_lighting_post", PILOT / "v5" / "stage_pbr_lighting_post.luau"),
    "v5_stage_render_batch_256": Starter("stage", "AAA v5.2 zero-alloc batched MatParamCmd16, InstanceXform48, DecalCmd48 & GPU RenderGraph profiler",
                                         "v5_stage_suite", "v5_stage_render_batch_256", PILOT / "v5" / "stage_render_batch_256.luau"),
    "v5_physics_batch_sensors": Starter("sim", "AAA v5.3 zero-alloc RayReq32/RayHit32/PhysCmd32 batch raycasts, impulses, contact monitors, sensors and D8 water sampling",
                                        "v5_sim_suite", "v5_physics_batch_sensors", PILOT / "v5" / "physics_batch_sensors.luau"),
    "v5_physics_vehicles_contraption": Starter("sim", "AAA v5.3 wheeled controls, WheelContact32 telemetry, f64 platform_pose_dvec3, breakable joint drives, destructibles and wall-run/swing",
                                               "v5_sim_suite", "v5_physics_vehicles_contraption", PILOT / "v5" / "physics_vehicles_contraption.luau"),
    "v5_stage_physics_debug_fx": Starter("stage", "AAA v5.3 Stage.IS_DEV physics debug overlays, polyline buffers, physics_contact_fx, D3 cloth/response, D9 soft tissue and D10 fluid strands",
                                         "v5_stage_suite", "v5_stage_physics_debug_fx", PILOT / "v5" / "stage_physics_debug_fx.luau"),
    "v5_sim_jobs_seekers_struct": Starter("sim", "AAA v5.4 L4 zero-GC StructRef64, Hot-Near delta_stripe SoA, --@job Jobs.define/enqueue_s2, KernelMath, reductions and SimCmd32",
                                          "v5_sim_suite", "v5_sim_jobs_seekers_struct", PILOT / "v5" / "sim_jobs_seekers_struct.luau"),
    "v5_stage_parallel_visual_flock": Starter("stage", "AAA v5.4 L5 --@stage --@job visual-only parallel flock/VFX over StageSoaTable and ST8-clamped StageCmd32 (0 L4 mutation)",
                                              "v5_stage_suite", "v5_stage_parallel_visual_flock", PILOT / "v5" / "stage_parallel_visual_flock.luau"),
    "v5_cook_living_world_valley": Starter("cook", "AAA v5.5 declarative living-world cook: societies, deontic rules, routines, commodities, markets, treaties, biomes, species, fields, WorldForge preset & emergent quests",
                                           "v5_cook_test_suite", "v5_cook_living_world_valley", PILOT / "v5" / "cook_living_world_valley.luau"),
    "v5_living_society_economy_batch": Starter("sim", "AAA v5.5 zero-alloc living-world batching: CitizenState48, SocialEdge32, MarketRow32/TradeOrder32, PolityState48, HabitatRow32, FieldSample32, keyed fact/quest claims & World.time_skip_checked",
                                               "v5_sim_suite", "v5_living_society_economy_batch", PILOT / "v5" / "living_society_economy_batch.luau"),
    "v5_living_kernel_vm_district": Starter("sim", "District meal preview with Struct.bind_world_table and Jobs.dispatch_living_batch. The native pilot binds a fixed predicate over 256 citizen slots.",
                                            "v5_sim_suite", "v5_living_kernel_vm_district", PILOT / "v5" / "living_kernel_vm_district.luau"),
    "v5_stage_living_world_map_debug": Starter("stage", "AAA v5.5 Stage living-world presentation: calendar/ticker/polity fast-reads, territory & MapPinCmd32 overlays, living_world_receipts & Stage.IS_DEV living-world debug/profiler",
                                               "v5_stage_suite", "v5_stage_living_world_map_debug", PILOT / "v5" / "stage_living_world_map_debug.luau"),
    "v5_cook_ux_audio_a11y_studio": Starter("cook", "AAA v5.6 declarative UX/Audio/A11y/Studio/LiveOps cook: UI theme, motion graph, audio bus/mix/music/sound patch, a11y preset, studio panel, save schema, co-op policy & live-ops schedule",
                                            "v5_cook_test_suite", "v5_cook_ux_audio_a11y_studio", PILOT / "v5" / "cook_ux_audio_a11y_studio.luau"),
    "v5_stage_kinetic_ui_audio_a11y_batch": Starter("stage", "AAA v5.6 zero-alloc Stage UX/Audio/Loc/A11y batching: UiPatchCmd32, UiSpringCmd32, AudioCmd32/AudioRtpcCmd16, LocFormatReq32, A11yNodeCmd32/SdhCueCmd32, pause-immune Menu TTS & ST8 strobe checks",
                                                    "v5_stage_suite", "v5_stage_kinetic_ui_audio_a11y_batch", PILOT / "v5" / "stage_kinetic_ui_audio_a11y_batch.luau"),
    "v5_stage_studio_causal_debug_mcp": Starter("stage", "AAA v5.6 Stage.IS_DEV Studio/Debug/AI-CCS/SpeculativeDiff showcase: StudioTxHandle + StudioPatchCmd32, DebugTraceCmd32, causal trace, CCS projector, speculative diff & fast profiler counters",
                                                "v5_stage_suite", "v5_stage_studio_causal_debug_mcp", PILOT / "v5" / "stage_studio_causal_debug_mcp.luau"),
    "v5_coop_save_liveops_telemetry": Starter("sim", "AAA v5.6 deterministic Co-op, Save & LiveOps showcase: CoopPeerRow32 batch read, confirmed calendar vote barrier, dirty-stripe telemetry & deterministic LiveOps schedules",
                                              "v5_sim_suite", "v5_coop_save_liveops_telemetry", PILOT / "v5" / "coop_save_liveops_telemetry.luau"),
    "v5_cook_procgen_world_shaders": Starter("cook", "AAA v5.7 declarative PCG & Procedural Graphics cook: terrain/erosion/scatter/WFC/grammar graphs, AST-pruned material/VFX graphs, Desktop-only audited WGSL custom shader & compute kernel with mandatory mobile_fallback",
                                             "v5_cook_test_suite", "v5_cook_procgen_world_shaders", PILOT / "v5" / "cook_procgen_world_shaders.luau"),
    "v5_sim_pcg_wfc_settlement": Starter("sim", "AAA v5.7 deterministic L4 Sim PCG showcase: World.pcg_seed_fast, pure-integer Q16.16 KernelMath.noise_* & NoiseTileReq32 batching, async Craft.solve_wfc -> wfc_solve_ready + WfcCellOut16, and confirmed_only Politics.stamp_modular_settlement",
                                         "v5_sim_suite", "v5_sim_pcg_wfc_settlement", PILOT / "v5" / "sim_pcg_wfc_settlement.luau"),
    "v5_stage_procgen_mesh_tex_wfc": Starter("stage", "AAA v5.7 zero-alloc L5 Stage Procedural Graphics showcase: DynamicMeshHandle/CoreVertexMl16/DynMeshUploadCmd32, DynamicTexHandle/DynTexUploadCmd32, KernelMath.noise_fill_tile_buf/noise_curl3_buf, tier-guarded Desktop compute/custom pass with mobile fallback & Stage.sim_read.wfc_result_buf",
                                             "v5_stage_suite", "v5_stage_procgen_mesh_tex_wfc", PILOT / "v5" / "stage_procgen_mesh_tex_wfc.luau"),
    "v5_sim_nav_tactical_ai_batch": Starter("sim", "AAA v5.8 Pillar-02 L4 NavMesh cutting, polygon FlowFieldHandle, 5-channel SensoryOcclusionBit portals, batched EQS & 5-sense perception_batch with VocalBand",
                                            "v5_native", "v5_sim_nav_tactical_ai_batch", PILOT / "v5" / "sim_nav_tactical_ai_batch.luau"),
    "v5_sim_world_weather_wyvern_swarm": Starter("sim", "AAA v5.8 Pillar-02 L4 World weather/lightning, WaterWindSample32 water/wind batch, AeroFlightKernel wyvern controls, SwarmHandle batch, SpellImpulseCmd64 & anatomy breaks",
                                                 "v5_native", "v5_sim_world_weather_wyvern_swarm", PILOT / "v5" / "sim_world_weather_wyvern_swarm.luau"),
    "v5_stage_cinema_anime_hero_rig": Starter("stage", "AAA v5.8 Pillar-02 L5 Stage.cinema rational i64 scrub, grammar shots, ST8-guarded trigger_cutin, HeroLightRig16 batch, AnimCmd32, RibbonHandle & Audio-to-FACS",
                                              "v5_native", "v5_stage_cinema_anime_hero_rig", PILOT / "v5" / "stage_cinema_anime_hero_rig.luau"),
    "v5_stage_openworld_env_crowd_splats": Starter("stage", "AAA v5.8 Pillar-02 L5 InteractSplat32 clipmap, CrowdInstance32, SwarmInstanceData32, waterline_changed, drr_tier_changed & zero-alloc fast stats",
                                                   "v5_native", "v5_stage_openworld_env_crowd_splats", PILOT / "v5" / "stage_openworld_env_crowd_splats.luau"),
}
ALL_STARTERS = {**STARTERS, **V5_STARTERS}
FENCE_CALLS = {"quest": "StateMachine.define(", "surge": "Save.state(",
               "cook": "Define.pack_manifest(", "case": "Test.case("}


def list_v5_starters(mode=None):
    """List the published v5 showcase starters."""
    for name, spec in V5_STARTERS.items():
        if mode and spec.mode != mode:
            continue
        yield dict(name=name, mode=spec.mode, purpose=spec.purpose, api_version="v5",
                   source=str(spec.source.relative_to(m7.D.parent)))


def _luau_fn_type(member):
    """Convert an IDL member entry into a strict Luau function type (zero any/unknown/stubs)."""
    name = member["name"]
    if member.get("overloads"):
        forms = [_luau_fn_type(dict(member, signature=form, overloads=()))
                 for form in (member["signature"], *member["overloads"])]
        return " & ".join(f"({form})" for form in forms)
    sig = member.get("signature", "")
    if "(...)" in sig or any(p == "..." for p in member.get("params", ())):
        raise ValueError(f"IDL member {name} contains forbidden '(...)' placeholder")
    if sig.startswith(name) and " -> " in sig:
        rhs = sig[len(name):]
        if rhs.startswith("<") or rhs.startswith("("):
            if re.search(r"\b(?:any|unknown)\b", rhs):
                raise ValueError(f"IDL member {name} contains forbidden any/unknown type: {rhs}")
            return rhs
    params = [p for p in member.get("params", ()) if p]
    ret = member.get("returns", "()") or "()"
    fntype = f"({', '.join(params)}) -> {ret}"
    if re.search(r"\b(?:any|unknown)\b", fntype):
        raise ValueError(f"IDL member {name} contains forbidden any/unknown type: {fntype}")
    return fntype


# The one `any` in the generated types (decision B4): the element of the mask depends on the scheme kind.
SCHEME_PAYLOAD_FIELD = "read payload: BitMask64<any>?"

_V5_CORE_PREAMBLE = """--!strict
-- AUTO-GENERATED from luau_api_idl.toml (SapphireHostApi v@API@ / WorldHostAbi v@API@, Luau 0.740).
export type Meters = number
export type Seconds = number
export type Degrees = number
export type Radians = number
export type Norm01 = number
export type Ticks = number
export type Q8 = number
export type Q15 = number
export type Q16 = number
export type PlayerSlotId = number
export type Nits = number
export type Kelvin = number
export type Ev100 = number
export type Millimeters = number
export type FStop = number
export type ColorRgba32 = number
export type Kilograms = number
export type MetersPerSec = number
export type RadPerSec = number
export type Newtons = number
export type NewtonSeconds = number
export type NewtonMeters = number
export type Joules = number
export type Bps = number
export type CurrencyQ16 = number
export type SimDays = number
export type SimMinutes = number
export type SimYears = number
export type AxisQ15 = number
export type Decibels = number
export type Hertz = number
export type Milliseconds = number
export type Pixels = number
export type LocId = number
export type RenderTier = "DH" | "DL" | "MH" | "ML"
export type NoiseKind = "value2" | "grad2" | "grad3" | "worley2_f1" | "worley2_f2" | "fbm2" | "ridged2" | "curl3"
export type WorleyMetric = "euclidean_sq" | "manhattan" | "chebyshev"
export type SapphireError =
  "stale_handle" | "cmd_ring_full" | "move_denied" | "nested_tx" | "so6_denied" | "unconfirmed_tick"
  | "invalid_arg" | "capacity_full" | "coop_live_unpaused" | "thermal_paused" | "thermal_throttled"
  | "cooldown" | "floor_pending" | "not_found" | "quota_exceeded" | "insufficient_items"
  | "unsupported_tier" | "strobe_clamped" | "batch_overflow" | "disclosure_denied"
  | "tier_fallback_required" | "pool_exhausted" | "nav_pending" | "nav_blocked_temp"
declare extern type Entity with end
declare extern type Actor with end
declare extern type CitizenId with end
declare extern type FactId with end
declare extern type ObjectId with end
declare extern type QuestId with end
declare extern type ZoneHandle with end
declare extern type AnimHandle with end
declare extern type MontageHandle with end
declare extern type AudioHandle with end
declare extern type WorldHandle with end
declare extern type LightHandle with end
declare extern type DecalHandle with end
declare extern type MaterialInstHandle with end
declare extern type MeshBatchHandle with end
declare extern type RigidBody with end
declare extern type JointHandle with end
declare extern type SensorVolume with end
declare extern type Vehicle with end
declare extern type MovingPlatform with end
declare extern type WeldGraph with end
declare extern type ForceFieldHandle with end
declare extern type DestructibleHandle with end
declare extern type Contraption with end
-- Living-World HandleKinds inside existing LUTAG 0, 1, 3, 7 (v5.5, +0 LUTAGs).
declare extern type SquadId with end
declare extern type ArmyCohort with end
declare extern type PatronId with end
declare extern type UgcPawnId with end
declare extern type EvidenceSession with end
declare extern type DocumentId with end
declare extern type ContractId with end
declare extern type ServiceTicketId with end
declare extern type PropertyUnitId with end
declare extern type WarrantId with end
declare extern type BlueprintId with end
declare extern type DialogueSession with end
declare extern type ActiveWar with end
declare extern type DistrictId with end
declare extern type VenueId with end
declare extern type PortalHandle with end
declare extern type AnchorId with end
declare extern type WildCamp with end
declare extern type ParlorSession with end
declare extern type WaystoneId with end
declare extern type RealmId with end
declare extern type PolityId with end
declare extern type OrgId with end
declare extern type HouseholdId with end
declare extern type EnterpriseId with end
declare extern type MandateSlot with end
declare extern type GovernanceDocket with end
declare extern type DiplomaticCrisis with end
declare extern type CovertScheme with end
declare extern type VoteHandle with end
-- Stage-only Pillar 05 HandleKinds (143..=149) inside existing LUTAG 4 (v5.6, +0 LUTAGs).
declare extern type UiWidgetHandle with end
declare extern type MotionGraphHandle with end
declare extern type AudioBusHandle with end
declare extern type SoundPatchHandle with end
declare extern type A11yNodeHandle with end
declare extern type StudioPanelHandle with end
declare extern type StudioTxHandle with end
-- v5.7 Procedural Graphics & PCG HandleKinds (150..=154) inside existing LUTAG 4 (+0 LUTAGs).
declare extern type DynamicMeshHandle with end
declare extern type DynamicTexHandle with end
declare extern type CustomPassHandle with end
declare extern type ComputeKernelHandle with end
declare extern type WfcSessionHandle with end
-- v5.8 Pillar-02 World/Nav/Swarm/Cinema/VFX HandleKinds (+3 revived: 56, 141, 142; +6 new: 57..=59, 155..=157; +0 LUTAGs).
declare extern type NavCutHandle with end
declare extern type FlowFieldHandle with end
declare extern type SwarmHandle with end
declare extern type FluidStrandHandle with end
declare extern type ClothPinHandle with end
declare extern type RibbonHandle with end
declare extern type CinemaTrackHandle with end
declare extern type WindVolumeHandle with end
-- LUTAG 9 (StructRef64) & LUTAG 10 (KernelHandle64): zero-GC cursors/handles REJECTED by Handle64.index/gen.
declare extern type StructRef64 with end
declare extern type VfxHandle with end
declare extern type StageSequence with end
declare extern type SceneBinding with end
declare extern type RigHandle with end
declare extern type KernelHandle64 with end
export type RollbackTier = "delta_stripe" | "confirmed_only" | "recompute"
export type JobPhase = "post_physics" | "pre_commit" | "pre_extract"
export type JobOrder = "source" | "target"
export type JobOverflowPolicy = "clamp_canonical" | "fail_deterministic"
export type StructFieldType = "f32" | "i32" | "u32" | "u16" | "u8" | "bool" | "vec3" | "quat" | "handle64"
export type StageCmdOp = "mesh_instance" | "mesh_vis_lod" | "vfx_spawn_particle" | "vfx_param_set" | "decal_spawn" | "light_update" | "mat_param" | "debug_prim"
export type Handle64 = Entity | Actor | CitizenId | FactId | ObjectId | QuestId | ZoneHandle | AnimHandle | MontageHandle | AudioHandle | WorldHandle | LightHandle | DecalHandle | MaterialInstHandle | MeshBatchHandle | RigidBody | JointHandle | SensorVolume | Vehicle | MovingPlatform | WeldGraph | ForceFieldHandle | DestructibleHandle | Contraption | SquadId | ArmyCohort | PatronId | UgcPawnId | EvidenceSession | DocumentId | ContractId | ServiceTicketId | PropertyUnitId | WarrantId | BlueprintId | DialogueSession | ActiveWar | DistrictId | VenueId | PortalHandle | AnchorId | WildCamp | ParlorSession | WaystoneId | RealmId | PolityId | OrgId | HouseholdId | EnterpriseId | MandateSlot | GovernanceDocket | DiplomaticCrisis | CovertScheme | VoteHandle | UiWidgetHandle | MotionGraphHandle | AudioBusHandle | SoundPatchHandle | A11yNodeHandle | StudioPanelHandle | StudioTxHandle | DynamicMeshHandle | DynamicTexHandle | CustomPassHandle | ComputeKernelHandle | WfcSessionHandle | NavCutHandle | FlowFieldHandle | SwarmHandle | FluidStrandHandle | ClothPinHandle | RibbonHandle | CinemaTrackHandle | WindVolumeHandle | VfxHandle | StageSequence | RigHandle
export type BitMask64<T> = setmetatable<{}, { read __metatable: "BitMask64", read __elem: () -> T }>
declare BitMask: {
  read empty: <T>() -> BitMask64<T>,
  read count: <T>(mask: BitMask64<T>) -> number,
  read is_empty: <T>(mask: BitMask64<T>) -> boolean,
  read contains: <T>(mask: BitMask64<T>, item: T) -> boolean,
  read band: <T>(a: BitMask64<T>, b: BitMask64<T>) -> BitMask64<T>,
  read bor: <T>(a: BitMask64<T>, b: BitMask64<T>) -> BitMask64<T>,
}
export type Quat = { read x: number, read y: number, read z: number, read w: number }""".replace("@API@", API_VERSION)

_V5_SIM_PREAMBLE = """export type DamageChannel = "physical" | "fire" | "frost" | "arcane" | "bleed" | "poison" | "shock" | "true"
export type MoveMode = "walk" | "crouch" | "prone" | "swim" | "dive" | "climb" | "wall_run" | "glide" | "grapple" | "swing" | "vault" | "dash" | "driving"
export type AlertLevel = "unaware" | "suspicious" | "alert" | "combat"
export type IncapacitateKind = "unconscious" | "bound" | "slept"
-- The last five names are deprecated v4 inputs. luau_api_idl.toml gives their meaning.
export type SchemeKind = "interpersonal_sabotage" | "blackmail_ring" | "syndicate_heist" | "palace_coup" | "armed_revolution" | "foreign_subversion" | "espionage" | "bribery" | "sabotage" | "propaganda" | "coup"
export type JointKind = "distance" | "hinge" | "ball" | "slider" | "fixed" | "six_dof" | "swing_twist" | "cone" | "pulley" | "gear" | "rack_and_pinion" | "path"
export type MotionType = "static" | "kinematic" | "dynamic"
export type CcdMode = "discrete" | "linear_cast"
export type ShapeKind = "sphere" | "box" | "capsule" | "cylinder" | "convex_hull" | "mesh_asset" | "compound"
export type ForceFieldKind = "radial_impulse" | "radial_force" | "directional" | "vortex" | "linear_drag" | "buoyancy_zone"
export type VehicleArchetype = "wheeled" | "tracked" | "motorcycle" | "watercraft" | "aircraft" | "moving_platform"
export type RagdollBodyMode = "kinematic" | "spring_anchored" | "tracked" | "limp"
export type PolityForm = "monarchy" | "republic" | "parliament" | "oligarchy" | "theocracy" | "junta" | "syndicate" | "sect" | "megacorp" | "technocracy" | "federation" | "custom"
export type LawModality = "obligatory" | "permitted" | "forbidden" | "immune"
export type SanctionKind = "fine" | "seize" | "warrant" | "exile" | "imprison" | "revoke_office" | "reputation" | "none"
export type TreatyKind = "alliance" | "non_aggression" | "trade_pact" | "vassalage" | "embargo" | "tribute" | "open_borders" | "mutual_defense" | "secret_pact"
export type NeedKind = "hunger" | "energy" | "hygiene" | "social" | "comfort" | "fun" | "safety"
export type SocialAxis = "affinity" | "trust" | "respect" | "fear" | "familiarity" | "romance" | "jealousy" | "rivalry" | "commitment" | "custom_0" | "custom_1" | "custom_2"
export type SocialStatus = "stranger" | "acquaintance" | "friend" | "crush" | "dating" | "exclusive" | "engaged" | "married" | "secret_affair" | "ex" | "rival"
export type RoutineActivity = "sleep" | "eat" | "work" | "commute" | "shop" | "socialize" | "study" | "worship" | "patrol" | "rest" | "festival" | "travel" | "flee" | "custom"
export type CommodityClass = "staple" | "luxury" | "raw_material" | "crafted" | "fuel" | "medicine" | "contraband" | "service"
export type MarketOrderSide = "buy" | "sell" | "convoy" | "price_cap"
export type FieldChannel = "thermal" | "moisture" | "aether" | "toxin" | "light" | "sound" | "scent" | "miasma"
export type SeasonKind = "spring" | "summer" | "autumn" | "winter"
export type TimeSkipMode = "analytical_exact" | "until_next_event" | "bounded_days"
export type WorldForgePreset = "high_fantasy" | "sci_fi_opera" | "reverse_isekai" | "litrpg" | "cozy_slow_life" | "academy_politics" | "custom"
export type SimProfileKind = "mobile_compact_25k" | "desktop_aaa_500k" | "mobile_high_100k"
export type TimeControlPolicy = "host_only" | "unanimous_vote" | "local_sleep"
export type WfcStatus = "pending" | "ready" | "contradiction_exhausted" | "stale"
export type WaterSurfaceState = "dry" | "liquid" | "frozen" | "unready"
export type ShelterClass = "open_sky" | "partial_canopy" | "roofed_outdoor" | "sealed_interior"
export type WeatherPreset = "clear" | "overcast" | "rain" | "storm" | "blizzard" | "fog_bank" | "sandstorm" | "aurora" | "mana_storm"
export type NavCutShape = "obb" | "capsule" | "cylinder"
export type NavTileStatus = "ready" | "dirty" | "blocked_temp" | "cow_full"
export type SenseKind = "sight" | "hearing" | "smell" | "taste" | "touch"
export type VocalBand = "silent" | "whisper" | "muffled" | "clear" | "shout"
export type PetStance = "passive" | "defensive" | "aggressive" | "heel" | "attack_target"
export type FlightMode = "grounded" | "flap" | "glide" | "dive" | "stall_recover" | "hover"
export type SwarmCmdKind = "move_to" | "attack_target" | "scatter" | "orbit" | "regroup" | "retreat"
export type MountBondKind = "pet" | "groom" | "feed" | "calm" | "spur"
export type SensoryOcclusionBit = number
declare SensoryOcclusionBit: {
    read BLOCKS_PHYSICS: SensoryOcclusionBit,
    read BLOCKS_WEATHER: SensoryOcclusionBit,
    read BLOCKS_SIGHT: SensoryOcclusionBit,
    read BLOCKS_SOUND: SensoryOcclusionBit,
    read BLOCKS_SCENT: SensoryOcclusionBit,
    read mask: (...SensoryOcclusionBit) -> BitMask64<SensoryOcclusionBit>,
}
export type CollisionLayer = number
export type CollisionMask = BitMask64<CollisionLayer>
declare CollisionLayer: {
    read WORLD_STATIC: CollisionLayer,
    read TERRAIN: CollisionLayer,
    read DYNAMIC_PROP: CollisionLayer,
    read CHARACTER: CollisionLayer,
    read PLAYER: CollisionLayer,
    read VEHICLE: CollisionLayer,
    read PROJECTILE: CollisionLayer,
    read SENSOR: CollisionLayer,
    read DEBRIS: CollisionLayer,
    read RAGDOLL: CollisionLayer,
    read WATER: CollisionLayer,
    read MOVING_PLATFORM: CollisionLayer,
    read DESTRUCTIBLE: CollisionLayer,
    read GRAPPLE_ANCHOR: CollisionLayer,
    read INTERACTABLE: CollisionLayer,
    read CAMERA_BLOCK: CollisionLayer,
    read mask: (...CollisionLayer) -> CollisionMask,
}
declare extern type TimerHandle with end
declare extern type RngStream with end
declare extern type StateMachineHandle with end
declare extern type TimelineHandle with end
declare extern type CandidatePool with end

-- Pinned reusable SoA buffer userdata (full userdata with its own metatable, not a tagged handle; 0 B per-tick alloc).
export type QueryBuffer64 = {
    read count: (self: QueryBuffer64) -> number,
    read actor_at: (self: QueryBuffer64, index: number) -> Actor?,
    read pos_at: (self: QueryBuffer64, index: number) -> vector,
    read hp_at: (self: QueryBuffer64, index: number) -> number,
    read dist_sq_at: (self: QueryBuffer64, index: number) -> number,
    read to_mask64: (self: QueryBuffer64) -> BitMask64<Actor>,
    read hp_buf: buffer,
    read pos_x_buf: buffer,
    read pos_y_buf: buffer,
    read pos_z_buf: buffer,
    read dist_sq_buf: buffer,
    read flags_buf: buffer,
}
export type BatchView = QueryBuffer64 & {
    read capacity: number,
    read vel_buf: buffer,
    read poise_buf: buffer,
    read entity_buf: buffer,
}
export type PhysicsBatchView = {
    read count: (self: PhysicsBatchView) -> number,
    read entity_buf: buffer,
    read pos_x_buf: buffer,
    read pos_y_buf: buffer,
    read pos_z_buf: buffer,
    read vel_x_buf: buffer,
    read vel_y_buf: buffer,
    read vel_z_buf: buffer,
    read ang_vel_buf: buffer,
    read flags_buf: buffer,
}

export type TransformView = { read pos: vector, read rot: Quat, read forward: vector }
export type ObjectCore = {
    read id: ObjectId,
    read def_id: number,
    read mass_g: number,
    read wear_q8: Q8,
    read residue_mask: number,
}
export type ResourcePoolView = { read current: number, read max: number, read lo: number, read hi: number, read phase_q8: Q8 }
export type MarketRow16 = { read price: number, read ask: number, read bid: number, read target: number, read last_gen: number }
export type PortalInfo = { read src_realm: string, read dst_realm: string, read plane_slot: number, read active: boolean, read airlock_m: Meters }
export type RaycastHit = { read entity: Entity, read point: vector, read normal: vector, read distance: Meters }
export type SweepHit = { read entity: Entity, read point: vector, read normal: vector, read distance: Meters }
export type JointOpts = { read anchor_a: vector?, read anchor_b: vector?, read max_length: Meters?, read min_length: Meters?, read stiffness: number?, read stiffness_hz: number?, read damping_ratio: number?, read break_force: Newtons?, read break_torque: NewtonMeters?, read axis: vector? }
export type DamagePacket = { read amount: number, read kind: DamageChannel | string, read poise: number? }
export type AoeBatchSpec = { read amount: number, read kind: DamageChannel | string, read gauge: string?, read gauge_amount: number? }
export type SquadOrderOpts = { read target: Actor?, read anchor: vector? }
export type QueryBatchOpts = { read max_hits: number?, read hostile_only: boolean?, read alive_only: boolean? }
export type BatchQuerySpec = { read origin: vector, read radius_m: Meters, read tag: string?, read max_hits: number?, read hostile_only: boolean?, read alive_only: boolean? }
export type RealmHopOpts = { read preserve_party: boolean? }
export type CraftOpts = { read catalyst: ObjectId?, read quality_floor: number? }
export type MantleProbeView = { read hit: boolean, read ledge_pos: vector, read normal: vector, read height_m: Meters }
export type GroundStateView = { read grounded: boolean, read normal: vector, read slope_deg: Degrees, read surface_mat: string, read coyote_ticks: Ticks }
export type EventScalar = boolean | number | string | vector | Handle64
export type EventPayloadMap = { [string]: EventScalar }
"""

_V5_SIM_DOMAIN_DTOS = """-- Domain-typed views, options and nominal tag types (strict concrete schemas).
export type MetricId = number | string
export type StatuteKey = string | number
export type EvolutionOption = string
export type CurseTag = string
export type TraitTag = string
export type StatusTag = string
-- Bit index of one hurtbox of the actor, stored in iframe_hurtbox_mask (D36).
export type HurtboxMask = number
-- Signed count of 1/256 steps.
export type SignedQ8 = number
-- Set of actor slots, up to 256 on DesktopAAA. Only :to_actor_mask() makes one.
declare extern type ActorMask with end
export type QuestEvent = { read quest: QuestId }
export type MoveCancelTag = string
export type ContractView = { read id: ContractId, read active: boolean, read reward: number }
export type WarrantView = { read active: boolean, read charge: string, read severity: number, read fact_id: FactId }
export type RollbackAnchorView = { read key: string, read tick: Ticks, read valid: boolean }
export type AnchorOpts = { read label: string?, read keep_cold: boolean? }
export type MountStateView = { read mount: Actor, read seat: number }
export type CalendarView = { read era: number, read year: number, read day: number, read hour: number, read tick: Ticks }
export type RealmInfoView = { read key: string, read plane_slot: number, read gravity: number, read active: boolean }
export type WeatherView = { read kind: string, read intensity: Norm01, read wind: vector, read temp_c: number }
export type BoundsView = { read min: vector, read max: vector }
export type ParryClashEvent = { read actor_a: Actor, read actor_b: Actor, read clash_key: string }
export type StateSpecEntry = { read on_enter: string?, read on_exit: string?, read duration_ticks: Ticks?, read next: (string | { string })?, read terminal: boolean? }
export type StateMachineSpec = { read initial: string, read max_instances: number?, read states: { [string]: StateSpecEntry } }
export type TimelineSpec = { read duration_ticks: Ticks, read markers: { [string]: Ticks } }
export type DialogueSessionView = { read id: number, read speaker: CitizenId, read node: string, read active: boolean }
export type SkillRollView = { read passed: boolean, read total: number, read dc: number, read margin: number }
export type GovHookInput = { read polity_id: PolityId | number, read docket_id: number, read actor: CitizenId?, read pool: CandidatePool? }
export type GovHookResult = { read allow: boolean, read weight: number, read reason: string? }
export type FactSpec = { read kind: string, read key: string, read subject: CitizenId?, read value_i32: number? }
export type FilterOpts = { read min_score: number?, read faction: string?, read exclude_mask: BitMask64<CitizenId>? }
-- payload: palace_coup takes SchemeNode bits 0 to 4. Any other kind takes nil or 0, else invalid_arg.
export type CovertSchemeOpts = { read target_polity: PolityId?, read payload: BitMask64<any>?, read budget: number?, read duration_ticks: Ticks? }
export type HomeLedgerView = { read household: HouseholdId, read balance: number, read upkeep: number, read debt: number }
export type RoomStateView = { read unit: PropertyUnitId, read room_idx: number, read occupied: boolean, read comfort_q8: Q8 }
export type SettleDebtOpts = { read amount: number, read currency: string? }
export type ServiceTicketView = { read ticket: ServiceTicketId, read kind: string, read open: boolean, read fee: number }
export type ServiceFulfillOpts = { read quality_q8: Q8?, read tip: number? }
export type ActorSpawnOpts = { read faction: string?, read level: number?, read yaw_rad: Radians? }
export type ActorStateView = { read active: boolean, read level: number, read value: number, read label: string? }
export type NpcIntentOpts = { read priority: number?, read target: Entity | Actor?, read duration_ticks: Ticks? }
export type NpcPadView = { read pleasure: number, read arousal: number, read dominance: number }
export type ArcaneActionOpts = { read power: number?, read radius_m: Meters?, read ticks: Ticks? }
export type ArcanePactView = { read active: boolean, read patron: string, read devotion: number }
export type ArcaneProbeView = { read active: boolean, read origin: vector, read radius_m: Meters }
export type ArcaneStateView = { read active: boolean, read charge: number, read remaining_ticks: Ticks }
export type CombatActionOpts = { read power: number?, read channel: DamageChannel?, read ticks: Ticks? }
export type CombatStateView = { read active: boolean, read poise: number, read armor_q8: Q8, read frame: number }
export type TimeVoteStateView = { read active: boolean, read votes_for: number, read votes_needed: number }
export type CraftActionOpts = { read quality_floor: number?, read catalyst: ObjectId?, read count: number? }
export type CraftStateView = { read active: boolean, read progress: Norm01, read quality_q8: Q8 }
export type EconomyActionOpts = { read amount: number?, read currency: string?, read rate_q8: Q8? }
export type EconomyStateView = { read balance: number, read rate: number, read active: boolean }
export type EntityActionOpts = { read yaw_rad: Radians?, read owner: Entity | Actor?, read tag: string? }
export type EntityStateView = { read active: boolean, read mass_g: number, read wear_q8: Q8 }
export type FieldActionOpts = { read radius_m: Meters?, read delta: number?, read ticks: Ticks? }
export type FieldCircuitView = { read active: boolean, read charge: number, read threshold: number }
export type LivingActivityOpts = { read zone: ZoneHandle?, read intensity: Norm01?, read duration_ticks: Ticks? }
export type LivingStateView = { read active: boolean, read rank: number, read progress: Norm01 }
export type MountActionOpts = { read seat: number?, read speed_scale: number? }
export type MountStatusView = { read active: boolean, read stamina: Norm01, read count: number }
export type NarrativeActionOpts = { read tone: string?, read urgency: Norm01? }
export type NpcTimbreView = { read pitch: number, read cadence: number, read voice_id: string }
export type NavActionOpts = { read goal: vector?, read speed_mps: MetersPerSec?, read radius_m: Meters? }
export type NavStateView = { read active: boolean, read remaining_m: Meters, read blocked: boolean }
export type PhysicsActionOpts = { read force: number?, read damping: number?, read target: vector? }
export type PhysicsStateView = { read active: boolean, read mass_kg: Kilograms, read stress: Norm01, read normal: vector, read com: vector?, read broken: boolean?, read reaction_force_n: Newtons?, read surface_mat: string?, read ice_thickness_m: Meters?, read member_count: number? }
export type ShapeDesc = { read kind: ShapeKind, read radius_m: Meters?, read half_height_m: Meters?, read half_extents: vector?, read asset_key: string? }
export type RigidBodyDesc = { read shape: ShapeDesc, read pos: vector, read rot: Quat?, read motion_type: MotionType, read mass_kg: Kilograms?, read layer: CollisionLayer?, read mask: CollisionMask?, read ccd: CcdMode?, read material_key: string?, read gravity_factor: number?, read linear_damping: number?, read angular_damping: number? }
export type BodyInfoView = { read motion_type: MotionType, read mass_kg: Kilograms, read is_sleeping: boolean, read ccd: CcdMode, read gravity_factor: number, read linear_damping: number, read angular_damping: number, read layer: CollisionLayer, read mask: CollisionMask, read linear_vel: vector, read angular_vel: vector }
export type JointLimitsDesc = { read linear_min: vector?, read linear_max: vector?, read angular_min_deg: vector?, read angular_max_deg: vector?, read cone_half_deg: Degrees?, read twist_min_deg: Degrees?, read twist_max_deg: Degrees? }
export type JointDriveDesc = { read freq_hz: number, read damping_ratio: number, read target_pos: vector?, read target_vel: vector?, read target_angle_deg: Degrees?, read target_ang_vel: RadPerSec?, read max_force_n: Newtons?, read max_torque_nm: NewtonMeters? }
export type SensorDesc = { read shape: ShapeDesc, read pos: vector, read rot: Quat?, read tag: string, read layer_mask: CollisionMask? }
export type DestructibleInfoView = { read intact_chunks: BitMask64<number>, read integrity: Norm01, read remaining_mass_kg: Kilograms, read fractured_count: number }
export type BuoyancyProfileDesc = { read buoyancy_factor: number, read linear_drag: number, read angular_drag: number, read draft_offset_m: Meters? }
export type ForceFieldDesc = { read kind: ForceFieldKind, read pos: vector, read radius_m: Meters, read dir: vector?, read strength: Newtons, read falloff_exp: number?, read layer_mask: CollisionMask?, read duration_ticks: Ticks? }
export type PhysicsWorldStatsView = { read active_bodies: number, read sleeping_bodies: number, read contact_count: number, read island_count: number, read tier1_vehicles: number, read tier2_vehicles: number, read static_bp_epoch: number }
export type CharacterTuningDesc = { read max_slope_deg: Degrees?, read step_height_m: Meters?, read gravity_scale: number?, read push_strength_n: Newtons?, read stick_to_floor_m: Meters?, read inherit_platform_vel: boolean? }
export type WheeledControlDesc = { read throttle: number, read brake: Norm01, read handbrake: Norm01?, read steer: number, read boost: Norm01?, read gear_override: number? }
export type MotorcycleControlDesc = { read throttle: number, read brake: Norm01, read steer: number, read lean_target_deg: Degrees, read wheelie: Norm01? }
export type AircraftControlDesc = { read pitch: number, read roll: number, read yaw: number, read throttle: Norm01, read collective: number?, read flaps: Norm01? }
export type PoliticsActionOpts = { read target_polity: PolityId?, read statute: string?, read amount: number?, read actor: CitizenId? }
export type PoliticsStateView = { read active: boolean, read score: number, read count: number, read label: string? }
export type ProgressionActionOpts = { read amount: number?, read label: string? }
export type SquadOrderView = { read active: boolean, read order_key: string, read members: number }
export type SocialActionOpts = { read target: CitizenId?, read topic: string?, read intensity: Norm01? }
export type SocialOfferView = { read active: boolean, read kind: string, read accepted: boolean }
export type SocialStateView = { read active: boolean, read score: number, read count: number }
export type DistrictMacroView = { read district: DistrictId, read population: number, read prosperity_q8: Q8, read unrest_q8: Q8 }
export type StealthActionOpts = { read silent: boolean?, read duration_ticks: Ticks?, read key: string? }
export type StealthStateView = { read active: boolean, read suspicion: Norm01, read locked: boolean }
export type DoorStateView = { read open: boolean, read locked: boolean, read wedged: boolean }
export type LockStateView = { read locked: boolean, read difficulty: number, read jammed: boolean }
export type TrapStateView = { read armed: boolean, read triggered: boolean, read owner: Actor? }
export type HeistAlertView = { read level: AlertLevel, read heat: Norm01, read witnesses: number }
export type UgcActionOpts = { read key: string?, read slot: number? }
export type UgcAssetView = { read id: string, read version: number, read valid: boolean }
export type VehicleActionOpts = { read throttle: number?, read steer: number?, read brake: Norm01?, read handbrake: Norm01?, read boost: Norm01?, read trailer: Entity?, read rider: Actor?, read seat: number?, read pitch: number?, read roll: number?, read yaw: number?, read path_key: string? }
export type VehicleSpawnOpts = { read yaw_rad: Radians?, read owner: Actor?, read fuel: Norm01? }
export type VehicleStateView = { read active: boolean, read speed_mps: MetersPerSec, read integrity: Norm01, read rpm: number?, read gear: number?, read grounded: boolean?, read submerged: boolean? }
export type WorldActionOpts = { read value: number?, read label: string?, read ticks: Ticks? }
export type WorldStateView = { read active: boolean, read value: number, read tick: Ticks }
-- SapphireHostApi v5.4 Zero-GC Value Structs, SoA Tables & L4 Compute Jobs DTOs.
export type SoaTableView<T = StructRef64> = { read len: (self: SoaTableView<T>) -> number, read at: (self: SoaTableView<T>, row: number) -> T?, read find_by_id: (self: SoaTableView<T>, entity_id: number) -> T?, read lane: (self: SoaTableView<T>) -> T }
export type SoaTableInfoView = { read name: string, read capacity: number, read live_rows: number, read row_bytes: number, read rollback_tier: RollbackTier, read double_buffered: boolean }
export type SimCmdSink = { read emit: (self: SimCmdSink, target_id: number, kind: number, val0: number, val1: number, pos: vector, flags: number?) -> () }
export type JobUniforms = { [string]: number | boolean | vector }
export type SoaTableBinding<T = StructRef64> = { [string]: SoaTableView<T> }
export type SimJobOpts = { read phase: JobPhase?, read chunk: number?, read max_cmds_per_chunk_mc: number, read max_cmds_per_chunk_da: number, read order: JobOrder?, read overflow: JobOverflowPolicy?, read aot: boolean?, read after: { string }?, read confirmed_only: boolean? }
export type SimKernelFn<T = StructRef64, U = JobUniforms> = (lane: T, uniforms: U, cmds: SimCmdSink) -> ()
export type JobStatsView = { read chunks_run: number, read cmds_emitted: number, read cmds_clamped: number, read fuel_used: number, read fuel_cap: number, read quarantined_kernels: number }
export type ReduceSum<T> = { read value: T }
export type ReduceMin<T> = { read value: T }
export type ReduceMax<T> = { read value: T }
export type ReduceSumExact = { read value: number }
"""

_V5_STAGE_PREAMBLE = """export type PoseCadence = "on1s" | "on2s" | "on3s" | "auto_lod" | "dynamic_action" | "rational"
export type ShelterClass = "open_sky" | "partial_canopy" | "roofed_outdoor" | "sealed_interior"
export type WeatherPreset = "clear" | "overcast" | "rain" | "storm" | "blizzard" | "fog_bank" | "sandstorm" | "aurora" | "mana_storm"
export type CinemaGrammarShot = "establishing" | "ots" | "two_shot" | "dutch_tilt" | "dolly_zoom" | "whip_pan" | "rack_focus" | "cutin"
export type CinemaAspect = "ratio_16_9" | "scope_2_39" | "vertical_9_16" | "academy_4_3"
export type WaterlineState = "dry" | "split_waterline" | "submerged"
export type RenderCapFlag = number
declare RenderCapFlag: {
    read KUWAHARA: RenderCapFlag,
    read VOL_CLOUDS: RenderCapFlag,
    read BOKEH_DOF: RenderCapFlag,
    read HDR10: RenderCapFlag,
    read RADIANCE_CASCADES: RenderCapFlag,
    read TRANSMISSION: RenderCapFlag,
    read BINDING_ARRAY: RenderCapFlag,
    read VISBUF_MESHLETS: RenderCapFlag,
    read DH_RT: RenderCapFlag,
    read mask: (...RenderCapFlag) -> BitMask64<RenderCapFlag>,
}
export type ClothPinSlot = number
declare ClothPinSlot: {
    read CAPE_SHOULDER: ClothPinSlot,
    read CAPE_HEM: ClothPinSlot,
    read SKIRT_WAIST: ClothPinSlot,
    read HAIR_ROOT: ClothPinSlot,
    read SLEEVE_CUFF: ClothPinSlot,
    read SASH_BELT: ClothPinSlot,
    read mask: (...ClothPinSlot) -> BitMask64<ClothPinSlot>,
}
export type HandSide = "left" | "right" | "both"
export type IkSpace = "world" | "component" | "bone"
export type HapticSide = "left" | "right" | "both"
export type TriggerEffectMode = "off" | "feedback" | "weapon" | "vibration"
export type RenderWorkflow = "standard_pbr" | "stylized_pbr" | "anime_character"
export type Tonemapper = "anime_film" | "agx" | "khronos_pbr_neutral"
export type SkyModel = "anime_stylized" | "neutral_physical"
export type UpscalerMode = "auto" | "tsr_v2" | "metalfx" | "external_plugin" | "spatial_ml" | "native"
export type GiQuality = "off" | "mobile_probe" | "desktop_clipmap" | "radiance_cascades"
export type AlphaMode = "opaque" | "mask" | "blend" | "transmission_dt"
export type DecalBlend = "pbr_full" | "albedo_only" | "normal_only" | "emissive_add" | "wetness_puddle"
export type MotionType = "static" | "kinematic" | "dynamic"
export type CcdMode = "discrete" | "linear_cast"
export type ShapeKind = "sphere" | "box" | "capsule" | "cylinder" | "convex_hull" | "mesh_asset" | "compound"
export type VehicleArchetype = "wheeled" | "tracked" | "motorcycle" | "watercraft" | "aircraft" | "moving_platform"
export type RagdollBodyMode = "kinematic" | "spring_anchored" | "tracked" | "limp"
export type ImpactFrameKind = "ink_bw" | "inverted_flash" | "dual_color_pop" | "silhouette_only"
export type PerspectiveMode = "third_person" | "first_person" | "top_down" | "side_scroll" | "free"
export type PhotoFormat = "png" | "jpg" | "exr_linear" | "webp"
export type DebugViewMode =
  "lit" | "wireframe" | "overdraw" | "meshlets" | "vsm_pages" | "gi_cascades"
  | "light_clusters" | "normals" | "roughness" | "metallic" | "albedo" | "reactive_mask" | "depth"
  | "physics_colliders" | "physics_contacts" | "physics_broadphase" | "physics_joints" | "physics_velocities" | "physics_islands"
  | "living_districts" | "living_polities" | "living_routines" | "living_markets" | "living_fields" | "living_biosphere" | "living_rumors"
export type ResponseLevel = "off" | "springs" | "bodies"
export type PhysicsDebugFlag = number
declare PhysicsDebugFlag: {
    read COLLIDERS: PhysicsDebugFlag,
    read CONTACTS: PhysicsDebugFlag,
    read JOINTS: PhysicsDebugFlag,
    read JOINT_LIMITS: PhysicsDebugFlag,
    read BROADPHASE: PhysicsDebugFlag,
    read VELOCITIES: PhysicsDebugFlag,
    read SLEEP_STATE: PhysicsDebugFlag,
    read COM_INERTIA: PhysicsDebugFlag,
    read VEHICLE_WHEELS: PhysicsDebugFlag,
    read CHARACTER_PROBES: PhysicsDebugFlag,
    read SENSORS: PhysicsDebugFlag,
    read FORCE_FIELDS: PhysicsDebugFlag,
    read DESTRUCTIBLE_BONDS: PhysicsDebugFlag,
    read WATER_GRID: PhysicsDebugFlag,
    read ISLANDS: PhysicsDebugFlag,
    read CLOTH_PROXIES: PhysicsDebugFlag,
    read mask: (...PhysicsDebugFlag) -> BitMask64<PhysicsDebugFlag>,
}
export type LivingDebugFlag = number
declare LivingDebugFlag: {
    read DISTRICTS: LivingDebugFlag,
    read POLITY_BORDERS: LivingDebugFlag,
    read ROUTINES: LivingDebugFlag,
    read CONVOYS: LivingDebugFlag,
    read RUMORS: LivingDebugFlag,
    read FIELDS: LivingDebugFlag,
    read BIOSPHERE: LivingDebugFlag,
    read UNREST: LivingDebugFlag,
    read LOD_TIERS: LivingDebugFlag,
    read WARRANTS: LivingDebugFlag,
    read MARKETS: LivingDebugFlag,
    read SCHEDULES: LivingDebugFlag,
    read mask: (...LivingDebugFlag) -> BitMask64<LivingDebugFlag>,
}
export type PhysicsWorldStatsView = { read active_bodies: number, read sleeping_bodies: number, read contact_count: number, read island_count: number, read tier1_vehicles: number, read tier2_vehicles: number, read static_bp_epoch: number }
export type AovHookSeam = "pre_grade_linear" | "post_grade_display"
export type RenderLayer = "main_view" | "shadow_caster" | "planar_reflection" | "photo_only" | "first_person_hidden"
declare extern type ReceiptBatch with end

declare Color: {
  read rgba: (r: number, g: number, b: number, a: number?) -> ColorRgba32,
}
-- Zero-alloc MaterialParamBlock128 scalar/vector IDs (D17 §5, floats 0..27; control_words immutable).
declare MaterialParam: {
    read BASE_COLOR_R: number,
    read BASE_COLOR_G: number,
    read BASE_COLOR_B: number,
    read BASE_COLOR_A: number,
    read EMISSIVE_R: number,
    read EMISSIVE_G: number,
    read EMISSIVE_B: number,
    read ALPHA_CUTOFF: number,
    read METALLIC: number,
    read ROUGHNESS: number,
    read NORMAL_SCALE: number,
    read AO_STRENGTH: number,
    read DIELECTRIC_F0: number,
    read CLEARCOAT: number,
    read CLEARCOAT_ROUGH: number,
    read ANISOTROPY: number,
    read ANISO_COS: number,
    read ANISO_SIN: number,
    read SSS_WRAP: number,
    read CEL_STEP: number,
    read TINT_R: number,
    read TINT_G: number,
    read TINT_B: number,
    read RIM_INTENSITY: number,
    read TRANSMISSION: number,
    read THICKNESS: number,
    read UV_SCALE_DISSOLVE: number,
    read CEL_RAMP_ROW: number,
    read VEC_BASE_COLOR: number,
    read VEC_EMISSIVE: number,
    read VEC_SSS_OR_RIM_TINT: number,
}
export type RationalTime = { read frame: string, read rate_num: number, read rate_den: number }

-- AnimCore v2 nominal identifiers & options (zero-alloc Stage.anim v5.1).
export type AnimParamId = string | number
export type AnimTriggerId = string | number
export type MotionStyleId = string | number
export type MontageId = string | number
export type AnimLayerId = string | number
export type EffectorId = string
export type FaceTargetId = string | number
export type ExpressionId = string | number
export type HandPresetId = string | number
export type SkinChannelId = string | number
export type HumanBoneId = string | number
export type PhysicsAnimProfileId = string | number
export type SocketId = string
export type ChooserTag = string
export type PoseSetTag = string
export type MontageOpts = { read slot: string?, read rate: number?, read blend_in_ticks: Ticks?, read blend_out_ticks: Ticks?, read start_section: string? }
export type IkTargetOpts = { read rot_euler: vector?, read pole: vector?, read weight: Norm01?, read space: IkSpace?, read blend_ticks: Ticks? }
export type AnimStateView = { read state_hash: number, read normalized_time: Norm01, read blending: boolean, read cadence: PoseCadence }

-- RenderCore v2 concrete Stage DTOs (v5.2).
export type GiParamsSpec = { read quality: GiQuality?, read bounce_scale: number?, read sky_bounce: number?, read normal_bias_m: Meters?, read indoor_blend: Norm01? }
export type ShadowParamsSpec = { read max_dist_m: Meters?, read cascade_bias: number?, read normal_bias_m: Meters?, read contact_shadow_len_m: Meters?, read softness: Norm01? }
export type RenderCapsView = { read max_local_lights: number, read max_decals: number, read supports_kuwahara: boolean, read supports_volumetric_clouds: boolean, read supports_bokeh_dof: boolean, read supports_hdr10: boolean, read supports_radiance_cascades: boolean, read supports_transmission: boolean }
export type HeroLightRigSpec = { read key_dir: vector, read key_color: vector, read key_intensity: number, read rim_color: vector?, read rim_intensity: Norm01?, read shadow_tint: vector?, read azimuth_clamp_deg: Degrees?, read elevation_clamp_deg: Degrees?, read catchlight: boolean? }
export type AtmoSkySpec = { read sky_model: SkyModel, read rayleigh_scale: number?, read mie_scale: number?, read mie_anisotropy: number?, read ozone_scale: number?, read aerial_perspective_m: Meters?, read horizon_tint: vector?, read zenith_tint: vector? }
export type CloudSpec = { read coverage: Norm01, read density: Norm01, read base_alt_m: Meters?, read top_alt_m: Meters?, read wind_vel: vector?, read silver_lining: Norm01?, read cel_step: Norm01? }
export type FogSpec = { read density: number, read height_falloff: number, read start_dist_m: Meters, read inscatter_color: vector, read anisotropy: Norm01?, read volumetric_enabled: boolean? }
export type WaterOpticsSpec = { read absorption_rgb: vector, read scatter_rgb: vector, read foam_threshold: Norm01?, read caustic_intensity: Norm01?, read planar_reflection: boolean? }
export type LightClusterStatsView = { read active_lights: number, read tier_cap: number, read shadow_tiles_used: number, read shadow_tiles_cap: number, read refused_count: number }
export type BloomSpec = { read intensity: Norm01, read threshold: number, read knee: Norm01?, read scatter: Norm01?, read halation: Norm01?, read halation_tint: vector? }
export type ExposureSpec = { read ev_bias: Ev100, read auto_adapt: boolean?, read min_ev: Ev100?, read max_ev: Ev100?, read speed_up: number?, read speed_down: number? }
export type BokehDofSpec = { read enabled: boolean, read focus_dist_m: Meters, read f_stop: FStop, read focal_length_mm: Millimeters?, read max_coc_half_px: number?, read bokeh_thresh: number? }
export type StrobeBudgetView = { read flashes_in_last_sec: number, read max_flashes_per_sec: number, read reduced_flashes_active: boolean, read daltonize_mode: string }
export type DecalOpts = { read opacity: Norm01?, read fade_sec: Seconds?, read lifetime_sec: Seconds?, read blend: DecalBlend?, read priority: number?, read emissive_rgb: vector? }
export type DecalPoolStatsView = { read active_count: number, read tier_cap: number }
export type GpuPassStatsView = { read pass_name: string, read gpu_ms_p50: number, read gpu_ms_p95: number, read draw_calls: number, read triangles: number, read meshlets_culled_pct: number }
export type RenderGraphStatsView = { read total_gpu_ms: number, read pass_count: number, read transient_rt_bytes: number, read aliased_saved_bytes: number, read external_dram_mb: number }
export type VramStatsView = { read total_vram_bytes: number, read budget_bytes: number, read textures_bytes: number, read geometry_bytes: number, read rt_pool_bytes: number, read streaming_headroom_bytes: number }
export type PsoStatsView = { read active_psos: number, read tier_cap: number, read compute_psos: number, read runtime_compiles: number, read warmup_sealed: boolean }

export type MandateInfoView = { read key: string, read kind: string, read expires_tick: Ticks, read external_party: CitizenId }
export type ActionRouteSpec = { read op: string, read key: string?, read variant: string?, read target: string?, read param: number? }
export type HudTargetFields = { read hp: string?, read name: string?, read gauge: string?, read prompt: string? }
export type ObjectiveBindFields = { read title: string?, read count: string?, read target: string?, read quest: string?, read objective: string? }
export type PanelVisibleCond = { read flag: string, read equals: boolean | number }
export type PanelBindFields = { read visible_when: PanelVisibleCond?, read title: string? }
export type ListBindSpec = { read item_template: string, read source_key: string, read max_items: number? }
export type ViewModelBindDesc = { read fields: { [string]: string }, read update_hz: number? }
export type ConsentDialogRequest = { read kind: string, read mandate: MandateSlot?, read subject: CitizenId?, read player_slot: PlayerSlotId?, read title_key: string?, read body_key: string? }
export type VfxReceiptBindDesc = { read effect: string, read scale_by: string? }
export type FoleyBindDesc = { read event: string?, read gain_by: string?, read is_shatter: boolean?, read material: string?, read cue: string?, read max_dist_m: Meters?, read chatter_ms: number? }
export type MaterialBindDesc = { read param: string, read source: string }
export type FoleyContactView64 = { read count: number, read total_impulse_ns: NewtonSeconds, read max_speed_mps: MetersPerSec, read dominant_mat_id: number, read surface_flags: number }
export type BeatInfoView = { read bpm: number, read beat: number, read bar: number, read phase: number }
export type SafeAreaInsets = { read top: number, read bottom: number, read left: number, read right: number }
export type VmStatsView = { read live_bytes: number, read hook_allocs: number, read fuel_used: number }
export type MemoryStatsView = { read slab_used_bytes: number, read slab_cap_bytes: number }
export type FrameBudgetView = { read stage_us: number, read budget_us: number, read zero_vm_ratio: number }
export type LayoutPatch = {
    read x: Pixels?,
    read y: Pixels?,
    read w: Pixels?,
    read h: Pixels?,
    read opacity: Norm01?,
    read scale: number?,
    read rot_deg: Degrees?,
    read visible: boolean?,
    read isolated: boolean?,
    read theme_token: string?,
}
-- Pillar 05 v5.6 Stage enums & BitMask64 flag tables (UX/Audio/Loc/A11y/Studio/Platform).
export type ThermalTier = "nominal" | "fair" | "serious" | "critical"
export type InputDeviceFamily = "kb_mouse" | "abxy_hid" | "cross_circle_hid" | "bayx_hid" | "steam_deck" | "touch"
export type DaltonizeMode = "off" | "protanopia" | "deuteranopia" | "tritanopia" | "achromatopsia"
export type DrcProfile = "home" | "portable" | "night"
export type MusicQuantizeGrid = "immediate" | "beat" | "bar" | "next_entry" | "phrase"
export type UiLensMode = "default" | "lore_codex" | "tactical_grid" | "cartography" | "high_contrast_aaa"
export type A11yRole = "window" | "panel" | "button" | "toggle" | "slider" | "label" | "list" | "list_item" | "dialog" | "alert" | "tab" | "meter" | "text_input"
export type SdhPriority = "ambient" | "dialogue" | "combat_cue" | "critical_threat"
export type TextWritingMode = "horizontal_tb" | "vertical_rl" | "vertical_lr"
export type NumberFormatStyle = "decimal" | "percent" | "compact" | "ordinal" | "currency"
export type LookDevMode = "lit" | "albedo_checker" | "roughness" | "metallic" | "normals" | "overdraw" | "tbdr_tiles" | "ml_emulation"
export type PackDeliveryState = "installed" | "queued" | "downloading" | "verifying" | "paused" | "error" | "not_installed"
export type DynamicTexFormat = "r8_unorm" | "rgba8_unorm" | "rgba16_float"
export type A11yFlag = number
declare A11yFlag: {
    read SCREEN_READER: A11yFlag,
    read MENU_TTS: A11yFlag,
    read SDH_CAPTIONS: A11yFlag,
    read HIGH_CONTRAST: A11yFlag,
    read REDUCE_MOTION: A11yFlag,
    read PHOTOSENSITIVE_SAFE: A11yFlag,
    read DYSLEXIA_FONT: A11yFlag,
    read ONE_HANDED: A11yFlag,
    read mask: (...A11yFlag) -> BitMask64<A11yFlag>,
}
export type StudioOverlayFlag = number
declare StudioOverlayFlag: {
    read OFPA_CELLS: StudioOverlayFlag,
    read UI_DAMAGE_TILES: StudioOverlayFlag,
    read AUDIO_PORTALS: StudioOverlayFlag,
    read CAUSAL_LINKS: StudioOverlayFlag,
    read A11Y_BOUNDS: StudioOverlayFlag,
    read HEATMAP_T17A: StudioOverlayFlag,
    read mask: (...StudioOverlayFlag) -> BitMask64<StudioOverlayFlag>,
}
export type LocScalar = string | number | boolean
export type LocArgs = { [string]: LocScalar }
export type SkillRollView = { read passed: boolean, read total: number, read dc: number, read margin: number }
-- SapphireHostApi v5.4 L5 Visual-Only Parallel Jobs DTOs (`SC11`, Stage.render bit 7).
export type StageSoaTableView<T = StructRef64> = { read len: (self: StageSoaTableView<T>) -> number, read at: (self: StageSoaTableView<T>, row: number) -> T?, read lane: (self: StageSoaTableView<T>) -> T }
export type StageCmdSink = { read emit: (self: StageCmdSink, op: number, target_id: number, pos: vector, aux0: number?, aux1: number?, flags: number?) -> () }
export type StageJobUniforms = { [string]: number | boolean | vector }
export type StageSoaBinding<T = StructRef64> = { [string]: StageSoaTableView<T> }
export type StageJobOpts = { read phase: JobPhase?, read chunk: number?, read max_cmds_per_chunk_mc: number, read max_cmds_per_chunk_da: number, read aot: boolean? }
export type StageKernelFn<T = StructRef64, U = StageJobUniforms> = (lane: T, uniforms: U, cmds: StageCmdSink) -> ()
export type StageJobStatsView = { read chunks_run: number, read cmds_emitted: number, read strobe_clamped: number, read fuel_used: number, read fuel_cap: number }

export type StageSignal<T, K> = setmetatable<{}, {
    read __metatable: "StageEvent",
    read signature: () -> (T, K),
}>
export type DirectStageSignal<T, K> = StageSignal<T, K> & ((fn: (T) -> ()) -> ())
"""

_V5_COOK_PREAMBLE = """export type IntimacyPresentation = "fade_to_black"
export type SocialNormMode = "canonical" | "relaxed" | "strict" | "strict_witness_law"
export type TutorialHintMode = "full" | "minimal" | "off" | "adaptive_contextual"
export type RenderWorkflow = "standard_pbr" | "stylized_pbr" | "anime_character"
export type AlphaMode = "opaque" | "mask" | "blend" | "transmission_dt"
export type Tonemapper = "anime_film" | "agx" | "khronos_pbr_neutral"
export type SkyModel = "anime_stylized" | "neutral_physical"
export type DecalBlend = "pbr_full" | "albedo_only" | "normal_only" | "emissive_add" | "wetness_puddle"
export type MotionType = "static" | "kinematic" | "dynamic"
export type CcdMode = "discrete" | "linear_cast"
export type ShapeKind = "sphere" | "box" | "capsule" | "cylinder" | "convex_hull" | "mesh_asset" | "compound"
export type VehicleArchetype = "wheeled" | "tracked" | "motorcycle" | "watercraft" | "aircraft" | "moving_platform"
export type RagdollBodyMode = "kinematic" | "spring_anchored" | "tracked" | "limp"
export type PolityForm = "monarchy" | "republic" | "parliament" | "oligarchy" | "theocracy" | "junta" | "syndicate" | "sect" | "megacorp" | "technocracy" | "federation" | "custom"
export type LawModality = "obligatory" | "permitted" | "forbidden" | "immune"
export type SanctionKind = "fine" | "seize" | "warrant" | "exile" | "imprison" | "revoke_office" | "reputation" | "none"
export type TreatyKind = "alliance" | "non_aggression" | "trade_pact" | "vassalage" | "embargo" | "tribute" | "open_borders" | "mutual_defense" | "secret_pact"
export type NeedKind = "hunger" | "energy" | "hygiene" | "social" | "comfort" | "fun" | "safety"
export type SocialAxis = "affinity" | "trust" | "respect" | "fear" | "familiarity" | "romance" | "jealousy" | "rivalry" | "commitment" | "custom_0" | "custom_1" | "custom_2"
export type SocialStatus = "stranger" | "acquaintance" | "friend" | "crush" | "dating" | "exclusive" | "engaged" | "married" | "secret_affair" | "ex" | "rival"
export type RoutineActivity = "sleep" | "eat" | "work" | "commute" | "shop" | "socialize" | "study" | "worship" | "patrol" | "rest" | "festival" | "travel" | "flee" | "custom"
export type CommodityClass = "staple" | "luxury" | "raw_material" | "crafted" | "fuel" | "medicine" | "contraband" | "service"
export type FieldChannel = "thermal" | "moisture" | "aether" | "toxin" | "light" | "sound" | "scent" | "miasma"
export type SeasonKind = "spring" | "summer" | "autumn" | "winter"
export type WorldForgePreset = "high_fantasy" | "sci_fi_opera" | "reverse_isekai" | "litrpg" | "cozy_slow_life" | "academy_politics" | "custom"
export type UiLensMode = "default" | "lore_codex" | "tactical_grid" | "cartography" | "high_contrast_aaa"
export type DaltonizeMode = "off" | "protanopia" | "deuteranopia" | "tritanopia" | "achromatopsia"
export type DrcProfile = "home" | "portable" | "night"
export type MusicQuantizeGrid = "immediate" | "beat" | "bar" | "next_entry" | "phrase"
export type A11yRole = "window" | "panel" | "button" | "toggle" | "slider" | "label" | "list" | "list_item" | "dialog" | "alert" | "tab" | "meter" | "text_input"
export type SdhPriority = "ambient" | "dialogue" | "combat_cue" | "critical_threat"
export type SimProfileKind = "mobile_compact_25k" | "desktop_aaa_500k" | "mobile_high_100k"
export type TimeControlPolicy = "host_only" | "unanimous_vote" | "local_sleep"
export type LookDevMode = "lit" | "albedo_checker" | "roughness" | "metallic" | "normals" | "overdraw" | "tbdr_tiles" | "ml_emulation"
export type DynamicTexFormat = "r8_unorm" | "rgba8_unorm" | "rgba16_float"
export type CustomShaderStage = "fragment_surface" | "fullscreen_post" | "compute"
export type ComputeFallbackKind = "stage_job_simd" | "cpu_tile_graph" | "disable_optional"
declare extern type ActorRef with end
declare extern type CondExpr with end

export type ActionDefSpec = {
    read context: string?,
    read route: string?,
    read op: string?,
    read signal: string?,
    read sim_signal: string?,
    read on_press_flag: string?,
}
export type ActionBundleSpec = {
    read key: string,
    read context: string,
    read route: string,
    read op: string,
    read sim_signal: string,
    read on_press_flag: string?,
}
export type QuestChoiceTrigger = { read dialogue: string, read panel: string, read choice: string }
export type QuestDefeatTrigger = { read boss: string, read role: string }
-- An objective has at most one of on_action, on_choice and on_boss_defeat (SAP015).
export type QuestObjectiveSpec = {
    read key: string,
    read count: number?,
    read on_action: string?,
    read on_choice: QuestChoiceTrigger?,
    read on_boss_defeat: QuestDefeatTrigger?,
}
export type QuestDefSpec = { read key: string, read repeatable: boolean?, read objectives: { QuestObjectiveSpec } }
export type BossPhaseSpec = { read id: number, read brain: string, read move: string }
export type BossDefSpec = { read key: string, read actor: ActorRef, read phases: { BossPhaseSpec } }
export type DialogueFlagWrite = { read flag: string, read value: number }
export type DialogueFaceSpec = { read role: string, read expression: string, read weight: number?, read blend: number? }
export type DialogueChoiceSpec = {
    read id: string,
    read line_key: string,
    read to: string?,
    read when: CondExpr?,
    read set: { DialogueFlagWrite }?,
}
export type DialogueBranchSpec = { read when: CondExpr, read to: string }
export type DialogueBonusSpec = { read when: CondExpr, read add: number }
-- One stable roll for each emitted turn. It passes when the die face plus bonus plus the add of
-- each true bonuses row is at least dc. pass and fail name nodes.
export type DialogueCheckSpec = {
    read key: string,
    read kind: number?,
    read dc: number,
    read sides: number,
    read bonus: number?,
    read bonuses: { DialogueBonusSpec }?,
    read pass: string,
    read fail: string,
}
-- A line node has speaker and line_key, then at most one of next, choices and check. With none of
-- them the conversation ends. A branch node has only branch and otherwise: it takes the first arm
-- that holds, else otherwise.
export type DialogueNodeSpec = {
    read speaker: string?,
    read line_key: string?,
    read vo: string?,
    read faces: { DialogueFaceSpec }?,
    read mouth: string?,
    read set: { DialogueFlagWrite }?,
    read next: string?,
    read choices: { DialogueChoiceSpec }?,
    read branch: { DialogueBranchSpec }?,
    read otherwise: string?,
    read check: DialogueCheckSpec?,
}
export type DialogueDefSpec = { read key: string, read entry: string?, read opens_on: string?, read nodes: { [string]: DialogueNodeSpec }? }
-- SO6 Seal #4 complete contract (intimacy_presentation = "fade_to_black" mandatory).
export type ExperienceDialsSpec = {
    read intimacy_presentation: IntimacyPresentation,
    read social_norm_enforcement: SocialNormMode?,
    read tutorial_hint_mode: TutorialHintMode?,
    read difficulty: number?,
    read pacing: number?,
    read economy_scale: number?,
}
export type PackManifestSpec = { read id: string, read version: string, read mobile_compatible: boolean?, read dependencies: ({ [string]: string } | { string })? }
export type PatchOpKind = "add" | "replace" | "remove" | "ModifyWeightMul" | "ModifyWeightAdd" | "Append" | "RemoveByKey" | "InsertBefore" | "InsertAfter"
export type PatchOpSpec = { read op: PatchOpKind, read path: string?, read key: string?, read mul: number?, read value: (number | string | boolean)? }
export type PatchTableSpec = { read target: string, read ops: { PatchOpSpec } }
export type UiDefSpec = { read anchor: string?, read size: { number }?, read radius: number?, read theme_token: string? }
export type InputMapSpec = { read key: string, read context: string, read route: string, read chord: string? }
export type CameraRigSpec = { read fov_deg: Degrees?, read distance: Meters?, read damping: number?, read focal_length_mm: Millimeters?, read f_stop: FStop?, read sensor_width_mm: Millimeters?, read near_m: Meters?, read far_m: Meters?, read spring_probe_radius_m: Meters?, read letterbox_ratio: number? }
export type MaterialTextureSlotsSpec = { read albedo: string?, read normal: string?, read orm: string?, read emissive: string?, read coat_aniso: string? }
export type MaterialDefSpec = { read workflow: RenderWorkflow?, read shader: string?, read alpha_mode: AlphaMode?, read base_color: { number }?, read metallic: Norm01?, read roughness: Norm01?, read emissive: { number }?, read clearcoat: Norm01?, read clearcoat_roughness: Norm01?, read anisotropy: Norm01?, read sss_wrap: Norm01?, read cel_step: Norm01?, read rim_intensity: number?, read double_sided: boolean?, read textures: MaterialTextureSlotsSpec? }
export type LightingPresetSpec = { read sky_model: SkyModel?, read sun_dir: { number }?, read sun_color: { number }?, read sun_lux: number?, read fog_density: number?, read cloud_coverage: Norm01? }
export type PostProfileSpec = { read tonemap: Tonemapper?, read bloom_intensity: Norm01?, read bloom_threshold: number?, read exposure_ev: Ev100?, read lut_key: string?, read paper_white_nits: Nits? }
export type VfxSheetSpec = { read atlas_key: string, read rows: number, read cols: number, read sharp_layer: boolean?, read tboc_priority: number? }
export type DecalAtlasSpec = { read texture_key: string, read blend: DecalBlend?, read max_active: number?, read entries: { string } }
export type CustomEventDefSpec = { read fields: { [string]: "number" | "string" | "boolean" | "vector" | "handle" }, read max_per_tick: number? }
export type StateTreeDefSpec = { read root: string, read states: { [string]: { read evaluator: string?, read transition: string? } } }
-- Concrete cook definition specs (strict domain-typed schemas).
export type CookMeta = { read key: string, read label: string?, read tags: { string }? }
export type ActorDefSpec = CookMeta & { read hp: number?, read faction: string?, read rig: string? }
export type CodexEntrySpec = CookMeta & { read category: string?, read body_key: string? }
export type CollisionLayersSpec = CookMeta & { read layers: { string }, read collides_with: { [string]: { string } }? }
export type PhysicsMaterialSpec = CookMeta & { read static_friction: number, read dynamic_friction: number, read restitution: Norm01, read density_kg_m3: Kilograms?, read acoustic_surface: string?, read tire_grip_mul: number?, read buoyancy_drag: number?, read fracture_toughness_j_m2: Joules? }
export type VehicleDefSpec = CookMeta & { read archetype: VehicleArchetype, read mass_kg: Kilograms, read com_offset: { number }?, read wheel_count: number?, read max_torque_nm: NewtonMeters?, read suspension_hz: number?, read suspension_damping: number?, read seat_count: number? }
export type DestructibleDefSpec = CookMeta & { read chunk_asset: string, read break_force_n: Newtons, read break_energy_j: Joules, read debris_budget: number?, read anchor_mask: number? }
export type RagdollProfileSpec = CookMeta & { read default_mode: RagdollBodyMode, read drive_freq_hz: number, read damping_ratio: number, read max_torque_nm: NewtonMeters, read regions: { string }? }
export type ContraptionDefSpec = CookMeta & { read slots: number?, read power_budget: number? }
export type CreatureDefSpec = CookMeta & { read habitat: string?, read stature: number? }
export type CurrencyDefSpec = CookMeta & { read symbol: string, read precision: number? }
export type DomainPackSpec = CookMeta & { read version: string, read modules: { string }? }
export type DungeonDefSpec = CookMeta & { read floors: number?, read seed_salt: number? }
export type EconomyRulesSpec = CookMeta & { read tax_bps: Bps?, read tariff_bps: Bps?, read inflation_cap: number?, read currency_key: string?, read allow_credit: boolean? }
export type EntityDefSpec = CookMeta & { read mass_g: number?, read archetype: string? }
export type ItemDefSpec = CookMeta & { read mass_g: number?, read max_stack: number?, read slot: string? }
export type LawCodeSpec = CookMeta & { read statutes: { string }, read default_modality: LawModality?, read appeals_enabled: boolean? }
export type LootTableSpec = CookMeta & { read rolls: number?, read entries: { string } }
export type MandatePolicySpec = CookMeta & { read quorum: number?, read duration_days: SimDays?, read veto_threshold_bps: Bps? }
export type MarriageLawSpec = CookMeta & { read consent_required: boolean, read max_spouses: number?, read min_age_years: SimYears?, read dowry_bps: Bps? }
export type MasteryTreeSpec = CookMeta & { read root_node: string, read max_rank: number? }
export type MovesetDefSpec = CookMeta & { read weapon_class: string, read moves: { string } }
export type PolityDefSpec = CookMeta & { read capital: string?, read law_code: string?, read form: PolityForm?, read tax_bps: Bps?, read tariff_bps: Bps?, read currency_key: string? }
export type ProjectileDefSpec = CookMeta & { read speed_mps: MetersPerSec, read radius_m: Meters }
export type RecipeDefSpec = CookMeta & { read output_item: string, read station: string? }
export type ResourcePoolDefSpec = CookMeta & { read max_value: number, read regen_per_sec: number? }
export type RuleOverrideTraitSpec = CookMeta & { read domain: string, read priority: number? }
export type SaveMigrationSpec = CookMeta & { read from_version: number, read to_version: number }
export type SkillDefSpec = CookMeta & { read attribute: string?, read max_level: number? }
export type SocialCustomsSpec = CookMeta & { read norms: { string }, read formality_bps: Bps?, read rumor_decay_days: SimDays? }
export type SocialMicrotheorySpec = CookMeta & { read weight: number, read trigger: string, read axis: SocialAxis?, read delta_q15: AxisQ15? }
export type StoryletDefSpec = CookMeta & { read priority: number?, read cooldown_ticks: Ticks?, read min_era_years: SimYears? }
export type StringsDefSpec = CookMeta & { read locale: string, read entries: { [string]: string } }
export type WorldDefSpec = CookMeta & { read seed: number?, read era_years: SimYears?, read preset: WorldForgePreset?, read days_per_year: SimDays? }
-- SapphireHostApi v5.4 Value Struct & SoA Table Cook Schemas (`SC8`, `SC11`).
export type StructFieldSpec = { read name: string, read kind: StructFieldType, read offset: number? }
export type ValueStructSpec = { read fields: { StructFieldSpec }, read align: number?, read layout: string? }
export type SoaTableSpec = { read struct_name: string, read capacity_mc: number, read capacity_da: number, read rollback: RollbackTier, read double_buffered: boolean?, read hot_near_cap: number? }
export type StageValueStructSpec = { read fields: { StructFieldSpec }, read align: number?, read layout: string? }
export type StageSoaTableSpec = { read struct_name: string, read capacity_mc: number, read capacity_da: number }
-- SapphireHostApi v5.5 Living-World Declarative Cook Schemas (`D23`/`D26`–`D29`/`D32`–`D34`/`D37`).
export type SocietyDefSpec = CookMeta & { read culture_key: string, read social_axes: { SocialAxis }?, read default_norms: { string }, read household_size_avg: number?, read hospitality_bps: Bps? }
export type DeonticRuleSpec = CookMeta & { read statute_key: string, read modality: LawModality, read sanction: SanctionKind, read action_tag: string, read fine_q16: CurrencyQ16?, read precedence: number?, read pred_guard: string? }
export type RoutineSlotSpec = { read start_min: SimMinutes, read duration_min: SimMinutes, read activity: RoutineActivity, read venue_tag: string?, read priority: number? }
export type RoutineDefSpec = CookMeta & { read role_key: string, read slots: { RoutineSlotSpec }, read seasons: { SeasonKind }?, read rest_need: NeedKind? }
export type CommodityDefSpec = CookMeta & { read class: CommodityClass, read base_price_q16: CurrencyQ16, read spoilage_bps: Bps?, read weight_g: number?, read staple_weight: number? }
export type MarketDefSpec = CookMeta & { read district_key: string, read currency_key: string, read commodities: { string }, read base_tariff_bps: Bps?, read clearing_interval_min: SimMinutes? }
export type TreatyTemplateSpec = CookMeta & { read kind: TreatyKind, read default_duration_days: SimDays, read tariff_delta_bps: Bps?, read mutual_defense: boolean?, read tribute_q16: CurrencyQ16? }
export type BiomeDefSpec = CookMeta & { read temp_base_c: number, read moisture_q8: Q8, read season_amp_c: number?, read carrying_cap_q16: number, read native_species: { string }? }
export type SpeciesDefSpec = CookMeta & { read trophic_level: number, read growth_bps: Bps, read prey_keys: { string }?, read harvest_commodity: string?, read migration_radius_m: Meters? }
export type FieldChannelDefSpec = CookMeta & { read channel: FieldChannel, read diffusivity: Norm01, read decay_bps: Bps, read clamp_min: number?, read clamp_max: number? }
export type RealmSeedSpec = { read key: string, read biome_keys: { string }, read time_dilation: number?, read gravity: number? }
export type PolitySeedSpec = { read key: string, read form: PolityForm, read society_key: string, read district_count: number, read tax_bps: Bps? }
export type WorldForgePresetSpec = CookMeta & { read preset: WorldForgePreset, read history_years: SimYears, read seed: number, read realms: { RealmSeedSpec }, read polities: { PolitySeedSpec }, read citizen_target: number? }
export type EmergentObjectiveSpec = { read key: string, read kind: string, read target_role: string, read count: number? }
export type EmergentQuestSpec = CookMeta & { read trigger_event: string, read min_unrest_q8: Q8?, read cooldown_days: SimDays?, read reward_q16: CurrencyQ16?, read objectives: { EmergentObjectiveSpec } }
-- SapphireHostApi v5.6 Pillar 05 UX/Audio/A11y/Studio/Save/Co-op/LiveOps Cook Schemas (strictly typed).
export type UiThemeDefSpec = { read lens: UiLensMode?, read paper_white_nits: Nits?, read min_contrast_ratio: number?, read font_family: string?, read high_contrast_aaa: boolean?, read tokens: { [string]: ColorRgba32 }? }
export type UiSpringPresetSpec = { read name: string, read stiffness: number, read damping: number, read mass: number?, read on2s: boolean? }
export type UiMotionGraphDefSpec = { read springs: { UiSpringPresetSpec }, read respect_reduce_motion: boolean?, read max_active_springs: number? }
export type AudioBusDefSpec = { read parent: string?, read gain_db: Decibels?, read max_voices: number?, read lpf_hz: Hertz?, read pause_immune: boolean? }
export type MixSnapshotDefSpec = { read bus_gains_db: { [string]: Decibels }, read fade_ms: Milliseconds?, read drc_profile: DrcProfile? }
export type MusicGraphDefSpec = { read bpm: number, read beats_per_bar: number, read default_grid: MusicQuantizeGrid, read stems: { string }, read pickup_beats: number? }
export type SoundPatchDefSpec = { read max_cycles: number, read sample_rate_hz: Hertz?, read params: { string }, read anti_denormal: boolean? }
export type A11yPresetDefSpec = { read daltonize: DaltonizeMode?, read daltonize_severity: Norm01?, read ui_scale_pct: number?, read reduce_motion: boolean?, read menu_tts: boolean?, read sdh_min_priority: SdhPriority?, read camera_shake: Norm01? }
export type StudioPanelDefSpec = { read title_loc_key: string, read default_lookdev: LookDevMode?, read dock_slot: string?, read dev_only: boolean? }
export type LiveOpsEventWindowSpec = { read event_key: string, read start_day: SimDays, read end_day: SimDays, read feature_flag: string? }
export type LiveOpsScheduleSpec = CookMeta & { read content_revision: number, read feature_flags: { [string]: boolean }?, read windows: { LiveOpsEventWindowSpec } }
export type SaveSchemaDefSpec = CookMeta & { read schema_version: number, read max_dirty_stripes: number?, read wal_barriers: number?, read prepared_continue: boolean? }
export type CoopPolicyDefSpec = CookMeta & { read profile: SimProfileKind, read max_players: number, read time_control: TimeControlPolicy, read max_rollback_ticks: Ticks?, read allow_solo_coop_switch: boolean? }
-- SapphireHostApi v5.7 Procedural Graphics & Luau PCG Cook Schemas (strictly typed).
export type TerrainGraphNodeSpec = { read id: string, read op: string, read inputs: { string }?, read freq_q16: Q16?, read amp_q16: Q16?, read noise_kind: NoiseKind? }
export type TerrainGraphSpec = { read seed: number, read tile_size_m: Meters, read base_freq_q16: Q16, read max_octaves: number, read nodes: { TerrainGraphNodeSpec }, read preserve_authored_strokes: boolean? }
export type ErosionPassSpec = { read iterations: number, read rain_q16: Q16, read sediment_cap_q16: Q16, read thermal_talus_q16: Q16, read active_tile_threshold_q16: Q16, read priority_flood: boolean }
export type ScatterRuleSpec = { read biome_key: string, read min_radius_m: Meters, read max_slope_deg: Degrees, read moisture_min_q8: Q8, read road_exclusion_m: Meters, read morton_cluster_size: number, read prefab_keys: { string } }
export type WfcTileSpec = { read id: number, read weight: number, read allow_rot90: boolean?, read socket_n: number, read socket_e: number, read socket_s: number, read socket_w: number }
export type WfcRulesetSpec = { read max_wfc_tiles: number, read tile_size_m: Meters, read lead_ticks: Ticks, read require_connectivity: boolean, read tiles: { WfcTileSpec } }
export type GrammarProdSpec = { read symbol: string, read rule: string, read weight: number?, read max_depth: number? }
export type GrammarRuleSpec = { read style_key: string, read max_grammar_depth: number, read lot_min_m: Meters, read collar_stitch_bs2: boolean, read productions: { GrammarProdSpec } }
export type ShaderGraphNodeSpec = { read id: string, read op: string, read inputs: { string }?, read param_slot: number? }
export type MaterialGraphParamSpec = { read name: string, read slot: number, read default_val: number }
export type MaterialGraphSpec = { read workflow: RenderWorkflow, read max_nodes: number, read mobile_prune: boolean, read nodes: { ShaderGraphNodeSpec }, read params: { MaterialGraphParamSpec } }
export type VfxGraphSpec = { read max_particles_ml: number, read max_particles_dh: number, read max_nodes: number, read nodes: { ShaderGraphNodeSpec }, read strobe_safe: boolean }
export type CustomShaderSpec = { read stage: CustomShaderStage, read wgsl_asset: string, read entry_point: string, read tiers: { "DL" | "DH" }, read mobile_fallback: RenderWorkflow, read max_samplers: number, read single_exit_verified: boolean }
export type ComputeKernelSpec = { read wgsl_asset: string, read entry_point: string, read workgroup_size: { number }, read workgroup_sram_bytes: number, read ssbo_bindings: number, read tiers: { "DL" | "DH" }, read mobile_fallback: ComputeFallbackKind, read readback: false }
-- SapphireHostApi v5.8 Pillar-02 Mount, Swarm, Cinema & Animation Cook Schemas (strictly typed).
export type MountSeatSpec = { read socket: string, read is_driver: boolean?, read ik_hands: { string }? }
export type MountProfileSpec = { read label: string?, read flight_capable: boolean?, read max_speed_mps: MetersPerSec, read stall_speed_mps: MetersPerSec?, read climb_rate_mps: MetersPerSec?, read turn_rate_deg_s: Degrees?, read max_stamina: Norm01?, read seats: { MountSeatSpec }? }
export type SwarmArchetypeSpec = { read label: string?, read max_boids_ml: number, read max_boids_dh: number, read sep_weight: number, read align_weight: number, read cohesion_weight: number, read vat_clip_key: string? }
export type CinemaGrammarShot = "establishing" | "ots" | "two_shot" | "dutch_tilt" | "dolly_zoom" | "whip_pan" | "rack_focus" | "cutin"
export type CinemaAspect = "ratio_16_9" | "scope_2_39" | "vertical_9_16" | "academy_4_3"
export type MovieSequenceSpec = { read rate_num: number, read rate_den: number, read duration_frames: number, read aspect: CinemaAspect?, read cast_roles: { string }?, read default_shot: CinemaGrammarShot? }
export type CutinPresetSpec = { read camera_shot: CinemaGrammarShot?, read duration_sec: Seconds, read max_flashes: number, read flash_nits_cap: Nits?, read spatial_halo_px: Pixels?, read aspect: CinemaAspect?, read strobe_safe: boolean }
export type PoseCadence = "on1s" | "on2s" | "on3s" | "auto_lod" | "dynamic_action" | "rational"
export type AnimChooserEntrySpec = { read tags: { string }, read clip_key: string, read priority: number?, read cadence: PoseCadence? }
export type AnimChooserSpec = { read fallback_clip: string, read entries: { AnimChooserEntrySpec } }
export type IkChainSpec = { read name: string, read root_bone: string, read tip_bone: string, read max_stretch: number? }
export type IkRigSpec = { read skeleton_key: string, read chains: { IkChainSpec }, read foot_lock: boolean?, read angular_limit_deg: Degrees? }
"""


def _render_query_builder(idl):
    lines = [
        "export type QueryHit<T> = { read actor: T, read entity: T, read pos: vector, read dist_sq: number, read hp: number }",
        "export type QueryBuilder<T> = {",
    ]
    for m in sorted(idl["members"], key=lambda row: row["name"]):
        if m["domain"] != "sapphire.query" or not m["name"].startswith(":"):
            continue
        verb = m["name"][1:]
        fntype = _luau_fn_type(m)
        if fntype.startswith("<T>("):
            fntype = fntype[3:]
        elif fntype.startswith("<"):
            idx = fntype.index("(")
            fntype = fntype[idx:]
        if fntype.startswith("()"):
            typed = "(self: QueryBuilder<T>)" + fntype[2:]
        else:
            typed = "(self: QueryBuilder<T>, " + fntype[1:]
        lines.append(f"    read {verb}: {typed},")
    lines.append("}")
    # Luau rejects QueryBuilder<Actor> inside QueryBuilder<T>, so the Actor form is its own type.
    head = next(i for i, line in enumerate(lines) if line.startswith("export type QueryBuilder<T>"))
    generic = [line.replace("QueryBuilder<Actor>", "ActorQueryBuilder") for line in lines[head:]]
    actor = ["export type ActorQueryBuilder = {"] + [
        re.sub(r"\bT\b", "Actor", line).replace("QueryBuilder<Actor>", "ActorQueryBuilder") for line in lines[head + 1:]]
    return "\n".join([*lines[:head], *actor, *generic])


def _render_v5_sim_body(idl):
    sim_domains = {d["namespace"]: d for d in idl["sim_domains"] if d["mode"] == "sim"}
    members_by_mod = defaultdict(list)
    for m in idl["members"]:
        if m["domain"] not in sim_domains:
            continue
        name = m["name"]
        if name.startswith(":") or ":" in name:
            continue
        mod, _, verb = name.rpartition(".")
        if mod in ("Rule", "Events", "Tx"):
            continue
        members_by_mod[mod].append((verb, _luau_fn_type(m)))

    sim_events = [e for e in idl["events"] if e["mode"] == "sim"]
    events_by_mod = defaultdict(list)
    flat_event_lines = []
    for ev in sim_events:
        sig = ev["name"].removeprefix("Events.")
        fields = ", ".join(f"read {f}" for f in ev.get("payload_fields", ("tick: Ticks",)))
        payload = "{ " + fields + " }"
        filt = ev.get("filter_type", "")
        if filt:
            if ev.get("keyed_result_for"):
                filt_arg = f", {filt.rstrip('?')}"
            elif filt.endswith("?"):
                filt_arg = f", {filt}"
            else:
                filt_arg = f", {filt}?"
        else:
            filt_arg = ""
        sig_t = f'Signal<{payload}, "{sig}"{filt_arg}>'
        flat_event_lines.append(f"    read {sig}: {sig_t},")
        alias = ev.get("domain_alias", "")
        parts = alias.split(".")
        if len(parts) == 3 and parts[0] == "Events":
            events_by_mod[parts[1]].append((parts[2], sig_t))

    lines = [_render_query_builder(idl)]
    lines.append("""export type Signal<T, K, F...> = setmetatable<{}, {
    read __metatable: "Event",
    read signature: () -> (T, K, F...),
}>

export type PatronTenet = number
export type SchemeNode = number
export type RulePriority = "critical" | "gameplay" | "flavor" | "early" | "normal" | "late" | number
export type RuleCoalesce = "none" | "per_tick"
export type ClaimResultPayload = {
    read key: string,
    read operation: string,
    read outcome: string,
    read current: boolean,
    read seat: number,
    read rider: Actor?,
    read mount: Actor?,
    read fact: FactId?,
    read quest: QuestId?,
    read joint: JointHandle?,
    read body: RigidBody?,
    read sensor: SensorVolume?,
}

export type RuleOnOpts<T> = {
    read where: ((T) -> boolean)?,
    read cooldown: Ticks?,
    read priority: RulePriority?,
    read confirmed_only: boolean?,
    read atomic: boolean?,
    read coalesce: RuleCoalesce?,
    read key: string?,
    read on_result: ((ClaimResultPayload) -> ())?,
    read min_impulse_ns: number?,
    read layer_mask: CollisionMask?,
    read min_slip: number?,
}

-- Restored 6-state compile-time Rule FSM (Builder -> Filtered -> Cooled -> Prioritized -> Confirmed -> Atomic).
export type RuleAtomic<T> = {
    read run: (self: RuleAtomic<T>, fn: (T) -> ()) -> (),
}
export type RuleConfirmed<T> = {
    read atomic: (self: RuleConfirmed<T>) -> RuleAtomic<T>,
    read run: (self: RuleConfirmed<T>, fn: (T) -> ()) -> (),
}
export type RulePrioritized<T> = {
    read confirmed_only: (self: RulePrioritized<T>) -> RuleConfirmed<T>,
    read atomic: (self: RulePrioritized<T>) -> RuleAtomic<T>,
    read run: (self: RulePrioritized<T>, fn: (T) -> ()) -> (),
}
export type RuleCooled<T> = {
    read priority: (self: RuleCooled<T>, p: number) -> RulePrioritized<T>,
    read confirmed_only: (self: RuleCooled<T>) -> RuleConfirmed<T>,
    read atomic: (self: RuleCooled<T>) -> RuleAtomic<T>,
    read run: (self: RuleCooled<T>, fn: (T) -> ()) -> (),
}
export type RuleFiltered<T> = {
    read cooldown: (self: RuleFiltered<T>, ticks: Ticks) -> RuleCooled<T>,
    read priority: (self: RuleFiltered<T>, p: number) -> RulePrioritized<T>,
    read confirmed_only: (self: RuleFiltered<T>) -> RuleConfirmed<T>,
    read atomic: (self: RuleFiltered<T>) -> RuleAtomic<T>,
    read run: (self: RuleFiltered<T>, fn: (T) -> ()) -> (),
}
export type RuleBuilder<T> = {
    read where: (self: RuleBuilder<T>, pred: (T) -> boolean) -> RuleFiltered<T>,
    read cooldown: (self: RuleBuilder<T>, ticks: Ticks) -> RuleCooled<T>,
    read priority: (self: RuleBuilder<T>, p: number) -> RulePrioritized<T>,
    read confirmed_only: (self: RuleBuilder<T>) -> RuleConfirmed<T>,
    read atomic: (self: RuleBuilder<T>) -> RuleAtomic<T>,
    read run: (self: RuleBuilder<T>, fn: (T) -> ()) -> (),
}

export type TxContext = {
    read check: (self: TxContext, err: SapphireError?) -> (),
    read require: (self: TxContext, cond: boolean, reason: string) -> (),
}

declare Rule: {
    read on: @RULE_ON@,
    read when: <T, K, F...>(signal: Signal<T, K, F...>, F...) -> RuleBuilder<T>,
}

declare Tx: {
    read run: (fn: (TxContext) -> ()) -> SapphireError?,
}

declare Events: {
    read is_subscribed: <T, K, F...>(signal: Signal<T, K, F...>) -> boolean,
    read remaining_ticks: (key: string) -> Ticks,
    read emit: (slot: number, payload: EventPayloadMap?) -> SapphireError?,
    read once: (ticks: Ticks, fn: () -> ()) -> TimerHandle,
    read every: (ticks: Ticks, fn: () -> ()) -> TimerHandle,
    read after: (ticks: Ticks, fn: () -> ()) -> TimerHandle,""")
    # One signature: with two overloads the analyzer loses the payload type T.
    rule_on = next(m for m in idl["members"] if m["name"] == "Rule.on")
    lines[-1] = lines[-1].replace("@RULE_ON@", _luau_fn_type(rule_on))
    lines.extend(flat_event_lines)
    for mod in sorted(events_by_mod):
        lines.append(f"    read {mod}: {{")
        for verb, sig_t in sorted(events_by_mod[mod]):
            lines.append(f"        read {verb}: {sig_t},")
        lines.append("    },")
    lines.append("}\n")
    lines.append(_V5_SIM_DOMAIN_DTOS)

    for mod in sorted(members_by_mod):
        lines.append(f"declare {mod}: {{")
        if mod == "Physics":
            for cname in (
                "CMD_IMPULSE", "CMD_APPLY_FORCE", "CMD_TORQUE", "CMD_SET_VEL", "CMD_SET_ANG_VEL",
                "CMD_IMPULSE_AT_PT", "CMD_MOVE_KINEMATIC_POS", "CMD_MOVE_KINEMATIC_ROT",
                "CMD_WAKE", "CMD_SLEEP", "CMD_SET_GRAVITY_FACTOR", "CMD_SET_DAMPING",
                "CMD_SET_LAYER_MASK_LO", "CMD_SET_JOINT_MOTOR", "CMD_SET_ACTUATOR",
                "CMD_CHAR_MOVE_WISH", "CMD_CHAR_JUMP", "CMD_CHAR_IMPULSE",
                "CMD_VEHICLE_CONTROLS", "CMD_DESTRUCTIBLE_DAMAGE",
                "RAY_REQ_STRIDE", "RAY_HIT_STRIDE", "RAY_REQ_EX_STRIDE", "RAY_HIT_EX_STRIDE",
                "SWEEP_REQ_STRIDE", "SWEEP_HIT_STRIDE", "PHYS_CMD_STRIDE", "BODY_STATE_STRIDE",
                "WHEEL_CONTACT_STRIDE", "CONTACT_EVENT_STRIDE", "ENTITY_XFORM_STRIDE", "PHYS_DEBUG_CMD_STRIDE",
            ):
                lines.append(f"    read {cname}: number,")
        elif mod == "Jobs":
            for cname in (
                "SIM_CMD_STRIDE", "SKERNEL_HEADER_STRIDE",
                "CMD_DAMAGE", "CMD_IMPULSE", "CMD_STATUS", "CMD_SPAWN_FX",
            ):
                lines.append(f"    read {cname}: number,")
        elif mod == "Social":
            for cname in (
                "CITIZEN_STATE_STRIDE", "SOCIAL_EDGE_STRIDE", "LIVING_CMD_STRIDE",
                "LW_OP_NEED_DELTA", "LW_OP_SFDB_DELTA", "LW_OP_RUMOR_QUEUE", "LW_OP_SCHEDULE_EXC",
                "LW_OP_POLITY_STRAIN", "LW_OP_HABITAT_DELTA", "LW_OP_FIELD_INJECT", "LW_OP_ECON_TARIFF",
            ):
                lines.append(f"    read {cname}: number,")
        elif mod == "Economy":
            for cname in ("MARKET_ROW_STRIDE", "TRADE_ORDER_STRIDE"):
                lines.append(f"    read {cname}: number,")
        elif mod == "Politics":
            lines.append("    read POLITY_STATE_STRIDE: number,")
        elif mod == "Living":
            for cname in ("SCHEDULE_SLOT_STRIDE", "HABITAT_ROW_STRIDE"):
                lines.append(f"    read {cname}: number,")
        elif mod == "Fields":
            for cname in ("FIELD_SAMPLE_STRIDE", "SPELL_IMPULSE_CMD_STRIDE"):
                lines.append(f"    read {cname}: number,")
        elif mod == "World":
            lines.append("    read WATER_WIND_SAMPLE_STRIDE: number,")
        elif mod == "Nav":
            for cname in ("NAV_PATH_REQ_STRIDE", "NAV_PATH_PT_STRIDE"):
                lines.append(f"    read {cname}: number,")
        elif mod == "Ai":
            for cname in ("EQS_REQ_STRIDE", "EQS_SCORE_PT_STRIDE", "SENSORY_REPORT_STRIDE"):
                lines.append(f"    read {cname}: number,")
        elif mod == "Mounts":
            for cname in ("SWARM_STATE_STRIDE", "SWARM_CMD_STRIDE"):
                lines.append(f"    read {cname}: number,")
        elif mod == "Coop":
            lines.append("    read COOP_PEER_ROW_STRIDE: number,")
        elif mod == "KernelMath":
            lines.append("    read NOISE_TILE_REQ_STRIDE: number,")
        elif mod == "Craft":
            lines.append("    read WFC_CELL_STRIDE: number,")
        for verb, fntype in sorted(members_by_mod[mod]):
            lines.append(f"    read {verb}: {fntype},")
        lines.append("}\n")
    return "\n".join(lines)


def _render_v5_sim_types(idl):
    return "\n".join((_V5_CORE_PREAMBLE, _V5_SIM_PREAMBLE, _render_v5_sim_body(idl))).rstrip() + "\n"


def _render_v5_stage_types(idl):
    stage_domains = {d["namespace"]: d for d in idl["stage_domains"] if d["mode"] in ("stage", "dev")}
    members_by_sub = defaultdict(list)
    for m in idl["members"]:
        if m["domain"] not in stage_domains:
            continue
        _, _, rest = m["name"].partition("Stage.")
        sub, _, verb = rest.partition(".")
        if sub == "events":
            continue
        members_by_sub[sub].append((verb, _luau_fn_type(m)))

    stage_events = {e["name"].rsplit(".", 1)[1]: e for e in idl["events"] if e["mode"] == "stage"}
    tick_fields = ", ".join(f"read {f}" for f in stage_events["tick_receipts"]["payload_fields"])
    frame_fields = ", ".join(f"read {f}" for f in stage_events["frame_ui"]["payload_fields"])
    render_fields = ", ".join(f"read {f}" for f in stage_events["frame_render"]["payload_fields"])

    lines = [_V5_CORE_PREAMBLE, _V5_STAGE_PREAMBLE]
    lines.append(f"export type StageTickReceipts = {{ {tick_fields} }}")
    lines.append(f"export type StageUiFrame = {{ {frame_fields} }}")
    lines.append(f"export type StageFrameRenderView = {{ {render_fields} }}")
    named = {"sequence_ready": "StageSequenceReady", "scene_ack": "StageSceneAck",
             "anim_notify": "StageAnimNotify", "display_changed": "StageDisplayChangedView"}
    for sig, type_name in named.items():
        lines.append(f"export type {type_name} = {{ {', '.join(f'read {f}' for f in stage_events[sig]['payload_fields'])} }}")
    lines.append("")
    lines.append("declare Stage: {\n  read IS_DEV: boolean,\n  read events: {")
    lines.append('    read tick_receipts: DirectStageSignal<StageTickReceipts, "tick_receipts">,')
    lines.append('    read frame_ui: DirectStageSignal<StageUiFrame, "frame_ui">,')
    lines.append('    read frame_render: DirectStageSignal<StageFrameRenderView, "frame_render">,')
    lines.append("    read when: <T, K>(signal: StageSignal<T, K>, fn: (T) -> ()) -> (),")
    for sig, ev in stage_events.items():
        if sig in ("tick_receipts", "frame_ui", "frame_render"):
            continue
        payload = named.get(sig) or "{ " + ", ".join(f"read {f}" for f in ev["payload_fields"]) + " }"
        lines.append(f'    read {sig}: StageSignal<{payload}, "{sig}">,')
    lines.append("  },")
    for sub in sorted(members_by_sub):
        lines.append(f"  read {sub}: {{")
        if sub == "jobs":
            for cname in (
                "STAGE_CMD_STRIDE",
                "STG_MESH_INSTANCE", "STG_MESH_VIS_LOD", "STG_VFX_SPAWN_PARTICLE", "STG_VFX_PARAM_SET",
                "STG_DECAL_SPAWN", "STG_LIGHT_UPDATE", "STG_MAT_PARAM", "STG_DEBUG_PRIM",
            ):
                lines.append(f"   read {cname}: number,")
        elif sub == "map":
            lines.append("   read MAP_PIN_STRIDE: number,")
        elif sub == "ui":
            for cname in (
                "UI_PATCH_STRIDE", "UI_SPRING_STRIDE",
                "UI_OP_RECT", "UI_OP_OPACITY", "UI_OP_SCALE", "UI_OP_ROT",
                "UI_OP_TEXT_ID", "UI_OP_COLOR", "UI_OP_VISIBLE", "UI_OP_ANCHOR_PILL",
            ):
                lines.append(f"   read {cname}: number,")
        elif sub == "audio":
            for cname in (
                "AUDIO_CMD_STRIDE", "AUDIO_RTPC_STRIDE",
                "AUD_OP_POST", "AUD_OP_STOP", "AUD_OP_POS_VEL", "AUD_OP_BUS_GAIN",
                "AUD_OP_STEM_GAIN", "AUD_OP_DUCK", "AUD_OP_PORTAL_OCCL",
                "AUD_OP_PATCH_PARAM", "AUD_OP_QUANT_CUE", "AUD_OP_FOLEY_TRIGGER",
            ):
                lines.append(f"   read {cname}: number,")
        elif sub == "loc":
            lines.append("   read LOC_FORMAT_REQ_STRIDE: number,")
        elif sub == "a11y":
            for cname in ("A11Y_NODE_STRIDE", "SDH_CUE_STRIDE"):
                lines.append(f"   read {cname}: number,")
        elif sub == "debug":
            lines.append("   read DEBUG_TRACE_STRIDE: number,")
        elif sub == "studio":
            lines.append("   read STUDIO_PATCH_STRIDE: number,")
        elif sub == "mesh":
            for cname in ("CORE_VERTEX_ML16_STRIDE", "DYN_MESH_UPLOAD_STRIDE", "CROWD_INSTANCE_STRIDE", "SWARM_INSTANCE_STRIDE"):
                lines.append(f"   read {cname}: number,")
        elif sub == "render":
            for cname in ("DYN_TEX_UPLOAD_STRIDE", "CUSTOM_DISPATCH_STRIDE", "INTERACT_SPLAT_STRIDE"):
                lines.append(f"   read {cname}: number,")
        elif sub == "light":
            lines.append("   read HERO_LIGHT_RIG_STRIDE: number,")
        elif sub == "vfx":
            lines.append("   read VFX_SPAWN_CMD_STRIDE: number,")
        elif sub == "anim":
            lines.append("   read ANIM_CMD_STRIDE: number,")
        elif sub == "cinema":
            lines.append("   read CINEMA_TRACK_CMD_STRIDE: number,")
        elif sub == "sim_read":
            lines.append("   read WFC_CELL_STRIDE: number,")
        for verb, fntype in sorted(members_by_sub[sub]):
            lines.append(f"   read {verb}: {fntype},")
        lines.append("  },")
    lines.append("}")
    # Cross-mode pure stateless integer/Q16.16 KernelMath.noise_* (0 L4 world state, 0 FMA, 0 GC).
    noise_members = sorted(
        (m["name"].rsplit(".", 1)[1], _luau_fn_type(m))
        for m in idl["members"]
        if m["name"].startswith("KernelMath.noise_")
    )
    if noise_members:
        lines.append("\ndeclare KernelMath: {")
        lines.append("  read NOISE_TILE_REQ_STRIDE: number,")
        for verb, fntype in noise_members:
            lines.append(f"  read {verb}: {fntype},")
        lines.append("}")
    return "\n".join(lines).rstrip() + "\n"


def _render_v5_cook_types(idl):
    cook_domains = {d["namespace"] for d in (*idl["sim_domains"], *idl["stage_domains"]) if d["mode"] == "cook"}
    sim_cook = defaultdict(list)
    stage_cook = []
    for m in idl["members"]:
        if m["domain"] not in cook_domains:
            continue
        if m["domain"] == "Stage.define":
            verb = m["name"].rsplit(".", 1)[1]
            stage_cook.append((verb, _luau_fn_type(m)))
        else:
            mod, _, verb = m["name"].rpartition(".")
            sim_cook[mod].append((verb, _luau_fn_type(m)))
    lines = [_V5_CORE_PREAMBLE, _V5_COOK_PREAMBLE]
    for mod in sorted(sim_cook):
        lines.append(f"declare {mod}: {{")
        for verb, fntype in sorted(sim_cook[mod]):
            lines.append(f"    read {verb}: {fntype},")
        lines.append("}\n")
    lines.append(
        "declare Cond: {\n"
        "    read flag: (key: string) -> CondExpr,\n"
        "    read counter_ge: (key: string, value: number) -> CondExpr,\n"
        "    read all: (conds: { CondExpr }) -> CondExpr,\n"
        "}\n"
    )
    lines.append("declare Stage: {\n    read define: {")
    for verb, fntype in sorted(stage_cook):
        lines.append(f"        read {verb}: {fntype},")
    lines.append("    },\n}\n")
    noise_members = sorted(
        (m["name"].rsplit(".", 1)[1], _luau_fn_type(m))
        for m in idl["members"]
        if m["name"].startswith("KernelMath.noise_")
    )
    if noise_members:
        lines.append("declare KernelMath: {")
        lines.append("    read NOISE_TILE_REQ_STRIDE: number,")
        for verb, fntype in noise_members:
            lines.append(f"    read {verb}: {fntype},")
        lines.append("}\n")
    return "\n".join(lines).rstrip() + "\n"


def _render_v5_test_types(idl):
    methods = []
    for m in idl["members"]:
        if m["domain"] != "sapphire.test":
            continue
        if m["name"].startswith("t:"):
            methods.append((m["name"][2:], _luau_fn_type(m)))
    lines = [_V5_CORE_PREAMBLE, _V5_SIM_PREAMBLE, _render_v5_sim_body(idl)]
    lines.append("""export type MobileBudgetSpec = {
    read max_us: number?,
    read max_allocs: number?,
    read tier: ("ML" | "MH" | "DL" | "DH")?,
    read max_vm_kib: number?,
    read max_base_kib: number?,
    read max_hook_fuel: number?,
    read max_bb_slots: number?,
}

export type TestCtx = {""")
    for verb, fntype in sorted(methods):
        if fntype.startswith("<"):
            idx = fntype.index("(")
            rest = fntype[idx + 1:]
            typed = fntype[:idx + 1] + "self: TestCtx" + (rest if rest.startswith(")") else ", " + rest)
        else:
            rest = fntype[1:]
            typed = "(self: TestCtx" + (rest if rest.startswith(")") else ", " + rest)
        lines.append(f"    read {verb}: {typed},")
    lines.append("""}

declare Test: {
    read case: (name: string, fn: (TestCtx) -> ()) -> (),
}
""")
    return "\n".join(lines).rstrip() + "\n"


_ZERO_ARG_VOID_ALLOWLIST = frozenset({
    "Stage.profiler.assert_zero_allocs",
    "Stage.post.reset_upscaler_history",
    "Stage.camera.notify_cut",
    "Stage.a11y.flush_tts",
    "t:assert_stage_sim_invariant",
    "t:assert_zero_fixed_step_allocs",
    "t:assert_save_invariant",
})

_GENERIC_TYPE_PARAMS = frozenset({"T", "U", "K", "V", "P", "F"})


def _split_top_level(text, sep=","):
    parts, buf = [], []
    depth = 0
    prev = ""
    for ch in text:
        if ch in "({<":
            depth += 1
        elif ch in ")}" or ch == ">" and prev != "-":
            depth -= 1
        prev = ch
        if ch == sep and depth == 0:
            parts.append("".join(buf).strip())
            buf = []
        else:
            buf.append(ch)
    tail = "".join(buf).strip()
    if tail:
        parts.append(tail)
    return parts


def _extract_outer_params(fntype):
    """Extract the top-level parameter list from `(<...>)?(<params>) -> <ret>`."""
    s = fntype.strip()
    if s.startswith("<"):
        depth = 0
        for i, ch in enumerate(s):
            if ch == "<":
                depth += 1
            elif ch == ">":
                depth -= 1
                if depth == 0:
                    s = s[i + 1:].lstrip()
                    break
    if not s.startswith("("):
        return None
    depth = 0
    for i, ch in enumerate(s):
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                if s[i + 1:].lstrip().startswith("->"):
                    return s[1:i]
                return None
    return None


_REQUIRED_SO6_OPS = frozenset({
    "Politics.respond_mandate",
    "Economy.create_obligation",
    "Mounts.bond_action",
    "Arcane.stasis_container",
    "Actor.capture",
    "Actor.deploy",
    "Actor.breakthrough",
    "Stage.narrative.set_camera_override",
    "Stealth.incapacitate",
    "Stage.anim.start_scene",
    "Stage.anim.play_combat_contact",
    "Stage.photo.set_pose",
    "Stage.ui.request_consent_dialog",
    "Stage.ui.bind_consent_prompt",
    "Define.experience_dials",
    "World.propose_dial",
    "World.time_skip",
    "World.time_skip_checked",
    "Actor.evolve",
    "Actor.possess",
    "Progression.transfer_sovereign_control",
    "Stage.narrative.request_line_skip",
    "Stage.cinema.request_skip_vote",
    "Politics.set_union_law",
    "Politics.declare_war",
    "Politics.arrest_or_bail",
    "Politics.file_warrant",
    "Politics.issue_mandate",
    "Social.propose_offer_sheet",
    "Social.propose_social_act",
    "Social.propose_social_status",
    "Social.propose_triadic_act",
    "Social.respond_offer_sheet",
    "Social.bind_origin",
    "Social.continue_as_heir",
    "Living.trigger_ceremony",
    "Narrative.start_dialogue",
    "Narrative.choose_branch",
    "Ugc.dismiss_pawn",
    "Ugc.hire_pawn",
    "Ugc.import_blueprint",
    "Ugc.import_book",
    "Ugc.register_world_seed",
    "Coop.request_calendar_vote",
    "Coop.cancel_time_vote",
    "Stage.ui.submit_patch_batch",
    "Stage.a11y.submit_nodes_batch",
    "Stage.render.set_hero_light",
    "Stage.light.submit_hero_rigs_batch",
    "Stage.cinema.trigger_cutin",
    "Stage.cinema.submit_track_batch",
    "Mounts.submit_swarm_cmds_batch",
    "Mounts.set_flight_inputs",
    "Mounts.set_pet_stance",
    "Mounts.bond_action_v2",
})

AI_PACK_CAP = 16_384

# Concise SARIF / AI-friendly diagnostics SAP001-SAP072 (SAP001-SAP020 follow the table in D35).
SAP_DIAGNOSTICS = {
    "SAP001": ("error", "Cross-VM isolation violation or missing --!strict / mode directive (--@sim/--@stage/--@cook/--@test)",
               "Add --!strict + mode header and keep Stage.* out of --@sim and Sim L4 mutators out of --@stage.",
               "Unlike Unity/Roblox scripts, Sapphire isolates deterministic Sim and presentation Stage VMs at parse time.", "v5-core"),
    "SAP002": ("error", "G2 determinism violation: banned nondeterministic or locale-dependent global in --@sim",
               "Use ipairs/numeric loops, Rng.int(stream,...), Math.*, and Stage.loc.format_args instead.",
               "Roblox/Lua pairs() iterates hash buckets in nondeterministic order; Sapphire Sim enforces bit-exact replay (G2).", "v5-sim"),
    "SAP003": ("error", "G3 zero-alloc violation: fixed-step heap allocation in hot hook",
               "Use BatchView/QueryBuffer64 buffers, Combat.aoe_apply_batch, or Timer.define + Timer.arm; lift constants to module scope.",
               "Unlike GC'd Unity/Roblox ticks, Sapphire fixed-step enforces G3 onallocate == 0 for deterministic rollback.", "v5-ecs"),
    "SAP004": ("error", "Nominal handle kind (0x433), nil narrowing, or lossless BitMask64<T> violation",
               "Use Actor.citizen/Social.actor, narrow optional returns before use, and use BitMask.* module functions (never colon methods or Handle64.index/gen on LUTAG 5/8).",
               "Stale handles return nil and BitMask64<T> is a zero-alloc LUTAG 8 lightuserdata without per-tag metatables.", "v5-core"),
    "SAP005": ("error", "SAP005 v4 CFG fuel limit (1,000 MC / 1,200 DA) or capability grant violation",
               "Bound loop iterations, move heavy loops to BatchView/native batch ops, and declare required --@grants.",
               "Sapphire enforces O(V+E) CFG fuel and 2-cycle u64 bitmask capability grants.", "v5-core"),
    "SAP006": ("error", "SO6 five-seal safety gate violation (consent/contact/authority/presentation/co-op vote)",
               "Ensure consent/authority prerequisites and Seal #4 intimacy_presentation='fade_to_black' are satisfied.",
               "SO6 safety seals are engine-enforced and cannot be bypassed by mods or scripts.", "v5-core"),
    "SAP007": ("error", "G10 hygiene violation: Stage.debug.*, Stage.profiler.*, dev_*, or Test.* outside IS_DEV / --@test",
               "Guard dev overlays/profilers with `if not Stage.IS_DEV then return end` or move assertions into --@test.",
               "IS_DEV blocks are AST-pruned pre-mask for 0 B shipping overhead.", "v5-stage"),
    "SAP008": ("error", "View/scratch liveness violation (QueryView nesting > 2, PodScratch > 8, or lexical escape)",
               "Keep QueryView/BatchView reads scoped inside the active hook without storing handles across ticks.",
               "Pinned zero-copy views recycle between ticks for zero-allocation execution.", "v5-ecs"),
    "SAP009": ("warning", "Deprecated v4 member spelling or safety lint (e.g. actors_in_radius -> actors_near)",
               "Run m7_migrate_v5.py or replace with the canonical v5 member shown by m7_api.py --find.",
               "v4 aliases remain G1-compatible but emit SAP009 migration hints.", "v5-core"),
    "SAP010": ("error", "MobileCompact capacity cap exceeded (<=12 BB slots, nested query product <=24, cmd_ring headroom)",
               "Reduce nested query fan-out or annotate desktop-only scripts with --@capability(DesktopAAA).",
               "MobileCompact bounds worst-case frame time and slab memory across Android/iOS tiers.", "v5-ecs"),
    "SAP011": ("error", "Rule.when 6-state FSM order, illegal :do(, or RuleIr purity violation",
               "Order modifiers :where -> :cooldown -> :priority -> :confirmed_only -> :atomic -> :run (or use Rule.on).",
               "Compile-time 6-state FSM prevents duplicate/out-of-order modifiers and enables zero-VM RuleIr lowering.", "v5-sim"),
    "SAP012": ("error", "Fluent Query fusion violation (k > 64, non-inlineable :filter closure, or nondeterministic tie-break)",
               "Keep max_hits <= 64, use inlineable filter predicates, or read Query.batch_view buffers directly.",
               "L4b query fusion executes inside native C++/Rust with 0 Luau closures.", "v5-ecs"),
    "SAP013": ("error", "Timeline/FSM wait-boundary, nested Tx.run, unchecked fallible command, or Save.on_migrate purity error",
               "Never nest Tx.run, check fallible commands via Rule.on/:atomic()/tx:check, and keep FSM cycles crossing >=1 wait.",
               "Sapphire S3 transactions roll back atomically on denial and never nest.", "v5-sim"),
    "SAP014": ("error", "Zero-VM bind closure, H12 local_slot() consent guard, or keyed claim listener mismatch",
               "Pass static descriptors to Stage.*.bind_*, check Stage.sim_read.local_slot(), and match literal claim keys.",
               "Zero-VM fast-binds compile to native 32 B descriptors with 0 per-frame Luau execution.", "v5-stage"),
    "SAP015": ("error", f"Cook-time schema, Ref.* manifest key, or WorldHostAbi v{API_VERSION} portability violation",
               "Keep Define.*/Stage.define.* inside --@cook and use valid namespaced 'pack:name' Ref.* keys.",
               "Separating cook definitions keeps runtime VMs fast, deterministic, and rollback-safe.", "v5-cook-test"),
    "SAP016": ("error", "Nominal unit brand or closed string-union enum mismatch (v5.1)",
               "Use nominal units (Meters/Seconds/Degrees/Radians/Norm01/Ticks/Q8/Q15) and closed enum literals.",
               "Nominal brands catch UE5 cm vs meters and degree vs radian bugs at strict type-check time.", "v5-core"),
    "SAP017": ("error", "Zero-any / Zero-PodMap strictness violation (v5.1)",
               "Remove `any`/`unknown` escapes and untyped PodMap/PodView/DefinitionSpec; use concrete v5 DTO types.",
               "Zero-any strict typing prevents AI/human hallucinations and validates wire layouts statically.", "v5-core"),
    "SAP018": ("error", "SO6 seal, Stage.anim grant, or complete_input_barrier (confirmed_only) completeness error (v5.1)",
               "Set confirmed_only = true on rollback/checkpoint/co-op barrier rules and declare Stage.anim grant for AnimCore v2.",
               "Prevents predicted co-op ticks from firing irreversible quest/save/rollback transitions.", "v5-anim"),
    "SAP019": ("warning", "Deterministic timer hygiene: closure-capturing Timer.after(ticks, fn) violates G3 & rollback (v5.1)",
               "Replace with module-scope Timer.define(key, handler) + Timer.arm(key, target, ticks, payload_i32).",
               "Unlike Roblox task.delay or Unity Coroutines, Sapphire Timer.define saves deterministically with 0 allocs.", "v5-sim"),
    "SAP020": ("error", "S3 read-after-write or uncommitted staged handle hazard before commit barrier (v5.1)",
               "Compute updated counter/flag values locally and consume staged handles via post-commit events (joint_result/item_synthesized/fact_learned).",
               "Sapphire S3 commands buffer until end-of-tick commit; reads/mutations inside the same hook see pre-commit state.", "v5-sim"),
    "SAP021": ("error", "Rendering Stage domain (Stage.{render,light,post,material,mesh,decal}) called inside --@sim (v5.2)",
               "Move rendering logic to a --@stage module reacting to Stage.events.tick_receipts or Stage.events.frame_render.",
               "UE5/Unity: never couple deterministic simulation ticks to presentation render state.", "v5-render"),
    "SAP022": ("warning", "Per-entity Stage material/light/debug setter inside a loop (v5.2)",
               "Pack updates into a pre-allocated Luau buffer (MatParamCmd16/LightCmd32/RenderCmd16) and flush via 1 set_batch/submit_batch call.",
               "Unity CommandBuffer / DrawMeshInstanced without GC: 256 calls -> 1 fastcall (>=85% faster, 0 B alloc).", "v5-render"),
    "SAP023": ("warning", "Unconditional Desktop-High render call without tier/thermal capability guard (v5.2)",
               "Gate set_kuwahara(true), set_bokeh_dof, volumetric set_clouds, or set_aov_hook with Stage.render.capabilities() or Stage.platform.thermal_tier().",
               "Ensures Mobile (MH/ML) degrades cleanly without 'unsupported_tier' errors.", "v5-render"),
    "SAP024": ("error", "Closed-set PSO & audited cook shader gate: runtime WGSL/pipeline_override, mobile custom shader/compute, or untrusted UGC shader (v5.7)",
               "Author offline graphs/WGSL assets via --@cook Stage.define.{material_graph,vfx_graph,custom_shader,compute_kernel} on Desktop DL/DH with mandatory mobile_fallback; never inject raw WGSL at runtime or in .sapphireugc.",
               "Sapphire enforces closed-set WebGPU Uber-PSOs (0 runtime compiles, 0 ML/MH custom WGSL compute slots, audited cook-only Desktop slots).", "v5-procgen-graphics"),
    "SAP025": ("warning", "Per-body Physics.{impulse,apply_force,set_velocity,raycast} or Character.move_wish inside a loop (v5.3)",
               "Pack per-body queries/commands into RayReq32/PhysCmd32 buffers via Physics.pack_ray/pack_cmd and flush via Physics.raycast_batch/submit_batch or Character.move_batch.",
               "Batching 256 physics calls into 1 fastcall cuts FFI crossings by >=98.5% and CPU time by >=75% with 0 allocs.", "v5-physics"),
    "SAP026": ("error", "Deprecated S3-violating Physics.create_joint or f32-truncating Vehicles.platform_pose_f64 (v5.3)",
               "Replace Physics.create_joint with Physics.request_joint + Events.Physics.joint_result, and Vehicles.platform_pose_f64 with Vehicles.platform_pose_dvec3.",
               "Synchronous joint handles violate S3 rollback isolation; platform_pose_dvec3 preserves IEEE-754 f64 +/-50 km precision.", "v5-physics"),
    "SAP027": ("warning", "Raw string collision mask literal on Physics.{raycast,sweep_*,overlap_*} (v5.3)",
               "Replace raw string masks with typed CollisionLayer.mask(CollisionLayer.WORLD_STATIC, ...) BitMask64 constants.",
               "Typed 64-bit CollisionMask constants eliminate string hashing and match Jolt OBJECT_LAYER_BITS=64.", "v5-physics"),
    "SAP028": ("error", "Sim mutable module-scope state outside Save.state_v2 OR Stage.debug physics overlay outside Stage.IS_DEV (v5.3)",
               "Store mutable Sim physics handles/counters in Save.state_v2(...). Declare each handle field optional, because it is rollback state only and reads nil after a load. Guard Stage.debug.set_physics_overlay/draw_physics_body behind `if Stage.IS_DEV then`.",
               "Module-level mutable Sim upvalues break rollback/co-op determinism; IS_DEV strips debug overlays in shipping builds.", "v5-physics"),
    "SAP029": ("error", "Non-value, heap, closure, string, table, or recursion construct inside --@job kernel (v5.4)",
               "Keep --@job kernels strictly value-typed (f32/i32/u32/vec3/StructRef64); remove table/string/closure/coroutine allocations.",
               "SimKernelVM executes 64-wide SIMD value lanes with 0 B heap allocations.", "v5-jobs-structs"),
    "SAP030": ("error", "Unbounded loop (max_iters > 64 or depth > 4) or static fuel exceeding ComputeJobFuel/StageJobFuel (v5.4)",
               "Bound every loop in --@job to <= 64 iterations (depth <= 4) within 24k/64k MC/DA Sim or 16k/98k Stage chunk-ops.",
               "O(N) off-step verification proves worst-case fuel before dispatch so mid-job fuel faults cannot occur.", "v5-jobs-structs"),
    "SAP031": ("error", "Non-deterministic float/math/FMA/vector.angle/libm op inside L4 --@job (v5.4)",
               "Use canonical math.{sqrt,min,max,abs,floor,ceil} and KernelMath.{rcp_sqrt,sin,cos,atan2,deadband}. KernelMath.{exp2,log2,trunc_sat_i32} have no usable kernel opcode, so call them outside the job.",
               "Cross-ISA G2 lockstep requires zero-FMA pure-Rust SIMD minimax math with zero OS libm calls.", "v5-jobs-structs"),
    "SAP032": ("error", "Forbidden FFI, direct world mutation, or Rng.fork cursor inside --@job (v5.4)",
               "Emit commands via cmds:emit(target_id, kind, val0, val1, pos, flags) (SimCmd32), where target_id is any u32 value of the row, and draw counter RNG via KernelMath.philox_u32 / philox_unit_f32.",
               "Parallel S2 workers cannot mutate L4 world state directly; S3 SF4 Phase 4a merges SimCmd32 deterministically.", "v5-jobs-structs"),
    "SAP033": ("error", "Kernel exceeds 32 vector regs, 8 mask regs, 2048 ops, 1 table slot, 64 probe ops/chunk, or AOT parity mismatch (v5.4)",
               "Reduce live registers and probe ops per chunk (<= 32 vregs, <= 8 mregs, <= 64 probe ops, each over 64 lanes), bind one table and verify VM == AOT parity.",
               "VmRegisterFile is fixed at 8,960 B (4x = 35.0 <= 48.0 KiB ML Dispatch scratch).", "v5-jobs-structs"),
    "SAP034": ("error", "Tier-2b UGC kernel exceeds isolated 4k/12k fuel, 64/256 KiB Slice 26, or missing .smod v2 kernel bit (v5.4)",
               "Keep UGC kernels within <= 4,096/12,288 chunk-ops, <= 64/256 KiB Slice 26, and ship them in .smod v2 with capability bit 2.",
               "SAP-MOD06 isolates UGC kernels to <= 25% of ComputeJobBudget with zero JIT (iOS W^X compliant).", "v5-jobs-structs"),
    "SAP035": ("error", "Invalid value_struct field (non-POD, implicit padding, Stage handle in L4, or capacity > Slice 26/StageSoaArena) (v5.4)",
               "Use only closed StructFieldType POD kinds (f32/i32/u32/u16/u8/bool/vec3/quat/handle64) with zero implicit padding.",
               "ChunkSoA64 requires tightly packed 64-lane columnar arrays with 0 B GC overhead.", "v5-jobs-structs"),
    "SAP036": ("error", "StructRef64 passed to Handle64.*, cached across ticks in upvalue/Blackboard, or dynamic s[k] indexing (v5.4)",
               "Keep StructRef64 (LUTAG 9) hook-scoped with static dot fields; persist u32 entity_id and re-fetch via Struct.find_by_id.",
               "LUTAG 9 is rejected by Handle64.index/gen to prevent ASLR leaks and dangling SoA row cursors.", "v5-jobs-structs"),
    "SAP037": ("error", "Borrow DAG read/write alias conflict, bad after list (cycle, more than 4 names, not an L4 kernel of the package), or cross-row random read on ReadWrite<T> (v5.4)",
               "Keep Borrow DAG acyclic, name at most 4 L4 kernels in after, separate Read and ReadWrite table slots, and read only the active lane on ReadWrite tables.",
               "Static Borrow DAG guarantees data-race-free parallel execution without locks or atomics.", "v5-jobs-structs"),
    "SAP038": ("error", "SO6-gated Social/Politics/Narrative class>=2/ConsentToken or Phase 4b command inside --@job (v5.4)",
               "Restrict L4 --@job emissions to the SF4 Phase 4a SimCmd32 kinds (AOE_DAMAGE = 1, SEEKER_LOCK = 2) and run SO6-sealed ops on serial Sim hooks.",
               "SO6 safety seals execute exclusively in serial Phase 4b after deterministic Phase 4a merge.", "v5-jobs-structs"),
    "SAP039": ("error", "delta_stripe > 4,096 B/tick writes, fail_deterministic or double_buffered = true (not available yet), or recompute read-before-write (v5.4)",
               "Use Hot-Near delta_stripe (<= 4 KiB/tick) for nearby interactive entities and clamp_canonical for command overflow.",
               "Prevents overflow of the 10,240 B gameplay reservation in DeltaRingV4 and eliminates unbudgeted ReadWrite rollback shadow RAM.", "v5-jobs-structs"),
    "SAP040": ("error", "Missing max_cmds_per_chunk_mc/da or combined ML slab+merge footprint > 128 KiB SimScratch (8p) (v5.4)",
               "Declare explicit max_cmds_per_chunk_mc (<= 64) and max_cmds_per_chunk_da (<= 128) on every --@job.",
               "Direct packed radix gather fits 16x64 = 1,024 ML SimCmd32 records in 85.25 <= 128.0 KiB SimScratch.", "v5-jobs-structs"),
    "SAP041": ("error", "L5 --@stage --@job references L4 SoaTable, emits L4 SimCmd32/SO6 cue, or creates runtime shaders/PSOs (v5.4)",
               "Use only StageSoaTable (dom=1) and the closed 8-op StageCmd32 allowlist in --@stage --@job.",
               "L5 StageJobs (SC11) are strictly presentation-only with 0 B Pool 5 and +0 WebGPU PSOs.", "v5-jobs-structs"),
    "SAP042": ("error", "L4 --@sim --@job reads L5 StageSoaArena/camera/display state (G8) OR L5 light emit lacks ST8 strobe guard (v5.4)",
               "Keep L5 presentation state out of L4 --@sim --@job and pass ST8 strobe guard on STG_LIGHT_UPDATE commands.",
               "Preserves G8 presentation independence and ST8 3-flash/1s accessibility safety.", "v5-jobs-structs"),
    "SAP043": ("warning", "Unbatched scalar living-world call inside loop (v5.5)",
               "Use Social/Economy/Politics/Living/Fields *_batch() or *_fast() wire-buffer calls instead of per-entity loop calls.",
               "Batched living-world buffers cut FFI crossings by >=98% with 0 heap allocations.", "v5-living-world"),
    "SAP044": ("error", "Irreversible time-skip, war, union-law, heir, or emergent-quest mutation without confirmed_only = true (v5.5)",
               "Set confirmed_only = true on Rule.on or chain :confirmed_only() on Rule.when before calling barrier-protected living-world ops.",
               "Prevents predicted co-op ticks from firing irreversible calendar skips, wars, or succession cuts.", "v5-polity-economy"),
    "SAP045": ("warning", "Allocating living-world *View call inside hot beat/post_step hook (v5.5)",
               "Replace Economy.market_price/Politics.polity_info/Social.citizen_core/World.calendar/weather with *_fast() or *_batch() in hot hooks.",
               "Zero-alloc *_fast() fastcalls keep G3 onallocate == 0 inside fixed-step hooks.", "v5-living-world"),
    "SAP046": ("error", "S3-paradox Social.record_fact return capture or unfiltered Events.Social.fact_learned listener (v5.5)",
               "Use Social.request_record_fact(..., key) + Events.Social.fact_result or add an explicit where filter on Events.Social.fact_learned.",
               "S3 defers FactId creation until commit; unfiltered fact_learned hooks fire on every district rumor.", "v5-living-world"),
    "SAP047": ("error", "Raw numeric literal passed as typed PolityId/DistrictId/ContractId handle in v5.5 API (v5.5)",
               "Pass typed DistrictId/PolityId/ContractId handles from queries or events rather than raw numeric literals.",
               "Nominal Handle64 kinds prevent cross-entity ID spoofing and generation aliasing.", "v5-polity-economy"),
    "SAP048": ("error", "Stage.debug living-world overlay or Stage.profiler.worldsim_stats_fast outside Stage.IS_DEV guard (v5.5)",
               "Guard Stage.debug.{set_living_world_overlay,draw_living_batch} and Stage.profiler.worldsim_stats_fast behind `if Stage.IS_DEV then`.",
               "IS_DEV blocks are AST-pruned pre-mask for 0 B shipping overhead.", "v5-living-world"),
    "SAP049": ("warning", "Closure-allocating Events.{after,every,once} or Timer.every in --@sim (v5.5)",
               "Migrate to module-scope Timer.define(key, handler) + Timer.arm(key, target, ticks, payload_i32).",
               "Closure timers violate G3 zero-alloc and cannot serialize across deterministic rollback.", "v5-living-world"),
    "SAP050": ("error", "Raw Handle64.fact cast in Social/Politics or nondeterministic RNG/clock in Define.worldforge_preset (v5.5)",
               "Pass real FactId handles from Events.Social.fact_result/fact_learned and use explicit integer seeds in Define.worldforge_preset.",
               "Prevents forged FactTokens and guarantees bit-exact WorldForge seed reproducibility.", "v5-living-world"),
    "SAP051": ("warning", "Unbatched scalar Stage.ui/audio/foley/loc/map call inside --@stage loop (v5.6)",
               "Pack commands into UiPatchCmd32/UiSpringCmd32/AudioCmd32/LocFormatReq32 and submit via *_batch().",
               "Batch buffers collapse hundreds of FFI crossings into 1 zero-alloc fastcall.", "v5-ui-audio-a11y"),
    "SAP052": ("error", "Allocating Stage *View getter inside hot frame_ui/frame_render/tick_receipts hook (v5.6)",
               "Use *_fast() multi-return getters (vm_stats_fast, render_graph_stats_fast, beat_info_fast, strobe_budget_fast).",
               "Zero-alloc *_fast() getters return unboxed numbers without allocating Luau tables.", "v5-ui-audio-a11y"),
    "SAP053": ("warning", "Hardcoded UI string literal or bit32 on 64-bit accessibility_flags (v5.6)",
               "Use Stage.loc.resolve_id + show_toast_id/show_caption_id and Stage.a11y.prefs_fast() with BitMask.*.",
               "Compiled .sloc v3.1 LocId + BitMask64 avoid heap strings and 32-bit flag truncation.", "v5-ui-audio-a11y"),
    "SAP054": ("error", "ST8/SO6 bypass flag 0x8000 or empty LocId=0 on interactive A11y node (v5.6)",
               "Clear bit 15 (0x8000) in UiSpringCmd32/A11yNodeCmd32 and provide a valid non-zero name_loc_id.",
               "Photosensitivity ratchet (ST8) and SO6 consent guards are non-overridable safety invariants.", "v5-ui-audio-a11y"),
    "SAP055": ("error", "Stage.studio.*/Stage.debug.* causal/MCP call without Stage.IS_DEV or unclosed StudioTxHandle (v5.6)",
               "Guard dev/studio/MCP calls with Stage.IS_DEV and pair every begin_tx with commit_tx or abort_tx.",
               "Studio and MCP hooks compile to 0 B in shipping builds and require balanced transactions.", "v5-studio-debug-coop"),
    "SAP056": ("error", "Barrier-protected Save/Coop/Ugc mutation in Rule without confirmed_only = true (v5.6)",
               "Add confirmed_only = true / :confirmed_only() before Save/Coop vote/Ugc mutations.",
               "Prevents predicted rollback ticks from firing irreversible checkpoints, votes, or UGC imports.", "v5-studio-debug-coop"),
    "SAP057": ("error", "Local L5 telemetry in --@sim or os.time/os.clock in Define.liveops_schedule (v5.6)",
               "Keep coop_net_telemetry_fast/delivery_* in --@stage and use deterministic SimDays in Define.liveops_schedule.",
               "Protects G2 determinism from local RTT/loss/download state and wall-clock drift.", "v5-studio-debug-coop"),
    "SAP058": ("warning", "Deprecated v5.6 alias or non-local literal slot in Stage.input haptics (v5.6)",
               "Migrate to focus_widget/set_state/set_switch/stop_voice/player_actor/play_local_haptic_curve/set_local_trigger_effect.",
               "Removes duplicate spellings and enforces local-only haptic/trigger ownership.", "v5-ui-audio-a11y"),
    "SAP059": ("error", "Dynamic mesh/texture handle leak, loop/hot-hook creation, or ML/DH pool cap overflow (v5.7)",
               "Allocate DynamicMeshHandle/DynamicTexHandle at module init, pair with release_dynamic_{mesh,texture}, keep max_verts<=65536 and tex<=1024 (<=256 or tier-guarded on ML).",
               "DynamicMeshPool (256 KiB ML..4 MiB DH) and DynamicTexPool (1 MiB ML..16 MiB DH) prohibit per-frame allocations and leaks.", "v5-procgen-graphics"),
    "SAP060": ("error", "GPU-to-Sim readback, forbidden dispatch flag 0x4000/0x8000, or L5 procgen handle/op in --@sim (v5.7)",
               "Keep readback=false, clear bits 14/15 (0x4000/0x8000) in CustomDispatchCmd32, and keep DynamicMesh/DynamicTex/Compute ops strictly in --@stage.",
               "Preserves G8 presentation independence and deterministic L4 simulation free of GPU readback stalls.", "v5-procgen-graphics"),
    "SAP061": ("error", "Missing tier/mobile fallback guard on compute/custom pass dispatch or cook declaration (v5.7)",
               "Guard Stage.render.{dispatch_compute,submit_custom_pass} with active_tier()/capabilities() or handle 'tier_fallback_required', and declare mobile_fallback on Stage.define.{custom_shader,compute_kernel}.",
               "ML/MH tiers lock compute PSOs to L6_SKINNING (0 custom WGSL compute slots) and require deterministic fallbacks.", "v5-procgen-graphics"),
    "SAP062": ("error", "Nondeterministic WFC seed, pre-commit WFC read, or unconfirmed settlement stamp in --@sim (v5.7)",
               "Derive seeds via World.pcg_seed_fast/KernelMath.noise_hash2_u32, read WFC results on Events.Craft.wfc_solve_ready or after wfc_status_fast, and set confirmed_only=true for Politics.stamp_modular_settlement.",
               "Async WFC commits at request_tick+K_lead and settlement stamps require complete confirmed inputs for rollback parity.", "v5-procgen-graphics"),
    "SAP063": ("error", "Non-deterministic float math.noise or unbatched 2D scalar KernelMath.noise_*_q16 loop in --@sim (v5.7)",
               "Use pure-integer Q16.16 KernelMath.noise_* and batch 2D grids via NoiseTileReq32 + KernelMath.noise_fill_tile_buf.",
               "Eliminates float noise divergence across CPUs and collapses 2D nested FFI loops into 1 zero-alloc fastcall.", "v5-procgen-graphics"),
    "SAP064": ("error", "Cyclic --@cook procedural graph dependency, resource limit breach, or nondeterministic RNG/clock (v5.7)",
               "Keep graph inputs/after acyclic, respect workgroup_sram_bytes<=4096, ssbo_bindings<=4, max_octaves<=8, max_nodes<=64, max_wfc_tiles<=64, max_grammar_depth<=12, and avoid math.random/os.time/os.clock.",
               "Cook-time DAG verification enforces bounded SRAM, deterministic seeds, and compile-time graph termination.", "v5-procgen-graphics"),
    "SAP065": ("warning", "Unbatched Pillar-02 loop: Nav.find_path_buf, Ai.eqs_query_buf, Stage.anim.set_*, Stage.vfx.spawn, Stage.light.set_hero_rig, or Mounts.command_swarm inside loop (v5.8)",
               "Pack requests/commands into wire buffers (NavPathReq32, EqsReq32, AnimCmd32, VfxSpawnCmd32, HeroLightRig16, SwarmCmd32) and flush via 1 *_batch() fastcall.",
               "Collapsing 64-256 Pillar-02 calls into 1 LBF fastcall cuts FFI crossings by >=98% with 0 heap allocs.", "v5-world-nav-creatures"),
    "SAP066": ("error", "Allocating Pillar-02 getter or table/string literal in hot hook (strobe_budget, cluster_stats, capabilities, set_hero_rig({...}), seek_rational(..., tostring(...)), draw_nav_path({...})) (v5.8)",
               "Use *_fast() zero-alloc getters (strobe_budget_fast, cluster_stats_fast, drr_stats_fast, caps_fast, shot_info_fast, anim_stats_fast, vfx_stats_fast), pack_hero_rig + submit_hero_rigs_batch, seek_rational_i64, and draw_polyline_buf.",
               "Hot frame/beat hooks require G3 0 B GC allocations using align(16) buffers and unboxed *_fast() multi-returns.", "v5-cinema-vfx-env"),
    "SAP067": ("error", "Pillar-02 unit or nominal type violation: AtmoSkySpec.aerial_perspective_km, bare World.water_height, raw swarm_id: number, or BitMask64<number> (v5.8)",
               "Replace aerial_perspective_km with aerial_perspective_m (Meters), World.water_height with World.sample_water_fast() (WaterSurfaceState), raw swarm_id with SwarmHandle, and BitMask64<number> with BitMask64<ClothPinSlot>.",
               "Eliminates km-vs-m Mars-Orbiter unit mismatches, 0.0m-vs-dry water ambiguity, and untyped integer handle aliasing.", "v5-world-nav-creatures"),
    "SAP068": ("error", "Unchecked resource pool handle or leaked NavCut/FlowField/Swarm/Ribbon/CinemaTrack/WindVolume/FluidStrand/ClothPin handle (v5.8)",
               "Check optional returned handle/SapphireError before use and pair every creation with its matching release/despawn call.",
               "Bounded GPU/navigation resource pools reject silent nil drops and handle leaks.", "v5-world-nav-creatures"),
    "SAP069": ("error", "D13 ST8 photosensitivity/cut-in flash bypass or compositor spatial_halo_px > 16 px breach (v5.8)",
               "Clear bit 15 (0x8000) in CinemaTrackCmd32, guard trigger_cutin / cutin_preset max_flashes<=1 with strobe_budget_fast(), and keep spatial_halo_px <= 16.",
               "ST8 accessibility ratchet caps flashes per second and tile shaders bound spatial halo to <= 16 px.", "v5-cinema-vfx-env"),
    "SAP070": ("error", "D14/D15/D39 G8/co-op barrier breach or MobileCompact overflow: Stage waterline/DRR in --@sim, unconfirmed weather/lightning/SDF carve, or >346 bricks / >16 impulses / >64 decals (v5.8)",
               "Keep waterline/DRR telemetry in --@stage, require confirmed_only=true for World.set_weather/trigger_lightning and Fields.carve_sdf_batch, and guard ML <= 346 bricks, <= 16 impulses, <= 64 decals.",
               "Preserves G8 determinism across clients and enforces Pool 5 MobileCompact memory/command ceilings.", "v5-world-nav-creatures"),
    "SAP071": ("error", "D38 SO6 mount/pet/swarm consent/authority bypass (SwarmCmd32 0x8000 override) or unguarded >300 ML swarm boids (v5.8)",
               "Clear bit 15 (0x8000) in SwarmCmd32 and guard swarm counts > 300 with Desktop tier/governor budget checks.",
               "SO6 creature/mount authority cannot be bypassed via command flags and ML caps swarms at <= 300 boids.", "v5-world-nav-creatures"),
    "SAP072": ("warning", "Deprecated Pillar-02 duplicate or placeholder spelling (set_hero_light, set_lut_blend, spawn_decal, Ai.eqs_query, set_cloth_pin, set_dof, draw_nav_path, Nav.push_nav_cut) (v5.8)",
               "Migrate to Stage.light.set_hero_rig/submit_hero_rigs_batch, Stage.post.set_lut, Stage.decal.try_spawn, Ai.eqs_query_buf/batch, Stage.anim.set_cloth_pin_mask, Stage.post.set_bokeh_dof, Stage.debug.draw_polyline_buf, and Nav.request_nav_cut.",
               "Consolidates duplicate Stage/Nav/AI spellings onto frozen zero-alloc wire-buffer APIs.", "v5-diagnostics-ext"),
}

_SHORT_SIM_GRANTS = {
    "world": "sapphire.world", "entity": "sapphire.entity", "actor": "sapphire.actor",
    "physics": "sapphire.physics", "character": "sapphire.physics", "nav": "sapphire.nav",
    "ai": "sapphire.ai", "combat": "sapphire.combat", "fields": "sapphire.fields",
    "economy": "sapphire.economy", "social": "sapphire.social", "politics": "sapphire.politics",
    "living": "sapphire.living", "query": "sapphire.query", "save": "sapphire.save",
    "liveops": "sapphire.save",
    "rng": "sapphire.rng", "events": "sapphire.events", "define": "sapphire.define",
    "test": "sapphire.test", "narrative": "sapphire.narrative", "quest": "sapphire.quest",
    "stealth": "sapphire.stealth", "arcane": "sapphire.arcane", "craft": "sapphire.craft",
    "mounts": "sapphire.mounts", "coop": "sapphire.coop", "vehicles": "sapphire.vehicles",
    "flow": "sapphire.flow", "jobs": "sapphire.flow", "struct": "sapphire.flow",
    "progression": "sapphire.progression", "codex": "sapphire.codex",
    "ugc": "sapphire.ugc", "inventory": "sapphire.inventory",
}
_SHORT_STAGE_GRANTS = {
    "sim_read": "Stage.sim_read", "camera": "Stage.camera", "cinema": "Stage.cinema",
    "anim": "Stage.anim", "audio": "Stage.audio", "ui": "Stage.ui", "vfx": "Stage.vfx",
    "render": "Stage.render", "jobs": "Stage.render", "events": "Stage.events", "input": "Stage.input",
    "photo": "Stage.photo", "narrative": "Stage.narrative", "foley": "Stage.foley",
    "debug": "Stage.debug", "studio": "Stage.debug", "define": "Stage.define", "material": "Stage.material",
    "map": "Stage.map", "loc": "Stage.loc", "platform": "Stage.platform", "a11y": "Stage.platform",
    "profiler": "Stage.profiler", "light": "Stage.light", "post": "Stage.post",
    "mesh": "Stage.mesh", "decal": "Stage.decal",
}


def normalize_grant(name, mode="sim"):
    """Accept unified short grant names (e.g. 'world', 'combat', 'anim') and full canonical namespaces."""
    raw = name.strip()
    if raw.startswith(("sapphire.", "Stage.")):
        return raw
    low = raw.casefold()
    if mode == "stage":
        if low in _SHORT_STAGE_GRANTS:
            return _SHORT_STAGE_GRANTS[low]
    elif mode == "cook":
        if low == "define":
            return "sapphire.define"
        if low in _SHORT_SIM_GRANTS:
            return _SHORT_SIM_GRANTS[low]
        if low in _SHORT_STAGE_GRANTS:
            return _SHORT_STAGE_GRANTS[low]
    if low in _SHORT_SIM_GRANTS:
        return _SHORT_SIM_GRANTS[low]
    if low in _SHORT_STAGE_GRANTS:
        return _SHORT_STAGE_GRANTS[low]
    raise ValueError(f"Unknown grant name {name!r} for mode {mode!r}")


def exact_grants(line, mode):
    """Read one whole --@grants line. Refuse empty parts and names that no domain has."""
    names = line[len("--@grants"):].strip()
    if not names:
        raise ValueError("expected comma-separated namespace grants after --@grants")
    known = {*_SHORT_SIM_GRANTS.values(), *_SHORT_STAGE_GRANTS.values()}
    grants = []
    for name in names.split(","):
        try:
            grant = normalize_grant(name, mode)
        except ValueError:
            grant = None
        if grant not in known:
            raise ValueError("invalid namespace in --@grants header")
        grants.append(grant)
    return list(dict.fromkeys(grants))


def parse_grants_header(source, mode=None):
    """Parse --@grants from any leading directive line, supporting short & full grant names."""
    detected_mode = mode
    grants = []
    for line in source.splitlines():
        stripped = line.strip()
        if not stripped:
            continue
        if not stripped.startswith("--"):
            break
        m_mode = re.match(r"^--@(sim|stage|cook|test|shared)\b", stripped)
        if m_mode and detected_mode is None:
            detected_mode = m_mode.group(1)
        m_grants = re.match(r"^--@grants\s+(.+)$", stripped)
        if m_grants:
            for tok in m_grants.group(1).split(","):
                tok = tok.strip()
                if tok:
                    grants.append(normalize_grant(tok, detected_mode or "sim"))
    return detected_mode, list(dict.fromkeys(grants))


# These rules need types, control flow or the linked pack. The compiler checks
# them, so a clean report from this line scanner says nothing about them.
LINT_UNCHECKED = frozenset(("SAP004", "SAP006", "SAP008", "SAP009", "SAP010", "SAP011", "SAP012", "SAP013", "SAP016"))
# This scanner checks only a part of these rules.
LINT_PARTIAL = {
    "SAP005": "this linter checks --@grants. The compiler checks the fuel limit",
    "SAP015": "this linter checks the triggers of quest objectives. The compiler checks every other cook schema",
    "SAP018": "this linter checks confirmed_only. The compiler checks seals",
    "SAP037": "this linter checks after inside one file, and unknown kernel names only with --package. The compiler checks the whole graph and table access",
}
CONFIRMED_CODES = frozenset(("SAP018", "SAP044", "SAP070", "SAP056", "SAP062"))
# After one of these tokens, or after a then or else that belongs to an if-expression, `if`
# starts an expression, which has no `end`. A > that closes a type argument list is no operator.
EXPR_BEFORE_IF = frozenset(("=", "(", ",", "{", "[", "return", "and", "or", "not", "+", "-", "*", "/", "%", "^", "#", "<", ">", "..",
                            "in", "while", "until", "if", "elseif"))
LUAU_TOKEN = re.compile(r"[A-Za-z_]\w*|\d[\w.]*|\.\.\.?|[^\s\w]")
TYPE_ARG_TOKEN = re.compile(r"""[A-Za-z_]\w*|\.\.\.|[.,?|&:(){}\[\]<>"'=-]""")


class IfScanner:
    """Tell if statements from if-expressions. Pass every token of the masked source, in order."""

    def __init__(self):
        self.tokens = []
        # One entry for each open block: the number of its if-expressions that wait for their else.
        self.open_exprs = [0]
        self.expr_arm = False

    def push(self):
        self.open_exprs.append(0)

    def pop(self):
        if len(self.open_exprs) > 1:
            self.open_exprs.pop()
        else:
            self.open_exprs[0] = 0

    def _closes_type_args(self):
        """True when the last token, >, ends a type such as `x :: BitMask64<Actor>`."""
        toks, depth, i = self.tokens, 0, len(self.tokens) - 1
        while i >= 0:
            tok = toks[i]
            if tok == ">" and toks[i - 1:i] != ["-"]:
                depth += 1
            elif tok == "<":
                depth -= 1
                if not depth:
                    break
            elif tok in ("and", "or", "not", "then", "do", "end", "return", "local") or not TYPE_ARG_TOKEN.fullmatch(tok):
                return False
            i -= 1
        i -= 1
        while i >= 2 and toks[i - 1] == ".":
            i -= 2
        return i >= 1 and (toks[i - 1] in (":", "|", "&", "=") or toks[i - 2:i] == ["-", ">"])

    def feed(self, tok):
        """Return True when tok is an if that starts an expression."""
        before = self.tokens[-1] if self.tokens else ""
        is_expr = False
        if tok == "if":
            is_expr = (self.expr_arm if before in ("then", "else") else
                       before in EXPR_BEFORE_IF and not (before == ">" and self._closes_type_args()))
            self.open_exprs[-1] += is_expr
        elif tok == "then":
            self.expr_arm = self.open_exprs[-1] > 0
        elif tok == "else":
            self.expr_arm = self.open_exprs[-1] > 0
            self.open_exprs[-1] -= self.expr_arm
        self.tokens.append(tok)
        return is_expr


@lru_cache(maxsize=1)
def _lint_index():
    data = load_idl()
    members = data["members"]
    # An event key needs the grant of its producer. A Stage key also needs Stage.events.
    events = {}
    for e in data["events"]:
        need = dict.fromkeys((*(["Stage.events"] if e["mode"] == "stage" else []), e["producer"]))
        events[e["name"]] = events[e["domain_alias"]] = tuple(need)
    # D35 also needs the union of snapshot and command owners. The only world
    # table in v5.9 is ws/citizens_hot. Keep the base Flow IDL signatures frozen.
    grants = {m["name"]: tuple(m.get("required_grants") or ()) for m in members}
    for name in ("Struct.bind_world_table", "Jobs.dispatch_living_batch"):
        grants[name] += ("sapphire.social",)
    return (grants,
            # Coop.is_confirmed_tick itself waits for complete inputs, so any rule may call it.
            frozenset(m["name"] for m in members if m.get("complete_input_barrier")
                      and m["name"] != "Coop.is_confirmed_tick"), events,
            frozenset(m["name"] for m in members if m.get("available_in_jobs") is False))


@lru_cache(maxsize=1)
def _max_after():
    return next(m["max_after"] for m in load_idl()["members"] if m["name"] == "Jobs.define")


@lru_cache(maxsize=1)
def _handle_types():
    return frozenset(name for tag in load_idl()["handle_tags"] for name in (tag["luau_type"], *tag["aliases"]))


def _inside_call(code, name, pos):
    """True when pos is between the parentheses of a call to name."""
    start = code.rfind(name, 0, pos)
    inner = code[start + len(name):pos].lstrip() if start >= 0 else ""
    if not inner.startswith("("):
        return False
    depth = 0
    for ch in inner:
        depth += (ch in "({[") - (ch in ")}]")
        if not depth:
            return False
    return True


def _has_bit(text, mask):
    """True when an integer literal in one flags argument has a forbidden bit."""
    for t in re.findall(r"(?<![\w.])(?:0[xX][0-9a-fA-F_]+|0[bB][01_]+|\d[\d_]*)(?![\w.])", text):
        v = int(t.replace("_", ""), 0) if t[:2].lower() in ("0x", "0b") else int(t.replace("_", ""))
        if v <= 0xFFFF and v & mask:
            return True
    return False


def _flag_args(name, code, pos):
    """Text of argument number pos (0-based) for each complete one-line call."""
    for m in re.finditer(rf"\b{re.escape(name)}\s*\(", code):
        depth, start, args = 1, m.end(), []
        for i in range(m.end(), len(code)):
            ch = code[i]
            if ch in "({[":
                depth += 1
            elif ch in ")}]":
                depth -= 1
                if not depth:
                    args.append(code[start:i])
                    break
            elif ch == "," and depth == 1:
                args.append(code[start:i])
                start = i + 1
        if len(args) > pos:
            yield args[pos]


def _writes_bit(code, mask, wanted):
    """buffer.writeu16(var, off, value) with a forbidden bit, for the wanted buffers."""
    for m in re.finditer(r"\bbuffer\.writeu16\s*\(\s*(\w+)\s*,\s*([^,]+?)\s*,([^\n]*)", code):
        if wanted(m.group(1), m.group(2)) and _has_bit(m.group(3), mask):
            return True
    return False


def _reach(job_after, start):
    seen, todo = set(), list(job_after[start][1])
    while todo:
        name = todo.pop()
        if name not in seen:
            seen.add(name)
            todo.extend(job_after.get(name, (0, ()))[1])
    return seen


def _sap039_setting(key, value):
    """Match `key = value` with a plain, typed or bracket key and optional parentheses around the value."""
    return re.compile(rf"(?:(?<!\w){key}(?:\s*:\s*\w+\??)?|\[\s*{_luau_string(key)}\s*\])\s*=\s*(?:\(\s*)*{value}")


def _luau_string(text):
    return rf"""(?:"{text}"|'{text}'|`{text}`|\[\[{text}\]\]|\[=\[{text}\]=\])"""


SAP039_OVERFLOW = _sap039_setting("overflow", _luau_string("fail_deterministic"))
SAP039_DOUBLE = _sap039_setting("double_buffered", r"true\b")


JOB_DEFINE = re.compile(r"""\b(Jobs|Stage\.jobs)\.define\s*\(\s*(?P<q>["'])([^"']+)(?P=q)\s*,\s*\{""")


def _mask_comments(source):
    return STARTER_LITERAL.sub(
        lambda m: re.sub(r"[^\n]", " ", m.group()) if m.group().startswith("--") else m.group(), source)


def l4_job_names(source):
    """Names of the L4 kernels that one script defines."""
    return {m[3] for m in JOB_DEFINE.finditer(_mask_comments(source)) if m[1] == "Jobs"}


def lint_source(source, filename="script.luau", mode=None, package_jobs=None):
    """Check the SAP rules outside LINT_UNCHECKED line by line and return SARIF-ready findings.

    package_jobs holds the names of all L4 kernels of the package. Without it, a name in `after` that this
    script does not define is no finding.
    """
    findings = []
    lines = source.splitlines()
    try:
        detected_mode, grants = parse_grants_header(source, mode=mode)
    except ValueError as error:
        found = re.search(r"^--@(sim|stage|cook|test|shared)\b", source, re.M)
        detected_mode, grants = mode or (found and found.group(1)), None
        findings.append(("SAP005", 1, 1, str(error)))
    if not lines or lines[0].strip() != "--!strict":
        findings.append(("SAP001", 1, 1, "File must start with --!strict"))
    if detected_mode is None:
        findings.append(("SAP001", min(2, max(1, len(lines))), 1, "Missing --@sim/--@stage/--@cook/--@test directive"))

    # Strip comments line-by-line for lightweight static scans.
    masked = _mask_comments(source)
    bare = STARTER_LITERAL.sub(
        lambda m: m.group() if len(m.group()) < 2 else
        m.group()[0] + re.sub(r"[^\n]", " ", m.group()[1:-1]) + m.group()[-1], masked)
    code_lines = masked.split("\n")
    bare_lines = bare.split("\n")
    code_text = "\n".join(code_lines)
    for m_field in re.finditer(r"\b\w+\s*=\s*[^,;{}\n]*::\s*(\w+)[ \t]*(?=[,;}\n])", bare):
        if m_field[1] in _handle_types() and _inside_call(bare, "Save.state_v2", m_field.start()):
            findings.append(("SAP028", bare.count("\n", 0, m_field.start()) + 1, 1,
                             f"Save.state_v2 handle field must be optional; declare it as {m_field[1]}?"))
    block_stack = []
    pending_do = False
    ifs = IfScanner()
    block_depth = 0
    job_depth = 0
    pending_job_fn = False
    in_rule = False
    rule_base_depth = 0
    rule_confirmed = False
    rule_called_solve_wfc = False
    rule_is_wfc_ready = False
    in_hot_hook = False
    in_stage_hot_hook = False
    in_stage_tick_or_ui = False
    stage_hot_base_depth = 0
    has_tier_guard = bool(re.search(r"(?:Stage\.(?:render\.(?:capabilities|caps_fast|active_tier)|platform\.thermal_tier)|World\.governor_budget)\s*\(", code_text))
    has_tier_fallback_check = "tier_fallback_required" in code_text
    has_is_dev_guard = "Stage.IS_DEV" in code_text
    has_st8_guard = bool(re.search(r"\b(?:ST8_CHECKED|strobe_budget|strobe_budget_fast|set_strobe_guard)\b", code_text))
    has_worldforge_preset = "Define.worldforge_preset" in code_text
    has_liveops_schedule = "Define.liveops_schedule" in code_text
    has_local_slot_check = "local_slot(" in code_text
    has_studio_tx_end = bool(re.search(r"\bStage\.studio\.(?:commit_tx|abort_tx)\s*\(", code_text))
    has_release_dyn_mesh = bool(re.search(r"\bStage\.mesh\.release_dynamic_mesh\s*\(", code_text))
    has_release_dyn_tex = bool(re.search(r"\bStage\.render\.release_dynamic_texture\s*\(", code_text))
    has_release_nav_cut = bool(re.search(r"\bNav\.release_nav_cut\s*\(", code_text))
    has_release_flow_field = bool(re.search(r"\bNav\.release_flow_field\s*\(", code_text))
    has_despawn_swarm = bool(re.search(r"\bMounts\.despawn_swarm\s*\(", code_text))
    has_release_ribbon = bool(re.search(r"\bStage\.vfx\.release_ribbon\s*\(", code_text))
    has_release_wind = bool(re.search(r"\bStage\.light\.release_wind_volume\s*\(", code_text))
    has_release_strand = bool(re.search(r"\bStage\.anim\.release_fluid_strand\s*\(", code_text))
    has_release_pin = bool(re.search(r"\bStage\.anim\.release_cloth_pin\s*\(", code_text))
    has_cook_custom_shader = bool(re.search(r"\bStage\.define\.(?:custom_shader|compute_kernel)\s*\(", code_text))
    has_untrusted_ugc = bool(re.search(r'''\b(?:ugc_package\s*=\s*true|trust_tier\s*=\s*(?P<q>["'])ugc(?P=q))''', code_text))
    has_stage_custom_dispatch = bool(re.search(r"\bStage\.render\.(?:dispatch_compute|submit_custom_pass)\s*\(", code_text))
    dispatch_bind_vars = set()
    for m_disp in re.finditer(r"\bStage\.render\.dispatch_compute\s*\(([^)]*)\)", code_text):
        dargs = _split_top_level(m_disp.group(1))
        if len(dargs) >= 5 and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", dargs[4]):
            dispatch_bind_vars.add(dargs[4])
    for m_pass in re.finditer(r"\bStage\.render\.submit_custom_pass\s*\(([^)]*)\)", code_text):
        pargs = _split_top_level(m_pass.group(1))
        if len(pargs) >= 3 and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", pargs[2]):
            dispatch_bind_vars.add(pargs[2])
    track_cmd_vars = set()
    for m_tr in re.finditer(r"\bStage\.cinema\.submit_track_batch\s*\(([^)]*)\)", code_text):
        targs = _split_top_level(m_tr.group(1))
        if targs and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", targs[0]):
            track_cmd_vars.add(targs[0])
    swarm_cmd_vars = set()
    for m_sw in re.finditer(r"\bMounts\.submit_swarm_cmds_batch\s*\(([^)]*)\)", code_text):
        sargs = _split_top_level(m_sw.group(1))
        if sargs and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", sargs[0]):
            swarm_cmd_vars.add(sargs[0])
    mod_mut_tables = {}
    mod_mut_scalars = {}
    flagged_mut_vars = set()
    stage_sim_re = re.compile(
        r"(?<!Stage\.)\b(?:World|Entity|Actor|Physics|Character|Nav|Ai|Combat|Fields|Economy|Social|"
        r"Politics|Living|Query|Save|LiveOps|Rng|Events|Tx|Narrative|Quest|Stealth|Arcane|Craft|Mounts|Coop|"
        r"Codex|Rule|Timeline|StateMachine|Vehicles|Progression|Ugc|Inventory|Jobs|Struct|Timer)\."
        r"|(?<!Stage\.)\bKernelMath\.(?!noise_|NOISE_TILE_REQ_STRIDE\b)"
    )
    for lineno, (raw_line, code) in enumerate(zip(lines, code_lines), 1):
        # Track --@job(...) / -- @job(...) / -- @stage @job(...) directive annotations (SAP040)
        m_job_ann = re.match(r"^\s*--\s*(?:@stage\s+)?@job\s*\(([^)]*)\)", raw_line)
        if m_job_ann:
            ann = m_job_ann.group(1)
            if "max_cmds_per_chunk_mc" not in ann or "max_cmds_per_chunk_da" not in ann:
                findings.append(("SAP040", lineno, 1, "--@job annotation must declare explicit max_cmds_per_chunk_mc and max_cmds_per_chunk_da caps"))
            pending_job_fn = True
        if re.search(r"\b(?:Jobs|Stage\.jobs)\.define\s*\(", code):
            pending_job_fn = True
        opened_job_this_line = False
        if pending_job_fn and re.search(r"\bfunction\b", code):
            job_depth = 1
            pending_job_fn = False
            opened_job_this_line = True
        in_job = job_depth > 0

        # Track Rule.on / Rule.when enclosing hook metadata (SAP044, SAP045, SAP046)
        m_rule = re.search(r"\b(Rule\.(?:on|when))\s*\(", code)
        if m_rule and detected_mode == "sim":
            in_rule = True
            rule_base_depth = block_depth
            # Inspect up to 12 lines ahead (stopping after the rule's handler `function(`) for options/modifiers.
            hdr_lines = []
            for j in range(lineno - 1, min(len(code_lines), lineno + 12)):
                hdr_lines.append(code_lines[j])
                if j > lineno - 1 and re.search(r"\bfunction\s*\(", code_lines[j]):
                    break
            hdr_chunk = "\n".join(hdr_lines)
            rule_confirmed = bool(re.search(r"\bconfirmed_only\s*=\s*true\b|:confirmed_only\s*\(", hdr_chunk))
            rule_called_solve_wfc = False
            rule_is_wfc_ready = bool(re.search(r"\bEvents\.(?:Craft\.)?wfc_solve_ready\b", code))
            in_hot_hook = bool(re.search(r"\bEvents\.(?:(?:World\.)?beat|(?:Physics\.)?post_step)\b", code))
            if re.search(r"\bEvents\.(?:Social\.)?fact_learned\b", code):
                if m_rule.group(1) == "Rule.on":
                    has_fact_filter = bool(re.search(r"\bwhere\s*=", hdr_chunk))
                else:
                    has_fact_filter = bool(re.search(r":where\s*\(|Events\.(?:Social\.)?fact_learned\s*,\s*\{", hdr_chunk))
                if not has_fact_filter:
                    findings.append(("SAP046", lineno, 1, "Events.Social.fact_learned must specify a where/filter predicate; or use Social.request_record_fact + Events.Social.fact_result"))

        starts_loop = bool(re.search(r"\b(?:for|while|repeat)\b", code))
        in_loop = ("loop" in block_stack) or starts_loop
        if detected_mode == "stage" and re.search(r"\bStage\.events\.(?:frame_ui|frame_render|tick_receipts)\s*\(", code):
            in_stage_hot_hook = True
            in_stage_tick_or_ui = bool(re.search(r"\bStage\.events\.(?:frame_ui|tick_receipts)\s*\(", code))
            stage_hot_base_depth = block_depth
        if re.search(r"\b(?:any|unknown|PodMap|PodView|DefinitionSpec)\b", bare_lines[lineno - 1]):
            findings.append(("SAP017", lineno, 1, "Avoid `any`/`unknown`/`PodMap`/`PodView`/`DefinitionSpec` in strict Sapphire Luau"))
        if detected_mode != "test" and re.search(r"\bTest\.", code):
            findings.append(("SAP007", lineno, 1, "Test.* helper cannot be called outside --@test"))
        if re.search(r"\b(?:Stage\.(?:render\.(?:set_hero_light|set_lut_blend)|vfx\.spawn_decal|anim\.set_cloth_pin|camera\.set_dof|debug\.draw_nav_path)|Ai\.eqs_query|Nav\.push_nav_cut)\s*\(", code):
            findings.append(("SAP072", lineno, 1, "Deprecated Pillar-02 duplicate or placeholder API spelling (v5.8); migrate via SAP072"))
        if re.search(r"\bBitMask64\s*<\s*number\s*>", code) or re.search(r"\bswarm_id\s*:\s*number\b", code):
            findings.append(("SAP067", lineno, 1, "Use typed SwarmHandle / BitMask64<ClothPinSlot> instead of raw swarm_id: number / BitMask64<number>"))
        if detected_mode == "sim":
            for banned in (r"\bpairs\s*\(", r"\bnext\s*\(", r"\bpcall\s*\(", r"\bstring\.format\s*\(",
                           r"\bos\.", r"\bmath\.random\b"):
                m = re.search(banned, bare_lines[lineno - 1])
                if m:
                    findings.append(("SAP002", lineno, m.start() + 1, f"Banned nondeterministic/allocating call in --@sim: {m.group(0).strip()}"))
            m_timer = re.search(r"\bTimer\.after\s*\(", code)
            if m_timer:
                findings.append(("SAP019", lineno, m_timer.start() + 1, "Timer.after allocates closures; use Timer.define + Timer.arm"))
            if re.search(r"\b(?:Events\.(?:after|every|once)|Timer\.every)\s*\(", code):
                findings.append(("SAP049", lineno, 1, "Closure-allocating Events.{after,every,once}/Timer.every in --@sim; use Timer.define + Timer.arm"))
            if re.search(r"\b(?:Stage\.(?:events\.(?:waterline_changed|drr_tier_changed)|sim_read\.swim_state_fast|post\.drr_stats_fast)|WaterlineState)\b", code):
                findings.append(("SAP070", lineno, 1, "L5 Stage waterline/DRR presentation telemetry forbidden in deterministic --@sim (G8)"))
            elif re.search(r"\bStage\.(?:sim_read\.coop_net_telemetry_fast|platform\.delivery_)", code):
                findings.append(("SAP057", lineno, 1, "Local L5 telemetry (coop_net_telemetry_fast / delivery_*) forbidden in deterministic --@sim"))
            elif (re.search(r"\b(?:DynamicMeshHandle|DynamicTexHandle|CustomPassHandle|ComputeKernelHandle)\b", code)
                  or re.search(r"\bStage\.(?:mesh\.(?:create_dynamic_mesh|upload_dynamic_mesh|extrude_spline_mesh|submit_dynamic_uploads_batch)|render\.(?:create_dynamic_texture|upload_texture_rect|submit_texture_uploads_batch|dispatch_compute|submit_custom_pass))\b", code)):
                findings.append(("SAP060", lineno, 1, "L5 procedural graphics handle/command forbidden in deterministic --@sim (G8)"))
            elif re.search(r"\bStage\.(?:render|light|post|material|mesh|decal)\.", code):
                findings.append(("SAP021", lineno, 1, "Rendering Stage domain cannot be called inside --@sim"))
            elif re.search(r"\bStage\.jobs\.", code):
                findings.append(("SAP042", lineno, 1, "L4 --@sim cannot reference L5 Stage.jobs / StageSoaArena (G8 presentation independence)"))
            elif re.search(r"\bStage\.", code):
                findings.append(("SAP001", lineno, 1, "Stage.* cannot be called inside --@sim"))
            if re.search(r"\bmath\.noise\s*\(", code):
                findings.append(("SAP063", lineno, 1, "Non-deterministic float math.noise forbidden in --@sim; use Q16.16 KernelMath.noise_*"))
            if (block_stack.count("loop") >= 2 or (block_stack.count("loop") >= 1 and starts_loop)) and re.search(r"\bKernelMath\.noise_(?:value2|grad2|grad3|worley2|fbm2)_q16\s*\(", code):
                findings.append(("SAP063", lineno, 1, "Unbatched scalar KernelMath.noise_*_q16 inside nested 2D loop; use NoiseTileReq32 + KernelMath.noise_fill_tile_buf"))
            if re.search(r"\bCraft\.solve_wfc\s*\(", code):
                if in_rule:
                    rule_called_solve_wfc = True
                if re.search(r"\b(?:math\.random|os\.time|os\.clock)\b", code):
                    findings.append(("SAP062", lineno, 1, "Craft.solve_wfc seed must be deterministic (World.pcg_seed_fast / KernelMath.noise_hash2_u32)"))
            if in_rule and rule_called_solve_wfc and not rule_is_wfc_ready and re.search(r"\bCraft\.wfc_result_buf\s*\(", code) and "wfc_status_fast" not in code_text:
                findings.append(("SAP062", lineno, 1, "Craft.wfc_result_buf called in same hook as Craft.solve_wfc before commit_tick; await Events.Craft.wfc_solve_ready or check Craft.wfc_status_fast"))
            if in_rule and not rule_confirmed and re.search(r"\bPolitics\.stamp_modular_settlement\s*\(", code):
                findings.append(("SAP062", lineno, 1, "Politics.stamp_modular_settlement requires confirmed_only = true on Rule.on/Rule.when"))
            if in_loop and re.search(r"\b(?:Physics\.(?:impulse|apply_force|set_velocity|raycast)|Character\.move_wish)\s*\(", code):
                findings.append(("SAP025", lineno, 1, "Per-body Physics/Character call inside loop; pack into buffer and use Physics.submit_batch/raycast_batch or Character.move_batch"))
            if in_loop and re.search(r"\b(?:Social\.(?:sfdb_axis|citizen_core)|Economy\.(?:market_price|execute_trade)|Politics\.(?:polity_info|relation)|Living\.habitat_biomass|Fields\.sample|Ai\.npc_need|Entity\.object_core)\s*\(", code):
                findings.append(("SAP043", lineno, 1, "Unbatched scalar living-world call inside loop; use *_batch() or *_fast()"))
            if in_loop and re.search(r"\b(?:Nav\.find_path_buf|Ai\.eqs_query_buf|Mounts\.command_swarm)\s*\(", code):
                findings.append(("SAP065", lineno, 1, "Unbatched Pillar-02 Nav/Ai/Mounts call inside loop; use Nav.find_paths_batch, Ai.eqs_query_batch, or Mounts.submit_swarm_cmds_batch"))
            if re.search(r"\bWorld\.water_height\s*\(", code):
                findings.append(("SAP067", lineno, 1, "Bare World.water_height hides dry/frozen/unready states from 0.0 m; use World.sample_water_fast() -> WaterSurfaceState"))
            if re.search(r"\bMounts\.(?:command_swarm|swarm_state)\s*\([^)]*,\s*\d+", code):
                findings.append(("SAP067", lineno, 1, "Raw numeric swarm_id literal forbidden; use typed SwarmHandle from Mounts.spawn_swarm"))
            if re.search(r"\bNav\.request_nav_cut\s*\(", code) and not has_release_nav_cut:
                findings.append(("SAP068", lineno, 1, "Nav.request_nav_cut without matching Nav.release_nav_cut handle cleanup"))
            if re.search(r"\bNav\.subscribe_flow_field\s*\(", code):
                if in_loop or in_hot_hook:
                    findings.append(("SAP068", lineno, 1, "Nav.subscribe_flow_field inside loop/hot hook; subscribe once and reuse FlowFieldHandle"))
                elif not has_release_flow_field:
                    findings.append(("SAP068", lineno, 1, "Nav.subscribe_flow_field without matching Nav.release_flow_field cleanup"))
            if re.search(r"\bMounts\.spawn_swarm\s*\(", code) and not has_despawn_swarm:
                findings.append(("SAP068", lineno, 1, "Mounts.spawn_swarm without matching Mounts.despawn_swarm cleanup"))
            m_swarm_cnt = re.search(r"\bMounts\.spawn_swarm\s*\([^,]+,\s*[^,]+,\s*(\d+)", code)
            if m_swarm_cnt and int(m_swarm_cnt.group(1)) > 300 and not has_tier_guard:
                findings.append(("SAP071", lineno, 1, f"Mounts.spawn_swarm count={m_swarm_cnt.group(1)} exceeds 300 ML swarm boid cap without governor/tier guard"))
            if (re.search(r"\bMounts\.pack_swarm_cmd\s*\(.*\b(?:0x8000|32768)\b", code, re.I)
                    or _writes_bit(code, 0x8000, lambda v, off: "swarm" in v.lower() or v in swarm_cmd_vars and off in ("28", "30"))
                    or any(re.search(rf"\bbuffer\.writeu16\s*\(\s*{re.escape(sv)}\s*,\s*(?:28|30)\s*,[^)]*\b(?:0x8000|32768)\b", code, re.I) for sv in swarm_cmd_vars)):
                findings.append(("SAP071", lineno, 1, "Forbidden SO6 bypass flag 0x8000 in SwarmCmd32"))
            if in_rule and not rule_confirmed and re.search(r"\b(?:World\.time_skip_checked|World\.time_skip|Politics\.(?:declare_war|set_union_law|break_treaty)|Social\.continue_as_heir|Quest\.spawn_emergent)\s*\(", code):
                findings.append(("SAP044", lineno, 1, "Barrier-protected living-world mutation requires confirmed_only = true on Rule.on/Rule.when"))
            if in_rule and not rule_confirmed and re.search(r"\b(?:World\.(?:set_weather|trigger_lightning)|Fields\.carve_sdf_batch)\s*\(", code):
                findings.append(("SAP070", lineno, 1, "World.set_weather / trigger_lightning / Fields.carve_sdf_batch requires confirmed_only = true on Rule.on/Rule.when"))
            m_imp = re.search(r"\bFields\.submit_spell_impulses_batch\s*\([^,]+,\s*(\d+)\s*\)", code)
            if m_imp and int(m_imp.group(1)) > 16 and not has_tier_guard:
                findings.append(("SAP070", lineno, 1, f"Fields.submit_spell_impulses_batch count={m_imp.group(1)} exceeds 16 ML Pool 5 cap without governor guard"))
            m_carve = re.search(r"\bFields\.carve_sdf_batch\s*\([^,]+,\s*(\d+)\s*\)", code)
            if m_carve and int(m_carve.group(1)) > 346 and not has_tier_guard:
                findings.append(("SAP070", lineno, 1, f"Fields.carve_sdf_batch count={m_carve.group(1)} exceeds 346-brick ML cap without governor guard"))
            if in_rule and not rule_confirmed and re.search(r"\b(?:Save\.(?:request_checkpoint|kv_set|kv_delete)|Coop\.(?:request_calendar_vote|cancel_time_vote)|Ugc\.(?:hire_pawn|dismiss_pawn|import_blueprint|import_book|register_world_seed))\s*\(", code):
                findings.append(("SAP056", lineno, 1, "Barrier-protected Save/Coop/Ugc mutation requires confirmed_only = true on Rule.on/Rule.when"))
            if re.search(r"\bCoop\.player_at\s*\(", code):
                findings.append(("SAP058", lineno, 1, "Deprecated Coop.player_at; use Coop.player_actor"))
            if in_hot_hook and re.search(r"\b(?:Economy\.market_price|Politics\.polity_info|Social\.citizen_core|World\.calendar|World\.weather)\s*\(", code):
                findings.append(("SAP045", lineno, 1, "Allocating living-world *View call inside hot beat/post_step hook; use *_fast() or *_batch()"))
            if in_hot_hook and re.search(r"\b(?:Nav\.agent_state|Ai\.npc_pad|Mounts\.(?:mount_state|pet_state|swarm_state))\s*\(", code):
                findings.append(("SAP066", lineno, 1, "Allocating Pillar-02 *View getter inside hot beat/post_step hook; use *_fast() or *_batch()"))
            if re.search(r"\blocal\s+[A-Za-z_]\w*\s*=\s*Social\.record_fact\s*\(", code):
                findings.append(("SAP046", lineno, 1, "Deprecated S3-paradox Social.record_fact return captured; use Social.request_record_fact + Events.Social.fact_result"))
            if re.search(r"\b(?:Politics\.(?:jurisdiction_at_fast|propose_treaty|break_treaty)|Economy\.market_quote_fast|Query\.batch_citizens_in_district)\s*\(\s*\d+", code):
                findings.append(("SAP047", lineno, 1, "Raw numeric literal passed as typed PolityId/DistrictId handle; pass typed Handle64"))
            if re.search(r"\bHandle64\.fact\s*\(", code) and (
                re.search(r"\b(?:Social\.propose_sfdb_delta|Politics\.file_warrant)\b", code_text)
                or re.search(r"\bHandle64\.fact\s*\(\s*\d+", code)
            ):
                findings.append(("SAP050", lineno, 1, "Raw Handle64.fact integer cast forbidden in Social/Politics; use FactId from fact_result/fact_learned"))
            if re.search(r"\bPhysics\.create_joint\s*\(", code):
                findings.append(("SAP026", lineno, 1, "Deprecated S3-violating Physics.create_joint; use Physics.request_joint + Events.Physics.joint_result"))
            if re.search(r"\bVehicles\.platform_pose_f64\s*\(", code):
                findings.append(("SAP026", lineno, 1, "Deprecated f32-truncating Vehicles.platform_pose_f64; use Vehicles.platform_pose_dvec3"))
            if re.search(r'\bPhysics\.(?:raycast|sweep_box|sweep_capsule|sweep_sphere|overlap_box|overlap_capsule|overlap_sphere)\s*\(.*,\s*"[^"]*"\s*\)', code):
                findings.append(("SAP027", lineno, 1, "Raw string collision mask literal; use CollisionLayer.mask(...)"))
            # SAP028: detect module-scope mutable table/scalar outside Save.state_v2
            if block_depth == 0:
                m_loc = re.match(r"^\s*local\s+([A-Za-z_][A-Za-z0-9_]*)(?:\s*:\s*[^=]+)?\s*=\s*(.+?)\s*$", code)
                if m_loc:
                    vname, rhs = m_loc.group(1), m_loc.group(2)
                    if re.fullmatch(r"\{\s*\}", rhs):
                        mod_mut_tables[vname] = lineno
                    elif re.fullmatch(r"(?:-?\d+(?:\.\d+)?|true|false|nil|\"[^\"]*\")", rhs):
                        mod_mut_scalars[vname] = lineno
            else:
                for vname in list(mod_mut_tables):
                    if vname not in flagged_mut_vars and re.search(rf"\b{re.escape(vname)}\s*\[[^\]]+\]\s*=(?!=)", code):
                        flagged_mut_vars.add(vname)
                        findings.append(("SAP028", mod_mut_tables[vname], 1,
                                         f"Sim module-level mutable table `{vname}` mutated inside hook; store in Save.state_v2(...)"))
                for vname in list(mod_mut_scalars):
                    if vname not in flagged_mut_vars and re.search(rf"(?:^|[;\s]){re.escape(vname)}\s*(?:\+|-|\*|/)?=(?!=)", code):
                        flagged_mut_vars.add(vname)
                        findings.append(("SAP028", mod_mut_scalars[vname], 1,
                                         f"Sim module-level mutable scalar `{vname}` mutated inside hook; store in Save.state_v2(...)"))
        elif detected_mode == "stage":
            if stage_sim_re.search(code):
                findings.append(("SAP001", lineno, 1, "Sim domain cannot be called inside --@stage"))
            if re.search(r"\bstring\.format\s*\(", code) and "assert_zero_allocs" in source:
                findings.append(("SAP003", lineno, 1, "string.format allocates before assert_zero_allocs; use Stage.debug.draw_text_id or Stage.loc.format_args"))
            if in_loop and re.search(r"\bStage\.(?:material\.set_(?:float|color)|light\.update_light|debug\.draw_(?:line|box|sphere|ray|capsule))\s*\(", code):
                findings.append(("SAP022", lineno, 1, "Per-entity Stage setter inside loop; pack into buffer and use set_batch/submit_batch/draw_batch"))
            if in_loop and re.search(r"\bStage\.(?:ui\.(?:patch_layout|ui_patch4|set_motion_state|show_toast)|audio\.(?:post_event|post_event_handle|set_rtpc|set_bus_gain|set_music_stem)|foley\.trigger_foley|loc\.(?:format|format_args)|map\.add_pin)\s*\(", code):
                findings.append(("SAP051", lineno, 1, "Unbatched scalar Stage.ui/audio/foley/loc/map call inside loop; use *_batch() or format_batch_buf()"))
            if in_loop and re.search(r"\b(?:Stage\.anim\.set_\w+|Stage\.vfx\.spawn|Stage\.light\.set_hero_rig)\s*\(", code):
                findings.append(("SAP065", lineno, 1, "Unbatched Pillar-02 Stage.anim/vfx/light call inside loop; use AnimCmd32/VfxSpawnCmd32/HeroLightRig16 batch submission"))
            if re.search(r"\baerial_perspective_km\b", code):
                findings.append(("SAP067", lineno, 1, "AtmoSkySpec.aerial_perspective_km has km/Meters unit mismatch; use aerial_perspective_m (Meters)"))
            if in_stage_hot_hook:
                if re.search(r"\bStage\.(?:profiler\.(?:vm_stats|memory_stats|frame_budget|gpu_pass_stats|render_graph_stats|vram_stats|pso_stats)|audio\.beat_info|platform\.safe_area_insets|loc\.format)\s*\(", code):
                    findings.append(("SAP052", lineno, 1, "Allocating Stage *View getter inside hot hook; use *_fast() or format_id_buf/format_batch_buf"))
                elif re.search(r"\bStage\.post\.strobe_budget\s*\(", code) and ("assert_zero_allocs" in source or in_loop):
                    findings.append(("SAP052", lineno, 1, "Allocating Stage.post.strobe_budget() in zero-alloc/loop hot path; use Stage.a11y.strobe_budget_fast()"))
                elif re.search(r"\bStage\.post\.strobe_budget\s*\(", code) and in_stage_tick_or_ui:
                    findings.append(("SAP066", lineno, 1, "Allocating Stage.post.strobe_budget() inside hot tick_receipts/frame_ui hook; use Stage.post.strobe_budget_fast()"))
                if (re.search(r"\bStage\.(?:light\.cluster_stats|render\.capabilities|decal\.stats)\s*\(", code)
                        or re.search(r"\bStage\.light\.set_hero_rig\s*\([^)]*\{", code)
                        or re.search(r'''\bStage\.cinema\.seek_rational\s*\([^)]*(?:\btostring\s*\(|["']\d+["'])''', code)
                        or re.search(r"\bStage\.debug\.draw_nav_path\s*\([^)]*\{", code)):
                    findings.append(("SAP066", lineno, 1, "Allocating Pillar-02 getter or table/string literal inside hot Stage hook; use *_fast()/pack_hero_rig/seek_rational_i64/draw_polyline_buf"))
            if re.search(r"\bStage\.vfx\.try_spawn_ribbon_rail\s*\(", code) and not has_release_ribbon:
                findings.append(("SAP068", lineno, 1, "Stage.vfx.try_spawn_ribbon_rail without matching Stage.vfx.release_ribbon cleanup"))
            if re.search(r"\bStage\.light\.spawn_wind_volume\s*\(", code) and not has_release_wind:
                findings.append(("SAP068", lineno, 1, "Stage.light.spawn_wind_volume without matching Stage.light.release_wind_volume cleanup"))
            if re.search(r"\bStage\.anim\.try_spawn_fluid_strand\s*\(", code) and not has_release_strand:
                findings.append(("SAP068", lineno, 1, "Stage.anim.try_spawn_fluid_strand without matching Stage.anim.release_fluid_strand cleanup"))
            if re.search(r"\bStage\.anim\.try_attach_cloth_pin\s*\(", code) and not has_release_pin:
                findings.append(("SAP068", lineno, 1, "Stage.anim.try_attach_cloth_pin without matching Stage.anim.release_cloth_pin cleanup"))
            m_halo = re.search(r"\bspatial_halo_px\s*=\s*(\d+)", code)
            if m_halo and int(m_halo.group(1)) > 16:
                findings.append(("SAP069", lineno, 1, f"Compositor spatial_halo_px={m_halo.group(1)} exceeds 16 px tile halo cap"))
            if re.search(r"\bStage\.cinema\.trigger_cutin\s*\(", code):
                if in_loop:
                    findings.append(("SAP068", lineno, 1, "Stage.cinema.trigger_cutin inside loop overflows bounded track pool"))
                if not has_st8_guard:
                    findings.append(("SAP069", lineno, 1, "Stage.cinema.trigger_cutin requires Stage.post.strobe_budget_fast() / ST8 strobe guard"))
            if (re.search(r"\bCinemaTrackCmd32\b.*\b(?:0x8000|32768)\b", code, re.I)
                    or _writes_bit(code, 0x8000, lambda v, off: v in track_cmd_vars and off == "26")):
                findings.append(("SAP069", lineno, 1, "Forbidden ST8 bypass flag 0x8000 in CinemaTrackCmd32"))
            m_decal_batch = re.search(r"\bStage\.decal\.spawn_batch\s*\([^,]+,\s*(\d+)\s*\)", code)
            if m_decal_batch and int(m_decal_batch.group(1)) > 64 and not has_tier_guard:
                findings.append(("SAP070", lineno, 1, f"Stage.decal.spawn_batch count={m_decal_batch.group(1)} exceeds 64 ML decal cap without tier guard"))
            if (in_loop or in_stage_hot_hook) and re.search(r"\bStage\.(?:light\.(?:try_spawn_point|try_spawn_spot|spawn_wind_volume)|material\.try_create_instance|mesh\.try_create_instance_batch|decal\.try_spawn|vfx\.(?:try_spawn|try_spawn_ribbon_rail)|anim\.(?:try_spawn_fluid_strand|try_attach_cloth_pin))\s*\(", code):
                findings.append(("SAP068", lineno, 1, "Pool-allocating Pillar-02 try_spawn*/try_create* inside loop or hot Stage hook; allocate at init or reuse pooled handle"))
            if re.search(r'\bStage\.ui\.(?:show_toast|show_caption)\s*\([^,]+,\s*"[^"]*"', code) or re.search(r"\bbit32\.\w+\s*\(\s*Stage\.platform\.accessibility_flags\s*\(", code):
                findings.append(("SAP053", lineno, 1, "Hardcoded UI string literal or bit32 on 64-bit accessibility_flags; use LocId + show_*_id or Stage.a11y.prefs_fast()"))
            if (any(_has_bit(a, 0x8000) for a in _flag_args("Stage.ui.pack_spring_cmd", code, 8))
                    or any(_has_bit(a, 0x8000) for a in _flag_args("Stage.a11y.pack_node_cmd", code, 6))
                    or re.search(r"\bStage\.a11y\.pack_node_cmd\s*\(\s*[^,]+,\s*[^,]+,\s*[^,]+,\s*[^,]+,\s*0\s*,", code)):
                findings.append(("SAP054", lineno, 1, "Illegal ST8/SO6 bypass flag 0x8000 or empty LocId=0 on A11y node"))
            if re.search(r"\bStage\.(?:ui|foley|vfx|material)\.bind_\w+\s*\(", code):
                if block_depth > 0 or re.search(r"\bfunction\s*\(", code):
                    findings.append(("SAP014", lineno, 1, "Stage.*.bind_* must be top-level declarative with static descriptor (no callback/closure)"))
            if re.search(r"\bStage\.ui\.request_consent_dialog\s*\(", code) and not has_local_slot_check:
                findings.append(("SAP014", lineno, 1, "Stage.ui.request_consent_dialog requires Stage.sim_read.local_slot() H12 guard"))
            if re.search(r"\bStage\.(?:ui\.set_focus|audio\.(?:state|switch|stop_event))\s*\(", code) or re.search(r"\bStage\.input\.(?:play_haptic_curve|set_trigger_effect)\s*\(\s*\d+", code):
                findings.append(("SAP058", lineno, 1, "Deprecated v5.6 alias or literal non-local haptic slot; use canonical v5.6 replacement"))
            if not has_tier_guard and re.search(r"\bStage\.(?:render\.set_kuwahara\s*\(\s*true|post\.set_bokeh_dof\s*\(|cinema\.set_aov_hook\s*\()", code):
                findings.append(("SAP023", lineno, 1, "Desktop-High render feature called without Stage.render.capabilities() or thermal_tier() guard"))
            if re.search(r"\bStage\.studio\.begin_tx\s*\(", code) and not has_studio_tx_end:
                findings.append(("SAP055", lineno, 1, "Stage.studio.begin_tx() without matching Stage.studio.commit_tx()/abort_tx()"))
            m_cm = re.search(r"\bStage\.mesh\.create_dynamic_mesh\s*\(\s*(\d+)", code)
            if re.search(r"\bStage\.mesh\.create_dynamic_mesh\s*\(", code):
                if in_loop or in_stage_hot_hook:
                    findings.append(("SAP059", lineno, 1, "Stage.mesh.create_dynamic_mesh inside loop or hot hook; allocate once at module init"))
                elif not has_release_dyn_mesh:
                    findings.append(("SAP059", lineno, 1, "Stage.mesh.create_dynamic_mesh without matching Stage.mesh.release_dynamic_mesh"))
                if m_cm and int(m_cm.group(1)) > 65536:
                    findings.append(("SAP059", lineno, 1, f"create_dynamic_mesh max_verts={m_cm.group(1)} exceeds 65,536 pool cap"))
            m_ct = re.search(r"\bStage\.render\.create_dynamic_texture\s*\(\s*(\d+)\s*,\s*(\d+)", code)
            if re.search(r"\bStage\.render\.create_dynamic_texture\s*\(", code):
                if in_loop or in_stage_hot_hook:
                    findings.append(("SAP059", lineno, 1, "Stage.render.create_dynamic_texture inside loop or hot hook; allocate once at module init"))
                elif not has_release_dyn_tex:
                    findings.append(("SAP059", lineno, 1, "Stage.render.create_dynamic_texture without matching Stage.render.release_dynamic_texture"))
                if m_ct:
                    tw, th = int(m_ct.group(1)), int(m_ct.group(2))
                    if tw > 1024 or th > 1024 or ((tw > 256 or th > 256) and not has_tier_guard):
                        findings.append(("SAP059", lineno, 1, f"create_dynamic_texture({tw}, {th}) exceeds pool cap or ML 256x256 cap without tier guard"))
            if re.search(r"\bStage\.render\.(?:dispatch_compute|submit_custom_pass)\s*\(", code):
                if not (has_tier_guard or has_tier_fallback_check):
                    findings.append(("SAP061", lineno, 1, "Stage.render.dispatch_compute/submit_custom_pass requires active_tier()/capabilities() or 'tier_fallback_required' fallback guard"))
            if (re.search(r"\b(?:Stage\.render\.(?:dispatch_compute|submit_custom_pass)|CustomDispatchCmd32)\b.*\b0x(?:4000|8000|C000)\b", code, re.I)
                    or _writes_bit(code, 0xC000, lambda v, off: v in dispatch_bind_vars or re.search("bind|dispatch|custom", v, re.I)
                                   or has_stage_custom_dispatch and off == "26")):
                findings.append(("SAP060", lineno, 1, "Forbidden readback/raw-WGSL dispatch flag 0x4000/0x8000 in CustomDispatchCmd32"))
            if not has_is_dev_guard:
                if re.search(r"\bStage\.debug\.(?:set_physics_overlay|draw_physics_body)\s*\(", code):
                    findings.append(("SAP028", lineno, 1, "Stage.debug physics overlay called without Stage.IS_DEV guard"))
                elif re.search(r"\bStage\.(?:debug\.(?:set_living_world_overlay|draw_living_batch)|profiler\.worldsim_stats_fast)\s*\(", code):
                    findings.append(("SAP048", lineno, 1, "Stage.debug living-world overlay or Stage.profiler.worldsim_stats_fast called without Stage.IS_DEV guard"))
                elif re.search(r"\bStage\.(?:studio\.|debug\.(?:causal_|flight_|request_srepro_capture|mcp_))", code):
                    findings.append(("SAP055", lineno, 1, "Stage.studio.* or Stage.debug.* causal/MCP call requires Stage.IS_DEV guard"))
                elif re.search(r"\bStage\.(?:debug|profiler)\.", code):
                    findings.append(("SAP007", lineno, 1, "Stage.debug.* / Stage.profiler.* called without Stage.IS_DEV guard"))
        elif detected_mode == "cook":
            if has_worldforge_preset and re.search(r"\b(?:math\.random|os\.clock)\s*\(", code):
                findings.append(("SAP050", lineno, 1, "Nondeterministic math.random/os.clock forbidden in Define.worldforge_preset"))
            if has_liveops_schedule and re.search(r"\bos\.(?:time|clock)\s*\(", code):
                findings.append(("SAP057", lineno, 1, "Nondeterministic os.time/os.clock forbidden in Define.liveops_schedule"))
            m_halo_c = re.search(r"\bspatial_halo_px\s*=\s*(\d+)", code)
            if m_halo_c and int(m_halo_c.group(1)) > 16:
                findings.append(("SAP069", lineno, 1, f"cutin_preset spatial_halo_px={m_halo_c.group(1)} exceeds 16 px tile halo cap"))
            m_boids_c = re.search(r"\bmax_boids_ml\s*=\s*(\d+)", code)
            if m_boids_c and int(m_boids_c.group(1)) > 300:
                findings.append(("SAP071", lineno, 1, f"Define.swarm_archetype max_boids_ml={m_boids_c.group(1)} exceeds 300 ML swarm boid cap"))

        # v5.4/v5.5 Compute Jobs & Value Struct static checks (SAP029-SAP042)
        if in_job:
            body_code = code.split("function", 1)[1] if opened_job_this_line else code
            if re.search(r"\b(?:table\.create|table\.insert|string\.sub|string\.gsub|coroutine\.)\b", body_code) or "{" in body_code:
                findings.append(("SAP029", lineno, 1, "Heap/table/string/coroutine construct forbidden inside --@job kernel"))
            if re.search(r"\bwhile\s+true\b", code):
                findings.append(("SAP030", lineno, 1, "Unbounded `while true` loop forbidden inside --@job kernel"))
            m_for = re.search(r"\bfor\s+\w+\s*=\s*\d+\s*,\s*(\d+)", code)
            if m_for and int(m_for.group(1)) > 64:
                findings.append(("SAP030", lineno, 1, f"Bounded loop upper limit {m_for.group(1)} > 64 exceeds --@job max_iters"))
            if detected_mode == "sim":
                if re.search(r"\b(?:vector\.angle|math\.(?:sin|cos|tan|atan2|exp|log|pow))\s*\(", code):
                    findings.append(("SAP031", lineno, 1, "Non-deterministic math/libm op inside L4 --@job; use KernelMath.{sin,cos,atan2}"))
                for m_km in re.finditer(r"\bKernelMath\.\w+(?=\s*\()", bare_lines[lineno - 1]):
                    if m_km.group() in _lint_index()[3]:
                        findings.append(("SAP031", lineno, m_km.start() + 1, f"{m_km.group()} is not available inside --@job; the kernel has no opcode with a usable result"))
                if re.search(r"\b(?:Rng\.fork|World\.set_flag|World\.add_counter|Combat\.deal_damage)\s*\(", code):
                    findings.append(("SAP032", lineno, 1, "Direct world mutation or Rng.fork forbidden inside L4 --@job; use cmds:emit and KernelMath.philox_*"))
                # SAP038 (v5.5): allow RO living-world SoA reads (Struct.bind_world_table, *.read_*, Fields.sample_batch)
                # while rejecting SO6-gated mutators, Narrative.*, ConsentToken, and op >= 0x8000.
                if re.search(
                    r"\b(?:Social\.(?:propose_|respond_|record_fact|request_record_fact|retract_fact_root|bind_origin|continue_as_heir)"
                    r"|Politics\.(?:declare_war|arrest_or_bail|file_warrant|issue_mandate|set_union_law|propose_treaty|break_treaty)"
                    r"|Narrative\.)|ConsentToken|\b0x[89A-Fa-f][0-9A-Fa-f]{3}\b",
                    code,
                ):
                    findings.append(("SAP038", lineno, 1, "SO6-gated Social/Politics/Narrative/ConsentToken or sealed op>=0x8000 forbidden inside --@job"))
                if re.search(r"\bStage\.(?:jobs|camera|render)\.", code):
                    findings.append(("SAP042", lineno, 1, "L4 --@job cannot read L5 Stage presentation state (G8)"))
            elif detected_mode == "stage":
                if re.search(r"\b(?:Struct\.table|Struct\.bind_world_table|Jobs\.dispatch|Jobs\.enqueue_s2|SimCmd32|Stage\.ui\.request_consent_dialog|Stage\.narrative\.request_line_skip)\b", code):
                    findings.append(("SAP041", lineno, 1, "L5 --@stage --@job cannot access L4 SoA/SimCmd32 or SO6 cues"))
                if re.search(r"\b(?:STG_LIGHT_UPDATE|light_update)\b", code) and not has_st8_guard:
                    findings.append(("SAP042", lineno, 1, "L5 STG_LIGHT_UPDATE emit requires ST8 strobe guard"))

        # The limit counts probe ops, each over 64 lanes. max_rays_per_chunk is the older spelling.
        m_probes = re.search(r"\b(max_(?:probe_ops|rays)_per_chunk)\s*=\s*(\d+)", code)
        if m_probes and int(m_probes.group(2)) > 64:
            findings.append(("SAP033", lineno, 1, f"{m_probes.group(1)}={m_probes.group(2)} exceeds the limit of 64 probe ops per chunk"))
        m_vregs = re.search(r"\bmax_vregs\s*=\s*(\d+)", code)
        if m_vregs and int(m_vregs.group(1)) > 32:
            findings.append(("SAP033", lineno, 1, f"max_vregs={m_vregs.group(1)} exceeds 32 vector register limit"))
        m_ugc_fuel = re.search(r"\bugc_chunk_fuel_cap\s*=\s*(\d+)", code)
        if m_ugc_fuel and int(m_ugc_fuel.group(1)) > 12288:
            findings.append(("SAP034", lineno, 1, f"UGC chunk fuel cap {m_ugc_fuel.group(1)} exceeds 12,288 DA isolated UGC sub-cap"))
        if re.search(r"\b(?:Define|Stage\.define)\.value_struct\b", code_text) and re.search(r'kind\s*=\s*"(?:string|table|function|LightHandle|DecalHandle|VfxHandle)"', code):
            findings.append(("SAP035", lineno, 1, "Invalid non-POD or L5 handle field in Define.value_struct / Stage.define.value_struct"))
        if re.search(r"\bHandle64\.(?:index|gen|kind)\s*\(\s*\w*(?:ref|struct|row)\w*\s*\)", code, re.I):
            findings.append(("SAP036", lineno, 1, "StructRef64 (LUTAG 9) cannot be passed to Handle64.index/gen/kind"))
        m_mc_cap = re.search(r"\bmax_cmds_per_chunk_mc\s*=\s*(\d+)", code)
        if m_mc_cap and int(m_mc_cap.group(1)) > 64:
            findings.append(("SAP040", lineno, 1, f"max_cmds_per_chunk_mc={m_mc_cap.group(1)} exceeds ML 64-cmd/chunk SimScratch cap"))

        m_da_cap = re.search(r"\bmax_cmds_per_chunk_da\s*=\s*(\d+)", code)
        if m_da_cap and int(m_da_cap.group(1)) > 128:
            findings.append(("SAP040", lineno, 1, f"max_cmds_per_chunk_da={m_da_cap.group(1)} exceeds 128-cmd/chunk cap"))

        if re.search(r"\b(?:wgsl_source|shader_src|pipeline_override)\s*=", code):
            findings.append(("SAP024", lineno, 1, "Runtime WGSL/override injection forbidden by closed-set Uber-PSO contract"))
        if detected_mode in ("sim", "stage", "test") and re.search(r"@(?:fragment|vertex|compute|workgroup_size)\b", code):
            findings.append(("SAP024", lineno, 1, "Inline WGSL shader entry point forbidden outside audited --@cook assets"))
        if detected_mode == "cook":
            if has_cook_custom_shader and has_untrusted_ugc and re.search(r"\bStage\.define\.(?:custom_shader|compute_kernel)\s*\(", code):
                findings.append(("SAP024", lineno, 1, "Stage.define.{custom_shader,compute_kernel} forbidden in untrusted .sapphireugc packages"))
            if re.search(r"\bStage\.define\.material\s*\(", code) and re.search(r"@(?:fragment|vertex|compute|workgroup_size)\b", code):
                findings.append(("SAP024", lineno, 1, "Raw WGSL entry point forbidden inside Stage.define.material"))
            if re.search(r"\b(?:workgroup_sram_bytes\s*=\s*(\d+))", code):
                if int(re.search(r"\bworkgroup_sram_bytes\s*=\s*(\d+)", code).group(1)) > 4096:
                    findings.append(("SAP064", lineno, 1, "workgroup_sram_bytes exceeds 4,096 B compute SRAM ceiling"))
            if re.search(r"\bssbo_bindings\s*=\s*(\d+)", code) and int(re.search(r"\bssbo_bindings\s*=\s*(\d+)", code).group(1)) > 4:
                findings.append(("SAP064", lineno, 1, "ssbo_bindings exceeds 4-SSBO compute binding cap"))
            if re.search(r"\bmax_octaves\s*=\s*(\d+)", code) and int(re.search(r"\bmax_octaves\s*=\s*(\d+)", code).group(1)) > 8:
                findings.append(("SAP064", lineno, 1, "max_octaves exceeds 8-octave terrain noise cap"))
            if re.search(r"\bmax_nodes\s*=\s*(\d+)", code) and int(re.search(r"\bmax_nodes\s*=\s*(\d+)", code).group(1)) > 64:
                findings.append(("SAP064", lineno, 1, "max_nodes exceeds 64-node cook graph cap"))
            if re.search(r"\bmax_wfc_tiles\s*=\s*(\d+)", code) and int(re.search(r"\bmax_wfc_tiles\s*=\s*(\d+)", code).group(1)) > 64:
                findings.append(("SAP064", lineno, 1, "max_wfc_tiles exceeds 64-tile u64 bitset WFC cap"))
            if re.search(r"\bmax_grammar_depth\s*=\s*(\d+)", code) and int(re.search(r"\bmax_grammar_depth\s*=\s*(\d+)", code).group(1)) > 12:
                findings.append(("SAP064", lineno, 1, "max_grammar_depth exceeds 12-level CGA grammar cap"))
        need, barrier, event_need, _ = _lint_index()
        for m_key in re.finditer(r"(?<![\w.:])(?:Stage\.events|Events(?:\.[A-Z]\w*)?)\.\w+", bare_lines[lineno - 1]) if grants else ():
            lacking = [g for g in event_need.get(m_key.group(), ()) if g not in grants]
            if lacking:
                findings.append(("SAP005", lineno, m_key.start() + 1, f"{m_key.group()} needs --@grants {', '.join(lacking)}"))
        for m_call in re.finditer(r"(?<![\w.:])((?:Stage\.\w+|[A-Z]\w*)\.\w+)\s*\(", bare_lines[lineno - 1]):
            called = m_call.group(1)
            if grants and called in need:
                lacking = [g for g in need[called] if g not in grants]
                if lacking:
                    findings.append(("SAP005", lineno, m_call.start() + 1, f"{called} needs --@grants {', '.join(lacking)}"))
            if in_rule and not rule_confirmed and called in barrier and not any(f[1] == lineno and f[0] in CONFIRMED_CODES for f in findings):
                findings.append(("SAP018", lineno, m_call.start() + 1, f"{called} needs confirmed_only = true on Rule.on/Rule.when"))
        opens = 0
        closes = 0
        for tok in LUAU_TOKEN.findall(bare_lines[lineno - 1]):
            is_expr = ifs.feed(tok)
            if tok in ("for", "while", "repeat"):
                block_stack.append("loop")
                ifs.push()
                opens += 1
                pending_do = tok != "repeat"
            elif tok == "do":
                if pending_do:
                    pending_do = False
                else:
                    block_stack.append("other")
                    ifs.push()
                    opens += 1
            elif tok == "function" or tok == "if" and not is_expr:
                block_stack.append("other")
                ifs.push()
                opens += 1
            elif tok in ("end", "until"):
                if block_stack:
                    block_stack.pop()
                ifs.pop()
                closes += 1
        block_depth = max(0, block_depth + opens - closes)
        if in_rule and block_depth <= rule_base_depth and closes > 0:
            in_rule = False
            rule_confirmed = False
            rule_called_solve_wfc = False
            rule_is_wfc_ready = False
            in_hot_hook = False
        if in_stage_hot_hook and block_depth <= stage_hot_base_depth and closes > 0:
            in_stage_hot_hook = False
            in_stage_tick_or_ui = False
        if job_depth > 0:
            if opened_job_this_line:
                job_depth = max(0, job_depth + max(0, opens - 1) - closes)
            else:
                job_depth = max(0, job_depth + opens - closes)

    # Multi-line Jobs.define / Stage.jobs.define options-table checks (SAP037, SAP040).
    job_after = {}
    stage_jobs = {m[3] for m in JOB_DEFINE.finditer(code_text) if m[1] != "Jobs"} - l4_job_names(source)
    for m_def in JOB_DEFINE.finditer(code_text):
        job_name = m_def.group(3)
        def_lineno = code_text.count("\n", 0, m_def.start()) + 1
        brace_start = m_def.end() - 1
        depth = 0
        brace_end = len(code_text)
        for idx in range(brace_start, len(code_text)):
            ch = code_text[idx]
            if ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
                if depth == 0:
                    brace_end = idx + 1
                    break
        opts_block = code_text[brace_start:brace_end]
        if "max_cmds_per_chunk_mc" not in opts_block or "max_cmds_per_chunk_da" not in opts_block:
            findings.append(("SAP040", def_lineno, 1, f"{job_name!r} define options must declare max_cmds_per_chunk_mc and max_cmds_per_chunk_da"))
        m_after = re.search(r"\bafter\s*=\s*\{([^}]*)\}", opts_block, re.S)
        after = re.findall(r"""["']([^"']+)["']""", m_after.group(1)) if m_after else []
        if m_def[1] != "Jobs":
            if m_after:
                findings.append(("SAP037", def_lineno, 1, f"Stage kernel {job_name!r} cannot have `after`"))
            continue
        job_after[job_name] = (def_lineno, after)
        if len(after) > _max_after():
            findings.append(("SAP037", def_lineno, 1, f"{job_name!r} has {len(after)} names in `after`; the limit is {_max_after()}"))
        for name in dict.fromkeys(after):
            if name in stage_jobs or (package_jobs is not None and name not in package_jobs):
                findings.append(("SAP037", def_lineno, 1, f"{name!r} in `after` of {job_name!r} is not an L4 kernel of the package"))

    # No executor has a shadow buffer, so either option would silently clamp. Report every literal setting at its own
    # line, in a table or a local, also with a bracket key, parentheses or a long string. A value that reaches the
    # table from a call or another name is left to Jobs.define and Define.soa_table.
    for found, option in ((SAP039_OVERFLOW.finditer(code_text), 'overflow = "fail_deterministic"'),
                          (SAP039_DOUBLE.finditer(code_text), "double_buffered = true")):
        for m_opt in found:
            if bare[m_opt.start()] == code_text[m_opt.start()]:  # not inside a string
                findings.append(("SAP039", code_text.count("\n", 0, m_opt.start()) + 1, 1, f'{option} is not available yet; use "clamp_canonical"'))

    for job_name, (def_lineno, after) in job_after.items():
        seen, todo = set(), list(after)
        while todo:
            name = todo.pop()
            if name not in seen:
                seen.add(name)
                todo.extend(job_after.get(name, (0, ()))[1])
        # Report once per cycle, at its first job in the file.
        if job_name in seen and job_name == next(n for n in job_after if n in seen and n in _reach(job_after, n) and job_name in _reach(job_after, n)):
            findings.append(("SAP037", def_lineno, 1, f"Cyclic Borrow DAG `after` dependency on job {job_name!r}"))

    # Multi-line --@cook v5.7 checks (SAP024, SAP060, SAP061, SAP064).
    if detected_mode == "cook":
        def _extract_brace_block(src, start_idx):
            depth = 0
            for idx in range(start_idx, len(src)):
                ch = src[idx]
                if ch == "{":
                    depth += 1
                elif ch == "}":
                    depth -= 1
                    if depth == 0:
                        return src[start_idx:idx + 1]
            return src[start_idx:]

        for m_sh in re.finditer(r'''\bStage\.define\.(custom_shader|compute_kernel)\s*\(\s*(?P<q>["'])([^"']+)(?P=q)\s*,\s*\{''', code_text):
            kind_name, asset_key = m_sh.group(1), m_sh.group(3)
            sh_lineno = code_text.count("\n", 0, m_sh.start()) + 1
            blk = _extract_brace_block(code_text, m_sh.end() - 1)
            m_tiers = re.search(r"\btiers\s*=\s*\{([^}]*)\}", blk, re.S)
            if (m_tiers and re.search(r'''(?P<tq>["'])(?:ML|MH)(?P=tq)''', m_tiers.group(1))) or re.search(r"\ballow_mobile\s*=\s*true\b", blk):
                findings.append(("SAP024", sh_lineno, 1, f"Stage.define.{kind_name}({asset_key!r}) forbids mobile tiers ML/MH (Desktop DL/DH only)"))
            if re.search(r'''\b(?:readback|sim_readback|copy_to_sim)\s*=\s*true\b|\bstorage_access\s*=\s*(?P<sq>["'])readback(?P=sq)''', blk):
                findings.append(("SAP060", sh_lineno, 1, f"Stage.define.{kind_name}({asset_key!r}) forbids GPU-to-Sim readback"))
            if not re.search(r"\bmobile_fallback\s*=", blk):
                findings.append(("SAP061", sh_lineno, 1, f"Stage.define.{kind_name}({asset_key!r}) must declare explicit mobile_fallback"))

        for m_quest in re.finditer(r"\bDefine\.quest\s*\(", code_text):
            # The innermost braces around a trigger name are its objective.
            opened, triggers = [], {}
            for m_tok in re.finditer(r"[{}()]|\b(?:on_action|on_choice|on_boss_defeat)\s*=", bare[m_quest.end():]):
                tok = m_tok.group()
                if tok == "{":
                    opened.append(m_tok.start())
                elif tok == "}" and opened:
                    opened.pop()
                elif tok == ")" and not opened:
                    break
                elif opened and tok not in "()}":
                    triggers.setdefault(opened[-1], []).append(tok.rstrip("= "))
            for start, names in triggers.items():
                if len(names) > 1:
                    findings.append(("SAP015", bare.count("\n", 0, m_quest.end() + start) + 1, 1,
                                     f"A quest objective has one trigger, not {' and '.join(names)}"))

        for m_cutin in re.finditer(r'''\bStage\.define\.cutin_preset\s*\(\s*(?P<q>["'])([^"']+)(?P=q)\s*,\s*\{''', code_text):
            cutin_key = m_cutin.group(2)
            ci_lineno = code_text.count("\n", 0, m_cutin.start()) + 1
            blk = _extract_brace_block(code_text, m_cutin.end() - 1)
            m_mf = re.search(r"\bmax_flashes\s*=\s*(\d+)", blk)
            if (m_mf and int(m_mf.group(1)) > 1) or re.search(r"\bstrobe_safe\s*=\s*false\b", blk):
                findings.append(("SAP069", ci_lineno, 1, f"Stage.define.cutin_preset({cutin_key!r}) exceeds 1 flash/s or sets strobe_safe=false"))
            m_ch = re.search(r"\bspatial_halo_px\s*=\s*(\d+)", blk)
            if m_ch and int(m_ch.group(1)) > 16:
                findings.append(("SAP069", ci_lineno, 1, f"Stage.define.cutin_preset({cutin_key!r}) spatial_halo_px={m_ch.group(1)} > 16 px"))

        for m_pg in re.finditer(r'''\b(Define\.(?:terrain_graph|erosion_pass|scatter_rule|wfc_ruleset|grammar_rule)|Stage\.define\.(?:material_graph|vfx_graph))\s*\(\s*(?P<q>["'])([^"']+)(?P=q)\s*,\s*\{''', code_text):
            fn_name, graph_key = m_pg.group(1), m_pg.group(3)
            pg_lineno = code_text.count("\n", 0, m_pg.start()) + 1
            blk = _extract_brace_block(code_text, m_pg.end() - 1)
            if fn_name.startswith("Define.") and re.search(r"\b(?:math\.random|os\.time|os\.clock)\s*\(", blk):
                findings.append(("SAP064", pg_lineno, 1, f"Nondeterministic RNG/clock forbidden inside {fn_name}({graph_key!r})"))
            for m_after in re.finditer(r"\b(?:after|inputs)\s*=\s*\{([^}]*)\}", blk, re.S):
                if re.search(rf'''(?P<aq>["']){re.escape(graph_key)}(?P=aq)''', m_after.group(1)):
                    findings.append(("SAP064", pg_lineno, 1, f"Self-cyclic dependency on {graph_key!r} inside {fn_name}"))
            for m_node in re.finditer(r'''\{\s*id\s*=\s*(?P<nq>["'])([^"']+)(?P=nq)''', blk, re.S):
                nid = m_node.group(2)
                nblk = _extract_brace_block(blk, m_node.start())
                for m_nin in re.finditer(r"\b(?:inputs|after)\s*=\s*\{([^}]*)\}", nblk, re.S):
                    if re.search(rf'''(?P<iq>["']){re.escape(nid)}(?P=iq)''', m_nin.group(1)):
                        findings.append(("SAP064", pg_lineno, 1, f"Self-cyclic node dependency on {nid!r} inside {fn_name}({graph_key!r})"))

    # SAP020: detect World.add_counter/set_counter/set_flag followed immediately by World.counter/World.flag on same key in same block.
    if detected_mode == "sim":
        written_counters = {}
        written_flags = {}
        for lineno, code in enumerate(code_lines, 1):
            if re.search(r"\b(?:Rule\.on|Rule\.when)\s*\(", code):
                written_counters.clear()
                written_flags.clear()
            for m in re.finditer(r'''World\.(?:add_counter|set_counter)\s*\(\s*["\']([^"\']+)["\']''', code):
                written_counters[m.group(1)] = lineno
            for m in re.finditer(r'''World\.counter\s*\(\s*["\']([^"\']+)["\']''', code):
                if m.group(1) in written_counters and written_counters[m.group(1)] < lineno:
                    findings.append(("SAP020", lineno, m.start() + 1,
                                     f'World.counter("{m.group(1)}") read after staged write in same hook'))
            for m in re.finditer(r'''World\.set_flag\s*\(\s*["\']([^"\']+)["\']''', code):
                written_flags[m.group(1)] = lineno
            for m in re.finditer(r'''World\.flag(?:_bool|_i32)?\s*\(\s*["\']([^"\']+)["\']''', code):
                if m.group(1) in written_flags and written_flags[m.group(1)] < lineno:
                    findings.append(("SAP020", lineno, m.start() + 1,
                                     f'World.flag("{m.group(1)}") read after staged write in same hook'))

    out = []
    for code, line, col, msg in findings:
        sev, summary, fix, hint, pack = SAP_DIAGNOSTICS[code]
        out.append(dict(
            code=code, severity=sev, file=str(filename), line=line, column=col,
            message=msg, summary=summary, fix_hint=fix, engine_hint=hint, see_pack=pack,
        ))
    return out


def format_sarif(findings, tool_version=API_VERSION):
    """Format lint_source findings as SARIF 2.1.0 JSON with AI-actionable fix hints."""
    rules = []
    seen = set()
    for code in sorted({f["code"] for f in findings} | set(SAP_DIAGNOSTICS)):
        if code in seen:
            continue
        seen.add(code)
        sev, summary, fix, hint, pack = SAP_DIAGNOSTICS[code]
        rules.append({
            "id": code,
            "shortDescription": {"text": summary},
            "help": {"text": f"{fix} [{hint}] See AI pack `{pack}`."},
            "defaultConfiguration": {"level": "error" if sev == "error" else "warning"},
        })
    results = []
    for f in findings:
        results.append({
            "ruleId": f["code"],
            "level": "error" if f["severity"] == "error" else "warning",
            "message": {"text": f"{f['message']} — Fix: {f['fix_hint']}"},
            "locations": [{
                "physicalLocation": {
                    "artifactLocation": {"uri": f["file"]},
                    "region": {"startLine": f["line"], "startColumn": f["column"]},
                }
            }],
            "properties": {"engine_hint": f["engine_hint"], "see_pack": f["see_pack"]},
        })
    return {
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {"driver": {"name": "sapphire-luau-api", "version": tool_version, "rules": rules}},
            "invocations": [{
                "executionSuccessful": True,
                "toolConfigurationNotifications": [{
                    "level": "note",
                    "associatedRule": {"id": code},
                    "message": {"text": f"{code} is checked by the compiler, not by this linter."},
                } for code in sorted(LINT_UNCHECKED)] + [{
                    "level": "note",
                    "associatedRule": {"id": code},
                    "message": {"text": f"{code}: {scope}."},
                } for code, scope in LINT_PARTIAL.items()],
            }],
            "results": results,
        }],
    }


def ai_packs(idl=None):
    """Build 18 AI context packs of at most 16 KiB (16,384 B) each.

    Every member name occurs in at least one pack. A section that shows only
    some signatures of a domain also names the members it leaves out.
    """
    data = load_idl() if idl is None else idl
    meta = data["meta"]
    by_dom = defaultdict(list)
    for m in data["members"]:
        by_dom[m["domain"]].append(m["signature"])

    full_pack = dict.fromkeys(("sapphire.world", "sapphire.nav", "sapphire.ai", "sapphire.mounts"), "v5-world-nav-creatures")

    def _section(dom, shown):
        """List some signatures of one domain and name every other member."""
        lines = [f"## {dom}", *(f"- `{s}`" for s in shown)]
        left = [m["name"] for m in data["members"] if m["domain"] == dom and m["signature"] not in set(shown)]
        if left:
            lines.append(f"- Not listed here (full list in pack `{full_pack[dom]}`)." if dom in full_pack
                         else "- Not listed here (see luau_api_idl.toml): " + ", ".join(sorted(left)))
        return "\n".join(lines)

    def _pack(name, title, sections):
        body = (f"# {name} — {title}\n\n"
                f"SapphireHostApi v{meta['api_version']} (v4/v5.0-{V5_MINORS[-2]}/G1 compatible, 0 any, 0 PodMap, <=16 KiB pack).\n\n"
                + "\n\n".join(sections).rstrip() + "\n").encode("utf-8")
        if len(body) > AI_PACK_CAP:
            raise ValueError(f"AI pack {name!r} is {len(body)} B > {AI_PACK_CAP} B (16 KiB cap)")
        return body

    # 1. v5-core: architecture, LUTAG 0..10 (+3 revived & +6 v5.8 Pillar-02 HandleKinds), 33 units, 92 enums, short --@grants
    tags_md = "\n".join(f"- LUTAG {t['tag']} `{t['const_name']}` (`{t['luau_type']}`): {t['layout']}" for t in data["handle_tags"])
    units_md = ", ".join(f"`{u['name']}`" for u in data.get("units", ())) + ", `ColorRgba32`"
    enums_md = "\n".join(f"- `{e['name']}`: " + "|".join(e["values"]) for e in data.get("enums", ()))
    core_pack = _pack("v5-core", "Core ABI, LUTAG 0..10, 33 Units, 92 Enums & Short --@grants", [
        f"## Canonical LUTAG 0..10 (+24 LW, +7 v5.6, +5 v5.7 & +6/+3r v5.8 P2 HandleKinds; LUTAG 5/8/9/10 rejected by Handle64.index/gen)\n{tags_md}",
        f"## Nominal Unit Brands (33 + ColorRgba32)\n{units_md}",
        f"## Closed Enums (92; neutral HID only)\n{enums_md}",
        "## Unified Short Grants\nUse `--@grants world, social, economy, politics, living, fields, physics, vehicles, flow, combat, nav, ai, mounts, craft, save, coop, liveops` (Sim) or `--@grants sim_read, render, light, post, material, mesh, decal, anim, camera, cinema, map, debug, studio, profiler, ui, audio, loc, a11y, vfx` (Stage); full `sapphire.*`/`Stage.*` names remain accepted.",
    ])

    # 2. v5-sim: core Sim gameplay domains (World covered in full inside v5-world-nav-creatures; Character, Combat, Query, Physics, Inventory, Coop)
    sim_sections = [
        "## 6-State Rule FSM & Rule.on\n`Rule.on(Events.<Domain>.<sig>, opts?, fn)` (atomic by default) or `Rule.when(sig):where():cooldown():priority():confirmed_only():atomic():run(fn)`.\n- Full `sapphire.world`, `sapphire.nav`, `sapphire.ai`, `sapphire.mounts`, `Fields.*` & `Living.*` live untruncated in `v5-world-nav-creatures`.",
    ]
    for dom in ("sapphire.world", "sapphire.physics", "sapphire.combat", "sapphire.query", "sapphire.inventory", "sapphire.coop"):
        sigs = [s for s in by_dom[dom] if not s.startswith(":")]
        sim_sections.append(_section(dom, sorted(sigs)[:24]))
    shown = sorted(m["signature"] for m in data["members"] if m["domain"] == "sapphire.flow"
                   and m["name"].startswith(("Rule.", ":", "Tx.", "Timer.", "Timeline.", "StateMachine.")))
    sim_sections.append("## sapphire.flow (`Struct`, `Jobs` and `KernelMath` are in `v5-jobs-structs`)\n" + "\n".join(f"- `{s}`" for s in shown))
    sim_pack = _pack("v5-sim", "Sim Gameplay: World, Character, Physics, Combat, Inventory & Coop", sim_sections)

    # 3. v5-stage: Full non-truncated Stage presentation IO (Camera, Input, Foley, Map, Events, SimRead + Stage events 0..16)
    stage_sections = [
        "## Stage Presentation IO (see `v5-ui-audio-a11y`, `v5-cinema-vfx-env`, `v5-studio-debug-coop` for specialized Stage packs)",
    ]
    for dom in ("Stage.camera", "Stage.input", "Stage.foley", "Stage.map", "Stage.events", "Stage.sim_read"):
        sigs = sorted(by_dom[dom])
        stage_sections.append(f"## {dom}\n" + "\n".join(f"- `{s}`" for s in sigs))
    stage_ev_0_16 = [
        f"- `{e['name']}` (b{e['subscription_bit']}): `{', '.join(e['payload_fields'])}`"
        for e in data.get("events", ())
        if e["mode"] == "stage" and e["subscription_bit"] <= 16
    ]
    stage_sections.append("## Stage Events (bits 0..=16)\n" + "\n".join(stage_ev_0_16))
    stage_pack = _pack("v5-stage", "Stage Presentation IO: Camera, Input, Foley, Map, Events & SimRead", stage_sections)

    # 4. v5-anim: Full Stage.anim AnimCore v2 + v5.8 Creature IK / Wings / Slime / RigOp16 / Audio-to-FACS surface
    anim_wbs = [
        f"- `{w['name']}` ({w['stride_bytes']}B,a{w['align_bytes']}): `{', '.join(w['fields'])}`"
        for w in data.get("wire_buffers", ())
        if w["name"] == "AnimCmd32"
    ]
    anim_sigs = sorted(by_dom["Stage.anim"])
    anim_pack = _pack("v5-anim", "Stage.anim AnimCore v2 & v5.8 Creature/Rig/FACS Surface", [
        "## Capabilities & v5.8 Upgrades (`LBF 254`)\nMotion Matching (`ExactResidual4b`), Bitset Chooser, Warping, Dead Blending, Montages, PBIK/Foot-Lock, 52-FACS + `set_audio_to_facs`, `PoseCadence` (`dynamic_action`/`rational`, `set_cadence_rational`), `set_rig_param` (`RigOp16`), `trigger_getup_match`, creature `set_creature_ik_target`/`set_wing_state`/`set_slime_impulse`, `FluidStrandHandle (141)` + `ClothPinHandle (142)` (`BitMask64<ClothPinSlot>`), `get_socket_pose_fast` (7-float), `anim_stats_fast`, `AnimCmd32` `pack_cmd`+`batch_submit`.\n"
        + "\n".join(anim_wbs),
        "## Stage.anim Signatures (all require `Stage.anim` grant)\n" + "\n".join(f"- `{s}`" for s in anim_sigs),
        "## Animation Events\n- Sim: `Events.Actor.anim_window` (bit 220)\n- Stage: `Stage.events.anim_notify` (bit 8), `Stage.events.cloth_response` (bit 12)",
    ])

    # 5. v5-render: RenderCore v2 base surface <= 16 KiB (v5.7 in v5-procgen-graphics, v5.8 in v5-cinema-vfx-env)
    render_sections = [
        "## Batch Formats & MaterialParam 0..27 (`+0` PSOs, `0` allocs, `ST8`-safe)\n"
        "- `RenderCmd16` (16 B): `[u16 wire_id, u16 sub_arg, u32 target_or_a0, f32 val0, f32 val1]` (`Stage.{render,post,mesh}.submit_batch` fc 84/91/93, `LBF 255`)\n"
        "- `MatParamCmd16` (16 B): `[u64 target_h64, u16 slot, u8 param_id<=27, u8 flags, f32/u32 val]` (`Stage.material.{pack_param_cmd,set_batch}`, `LBF 255`)\n"
        "- `LightCmd32` (32 B) (`Stage.light.submit_batch`, `LBF 255`) | `InstanceXform48` (48 B) | `DecalCmd48` (48 B)\n"
        "- `MaterialParam`: `BASE_COLOR_R..A=0..3, EMISSIVE_R..B=4..6, ALPHA_CUTOFF=7, METALLIC=8, ROUGHNESS=9, CLEARCOAT=13, ANISOTROPY=15, SSS_WRAP=18, CEL_STEP=19, RIM_INTENSITY=23, TRANSMISSION=24, CEL_RAMP_ROW=27`; `VEC_BASE_COLOR=0, VEC_EMISSIVE=1, VEC_SSS_OR_RIM_TINT=5`\n"
        "- Events: `Stage.events.frame_render(fn)` (bit 9), `Stage.events.when(Stage.events.display_changed, fn)` (bit 10)",
    ]
    for dom in ("Stage.render", "Stage.light", "Stage.post", "Stage.material", "Stage.mesh", "Stage.decal", "Stage.vfx", "Stage.cinema", "Stage.photo"):
        sigs = sorted(
            m["signature"] for m in data["members"]
            if m["domain"] == dom and m.get("since_version") not in ("5.7", "5.8", "5.9")
        )
        render_sections.append(f"## {dom}\n" + "\n".join(f"- `{s}`" for s in sigs))
    render_sections.append("- (v5.7 ProcGen lives in `v5-procgen-graphics`; v5.8 HeroLightRig16/Cinema/VFX/Splats/DRR live in `v5-cinema-vfx-env`)")
    render_pack = _pack("v5-render", "RenderCore v2 Stage Rendering: Render, Light, Post, Material, Mesh, Decal, VFX, Cinema & Photo", render_sections)

    # 6. v5-physics: Full v5.3 Physics, Character, Vehicles & Stage Physics Debug <= 16 KiB
    phys_wb_names = {
        "RayReq32", "RayHit32", "RayReq48", "RayHit48", "SweepReq48", "SweepHit48",
        "PhysCmd32", "BodyState48", "WheelContact32", "ContactEvent48", "EntityXform48", "PhysDebugCmd32",
    }
    v5_phys_sigs = sorted(m["signature"] for m in data["members"] if m["domain"] == "sapphire.physics" and m["name"].startswith("Physics.") and m.get("since_version") in ("5.1", "5.3"))
    v4_phys_names = sorted(m["name"].removeprefix("Physics.") for m in data["members"] if m["domain"] == "sapphire.physics" and m["name"].startswith("Physics.") and m.get("since_version") not in ("5.1", "5.3"))
    char_sigs = sorted(m["signature"] for m in data["members"] if m["domain"] == "sapphire.physics" and m["name"].startswith("Character."))
    v5_veh_sigs = sorted(m["signature"] for m in data["members"] if m["domain"] == "sapphire.vehicles" and (m.get("since_version") == "5.3" or m["name"] == "Vehicles.wheel_contacts"))
    v4_veh_names = sorted(m["name"].removeprefix("Vehicles.") for m in data["members"] if m["domain"] == "sapphire.vehicles" and m.get("since_version") != "5.3" and m["name"] != "Vehicles.wheel_contacts")
    stage_phys_sigs = sorted(
        m["signature"] for m in data["members"]
        if m["domain"] in ("Stage.debug", "Stage.anim", "Stage.sim_read") and m.get("since_version") == "5.3"
    )
    wb_lines = [
        f"- `{w['name']}` ({w['stride_bytes']}B,a{w['align_bytes']}): `{', '.join(w['fields'])}`"
        for w in data.get("wire_buffers", ())
        if w["name"] in phys_wb_names
    ]
    phys_events = [
        f"- `{e['domain_alias']}` (b{e['subscription_bit']}): `{', '.join(e['payload_fields'])}`"
        for e in data.get("events", ())
        if e.get("since_version") == "5.3"
    ]
    physics_pack = _pack("v5-physics", "Physics Excellence v5.3: Rigidbodies, Batching, Character, Vehicles & Debug", [
        "## Grants, CollisionLayer 0..15 & Fastcalls (`OBJECT_LAYER_BITS=64`)\n"
        "- Sim grants: `physics` (bit 3: `Physics.*`+`Character.*`), `vehicles` (bit 28), `fields` (bit 7) | Stage: `debug` (`Stage.IS_DEV`), `anim`, `sim_read`, `foley`\n"
        "- `CollisionLayer`: `0=WORLD_STATIC 1=TERRAIN 2=DYNAMIC_PROP 3=CHARACTER 4=PLAYER 5=VEHICLE 6=PROJECTILE 7=SENSOR 8=DEBRIS 9=RAGDOLL 10=WATER 11=MOVING_PLATFORM 12=DESTRUCTIBLE 13=GRAPPLE_ANCHOR 14=INTERACTABLE 15=CAMERA_BLOCK`; `CollisionLayer.mask(...) -> CollisionMask`.\n"
        "- Fastcalls: `pack_handle(3) pack_ray(5) unpack_ray_hit(9) raycast(39) raycast_batch(40) sweep_capsule(41) submit_batch(96) read_bodies_batch(97) read_contacts_batch(98) pack_cmd(99) raycast_fast(100) raycast_batch_ex(101) sweep_batch(102) wheel_contacts(103) ground_state_fast(104) move_batch(105) set_wheeled_controls(106) drivetrain_state(107)`.",
        "## Frozen Wire Buffers (`#[repr(C, align(16))]`, Canonical `f32`/`u64`, 0 FMA)\n" + "\n".join(wb_lines),
        "## Physics.* v5.1/v5.3 (`sapphire.physics`)\n"
        + "\n".join(f"- `{s}`" for s in v5_phys_sigs)
        + "\n- Legacy v4 compat ops: `" + ", ".join("Physics." + n for n in v4_phys_names) + "`",
        "## Character.* (`sapphire.physics`)\n" + "\n".join(f"- `{s}`" for s in char_sigs),
        "## Vehicles.* v5.3 (`sapphire.vehicles`)\n"
        + "\n".join(f"- `{s}`" for s in v5_veh_sigs)
        + "\n- Legacy v4 compat ops: `" + ", ".join("Vehicles." + n for n in v4_veh_names) + "`",
        "## Stage Physics / Response / Debug (v5.3)\n" + "\n".join(f"- `{s}`" for s in stage_phys_sigs),
        "## v5.3 Physics & Vehicle Events (+12 Sim, +2 Stage)\n" + "\n".join(phys_events),
        "## Diagnostics (`SAP025`–`SAP028`)\n"
        "- `SAP025`: Batch loop `Physics.{impulse,apply_force,set_velocity,raycast}`/`Character.move_wish` via `submit_batch`/`raycast_batch`/`move_batch`.\n"
        "- `SAP026`: Replace deprecated `Physics.create_joint` (`request_joint`+`joint_result`) & `Vehicles.platform_pose_f64` (`platform_pose_dvec3`).\n"
        "- `SAP027`: Use `CollisionLayer.mask(...)` instead of raw string masks.\n"
        "- `SAP028`: Keep Sim mutable state in `Save.state_v2(...)` and guard `Stage.debug.set_physics_overlay`/`draw_physics_body` with `Stage.IS_DEV`.",
    ])

    # 7. v5-ecs: Zero-alloc BatchView ECS, buffer batching, Nav/AI/Timer.define
    ecs_sections = [
        "## Zero-Alloc G3 Patterns\n- `Query.batch(spec)` / `Query.batch_view(origin, r, opts)` -> pinned `BatchView` with `.hp_buf`/`.poise_buf`/`.entity_buf`/`.pos_x_buf`/`.pos_y_buf`/`.pos_z_buf`/`.vel_buf`/`.flags_buf`.\n- `Physics.raycast_batch(req_buf, out_buf, n)`, `Physics.submit_batch(cmd_buf, n)` & `Nav.find_path_buf(from, to, out_buf, max)`.\n- `Timer.define(key, fn)` + `Timer.arm(key, target, ticks, payload)` (0 closure allocs, rollback-safe).",
    ]
    for dom in ("sapphire.entity", "sapphire.actor", "sapphire.nav", "sapphire.ai"):
        ecs_sections.append(_section(dom, sorted(by_dom[dom])[:20]))
    ecs_pack = _pack("v5-ecs", "Zero-Alloc BatchView ECS, Raycast Batch, Nav Buffers & Timers", ecs_sections)

    # 8. v5-cook-test: Cook schemas (incl. v5.5 living-world Define.* & Stage.define.*) & TestCtx
    cook_sigs = sorted(by_dom["sapphire.define"]) + sorted(by_dom["Stage.define"])
    test_sigs = sorted(by_dom["sapphire.test"])
    cook_pack = _pack("v5-cook-test", "Cook Definitions, Seal #4 Dials, Living-World Specs & TestCtx", [
        "## Cook (`--@cook`: `sapphire.define`, `Stage.define`)\n" + "\n".join(f"- `{s}`" for s in cook_sigs),
        "## Test (`--@test`: `sapphire.test`)\n" + "\n".join(f"- `{s}`" for s in test_sigs),
    ])

    # 9. v5-jobs-structs: Zero-GC Value Structs, SimKernelVM v1.1 & L4/L5 Parallel Jobs <= 16 KiB
    v54_cook = sorted(m["signature"] for m in data["members"] if m.get("since_version") == "5.4" and m["domain"] in ("sapphire.define", "Stage.define"))
    v54_struct = sorted(m["signature"] for m in data["members"] if m.get("since_version") in ("5.4", "5.5") and m["name"].startswith("Struct."))
    v54_jobs = sorted(m["signature"] for m in data["members"] if m.get("since_version") in ("5.4", "5.5") and m["name"].startswith("Jobs."))
    v54_kmath = sorted(m["signature"] for m in data["members"] if m.get("since_version") == "5.4" and m["name"].startswith("KernelMath."))
    v54_stage_jobs = sorted(m["signature"] for m in data["members"] if m.get("since_version") == "5.4" and m["name"].startswith("Stage.jobs."))
    v54_wbs = [
        f"- `{w['name']}` ({w['stride_bytes']}B,a{w['align_bytes']}): `{', '.join(w['fields'])}`"
        for w in data.get("wire_buffers", ())
        if w["name"] in ("SimCmd32", "StageCmd32", "SkernelHeader64")
    ]
    district_hint = (
        "- `Struct.bind_world_table` for `ws/citizens_hot` and `Jobs.dispatch_living_batch` need both "
        "`sapphire.flow` and `sapphire.social`. The native pilot binds the fixed job `living/district_morale_step`. "
        "It previews `LivingCmd32` hunger deltas. Only `Social.submit_batch` applies them. "
        "Use separate uniforms and output buffers. On `batch_overflow` the output is unchanged.\n"
    )
    jobs_structs_pack = _pack("v5-jobs-structs", "Zero-GC Value Structs, SimKernelVM v1.1 & L4/L5 Parallel Jobs (SC7-SC11)", [
        "## ABI, Domain Separation & Budgets (0 New Domain Bits, 0 Extra OS Threads)\n"
        "- Domains: L4 `Struct.*`/`Jobs.*`/`KernelMath.*` live in `sapphire.flow` (bit 27); L5 `Stage.jobs.*` lives in `Stage.render` (bit 7; keeps `stage_domain_count=24` avoiding `UgcHeader256` bit 56 collision!). UGC kernels ship in `.smod v2` with capability bit 2 (refused on App Store and Google Play); `.sapphireugc v2` is data only: the kind allowlist refuses `UgcHeader256` bits `57`, `60` and `61` on every channel. The `SAP-MOD06` forbidden masks are `0xC008_0500_0007_0000` on Desktop and engineering builds and `0xE008_0500_0007_0000` on App Store and Google Play.\n"
        "- Tags: `LUTAG 9 = StructRef64` (`[dom:1|table:15|schema:12|gen:12|row:24]`, 0-based, hook-scoped), `LUTAG 10 = KernelHandle64` (both rejected by `Handle64.index/gen`).\n"
        "- Fastcalls: `luauF_table[213]` (`Struct.bind_world_table`/`Jobs.dispatch_living_batch`), `[222]` (`Jobs.*`), `[223]` (`StructRef64` `dom==0`), `[255]` (`Stage.jobs.*` + `StructRef64` `dom==1`).\n"
        "- Fuel & RAM: L4 `ComputeJobFuel` `24k/64k` MC/DA (UGC `4k/12k`), opt-in Pool 5 Slice 26 `0 B` off / `+256/+2,048 KiB`; L5 `StageJobFuel` `16k/98k` MC/DA, opt-in `StageSoaArena` `0 B` off / `+128/+1,024 KiB`, `0.00 us` `FixedSim`, `+0` WebGPU PSOs.\n"
        "- Co-op & Overflow: Hot-Near `delta_stripe` (`<= 4,096 B`/tick) + distant `confirmed_only`; in-place `ReadWrite` defaults to `clamp_canonical` + `60`-tick quarantine.",
        "## Frozen Wire Structs (`#[repr(C)]`, Zero FMA, Canonical f32)\n" + "\n".join(v54_wbs)
        + "\n- `StageCmd32` closed 8-op allowlist: `1=STG_MESH_INSTANCE 2=STG_MESH_VIS_LOD 3=STG_VFX_SPAWN_PARTICLE 4=STG_VFX_PARAM_SET 5=STG_DECAL_SPAWN 6=STG_LIGHT_UPDATE(ST8!) 7=STG_MAT_PARAM(<=27) 8=STG_DEBUG_PRIM(IS_DEV)`.",
        "## Cook Schemas (`--@cook`)\n" + "\n".join(f"- `{s}`" for s in v54_cook),
        "## L4 Struct.* (`sapphire.flow`)\n" + "\n".join(f"- `{s}`" for s in v54_struct),
        "## L4 Jobs.* (`sapphire.flow`)\n" + district_hint + "\n".join(f"- `{s}`" for s in v54_jobs),
        "## L4 KernelMath.* (`sapphire.flow`, Zero-FMA + Philox4x32-10)\n" + "\n".join(f"- `{s}`" for s in v54_kmath)
        + "\n- Not available inside `--@job` (no kernel opcode with a usable result): "
        + ", ".join(f"`{m['name']}`" for m in data["members"] if m.get("available_in_jobs") is False),
        "## L5 Stage.jobs.* (`Stage.render` bit 7, Presentation-Only)\n" + "\n".join(f"- `{s}`" for s in v54_stage_jobs),
        "## Diagnostics (`SAP029`–`SAP042`)\n"
        "`SAP029` heap/closure in job · `SAP030` loop>64/fuel · `SAP031` non-det math · `SAP032` FFI/world mut · `SAP033` >32 vregs/1 table/64 probe ops · `SAP034` UGC sub-cap · `SAP035` non-POD struct · `SAP036` StructRef64 escape · `SAP037` Borrow DAG cycle · `SAP038` SO6 in job (RO LW reads allowed) · `SAP039` delta_stripe > 4 KiB; fail_deterministic and double_buffered not available yet · `SAP040` ML 64-cmd cap · `SAP041` L5->L4 leak · `SAP042` L4->L5/ST8.",
    ])

    # 10. v5-living-world (NEW 11th AI pack): Society, Routines, Biosphere, Fields, Narrative, Quest, Codex, Stage LW <= 16 KiB
    lw_wb_names = {"CitizenState48", "SocialEdge32", "ScheduleSlot32", "HabitatRow32", "FieldSample32", "LivingCmd32"}
    lw_wbs = [
        f"- `{w['name']}` ({w['stride_bytes']}B,a{w['align_bytes']}): `{', '.join(w['fields'])}`"
        for w in data.get("wire_buffers", ())
        if w["name"] in lw_wb_names
    ]
    lw_sections = [
        "## Living-World Architecture (v5.5, +0 Domain Bits, +0 LUTAGs, 0 Heap Allocs)\n"
        "- Fastcalls: `LBF 201` (`World.calendar_fast`/`weather_fast`), `202` (`Social.read_citizens_batch`), `203` (`Social.read_edges_batch`/`dyadic_axes_fast`), `204` (`Social.submit_batch`/`pack_cmd`), `209` (`Living.read_schedules_batch`/`read_habitats_batch`/`citizen_activity_fast`), `210` (`Living.submit_batch`), `211` (`Fields.sample_batch`/`inject_batch`), `212` (`Query.batch_citizens_in_district`), `213` (`Struct.bind_world_table`/`Jobs.dispatch_living_batch`), `236` (`Stage.sim_read.*_fast/*_buf`), `237` (`Stage.map.submit_pins_batch`/`Stage.debug.draw_living_batch`).\n"
        "- SO6 Security: `LivingCmd32.op >= 0x8000` is unconditionally rejected at verifier & host drain; `Social.request_record_fact` & `Quest.spawn_emergent` use S3-safe keyed result events (`Events.Social.fact_result` bit 72, `Events.Quest.emergent_result` bit 149).\n"
        "- `PredOp8 v2.2` (24 ops `0x00..=0x17`): `0x04 LOAD_DOMAIN_I32` (8 banks), `0x05 LOAD_DIST_SQ_Q8`, `0x0F BDD_SELECT`, `0x10 MASK_EMIT`; `DisclosureMapV2` constant-time 4-slot stash.",
        "## Frozen Living-World Wire Buffers (`#[repr(C, align(16))]`, LE, 0 FMA)\n" + district_hint + "\n".join(lw_wbs),
    ]
    for dom, lim in (
        ("sapphire.social", 18),
        ("sapphire.living", 34),
        ("sapphire.fields", 24),
        ("sapphire.narrative", 10),
        ("sapphire.quest", 10),
        ("sapphire.codex", 8),
        ("Stage.narrative", 10),
        ("Stage.sim_read", 16),
    ):
        v55_first = sorted(m["signature"] for m in data["members"] if m["domain"] == dom and m.get("since_version") in ("5.5", "5.8"))
        rest = sorted(m["signature"] for m in data["members"] if m["domain"] == dom and m.get("since_version") not in ("5.5", "5.8"))
        picked = v55_first + rest[:max(0, lim - len(v55_first))]
        lw_sections.append(_section(dom, picked))
    lw_events = [
        f"- `{e['domain_alias']}` (b{e['subscription_bit']})"
        for e in data.get("events", ())
        if e.get("since_version") == "5.5" and e["producer"] in ("sapphire.world", "sapphire.social", "sapphire.living", "sapphire.quest", "Stage.sim_read")
    ]
    lw_sections.append("## v5.5 Living-World Events\n" + " · ".join(lw_events))
    living_world_pack = _pack("v5-living-world", "Living-World v5.5: Social, Routines, Biosphere, Fields, Narrative, Quest & Codex", lw_sections)

    # 11. v5-polity-economy (NEW 12th AI pack): Politics, Economy, Craft, Save, Rng, Events, Progression, Stealth, Arcane, Mounts, UGC <= 16 KiB
    pe_wb_names = {"MarketRow32", "TradeOrder32", "PolityState48", "MapPinCmd32"}
    pe_wbs = [
        f"- `{w['name']}` ({w['stride_bytes']}B,a{w['align_bytes']}): `{', '.join(w['fields'])}`"
        for w in data.get("wire_buffers", ())
        if w["name"] in pe_wb_names
    ]
    pe_sections = [
        "## Polity, Deontic Law & Q16 Economy ABI (v5.5)\n"
        "- Fastcalls: `LBF 205` (`Economy.read_markets_batch`/`market_quote_fast`), `206` (`Economy.submit_orders_batch`/`pack_trade_order`), `207` (`Politics.read_polities_batch`/`jurisdiction_at_fast`/`filter_top_k`), `208` (`Politics.submit_batch`/`submit_gov_hook_result`).\n"
        "- `GP1` Deontic & Constitutional: `Politics.eval_deontic_law`, `Politics.submit_gov_hook_result`, `Politics.propose_treaty`/`break_treaty` (`confirmed_only`), `Politics.set_union_law` (`seal_1_consent`+`seal_3_authority`+barrier).\n"
        "- `OB4` Q16 Settlement: exact integer `CurrencyQ16` double-entry ledgers (`K11_sat` `SIGN_47` clearing, 0 drift).",
        "## Frozen Polity & Economy Wire Buffers (`#[repr(C, align(16))]`)\n" + "\n".join(pe_wbs),
    ]
    for dom, lim in (
        ("sapphire.politics", 16),
        ("sapphire.economy", 14),
        ("sapphire.craft", 8),
        ("sapphire.save", 24),
        ("sapphire.rng", 8),
        ("sapphire.events", 8),
        ("sapphire.progression", 10),
        ("sapphire.stealth", 8),
        ("sapphire.arcane", 8),
        ("sapphire.mounts", 8),
        ("sapphire.ugc", 16),
    ):
        v55_first = sorted(m["signature"] for m in data["members"] if m["domain"] == dom and m.get("since_version") == "5.5")
        rest = sorted(m["signature"] for m in data["members"] if m["domain"] == dom and m.get("since_version") != "5.5")
        picked = v55_first + rest[:max(0, lim - len(v55_first))]
        pe_sections.append(_section(dom, picked))
    pe_events = [
        f"- `{e['domain_alias']}` (b{e['subscription_bit']})"
        for e in data.get("events", ())
        if e.get("since_version") == "5.5" and e["producer"] in ("sapphire.politics", "sapphire.economy")
    ]
    pe_sections.append("## v5.5 Polity & Economy Events\n" + " · ".join(pe_events))
    polity_economy_pack = _pack("v5-polity-economy", "Polity, Deontic Law, Q16 Economy, Craft, Save, Progression & Sandbox Domains", pe_sections)

    # 12. v5-ui-audio-a11y (NEW 13th AI pack): Full Stage.ui, Stage.audio, Stage.foley, Stage.loc, Stage.a11y <= 16 KiB
    ux_wb_names = {"UiPatchCmd32", "UiSpringCmd32", "AudioCmd32", "AudioRtpcCmd16", "LocFormatReq32", "A11yNodeCmd32", "SdhCueCmd32"}
    ux_wbs = [
        f"- `{w['name']}` ({w['stride_bytes']}B,a{w['align_bytes']}): `{', '.join(w['fields'])}`"
        for w in data.get("wire_buffers", ())
        if w["name"] in ux_wb_names
    ]
    ux_a11y_sigs = sorted(m["signature"] for m in data["members"] if m["name"].startswith("Stage.a11y."))
    ux_cook_sigs = sorted(m["signature"] for m in data["members"] if m["domain"] == "Stage.define" and m.get("since_version") == "5.6" and m["name"] != "Stage.define.studio_panel")
    ux_events = [
        f"- `{e['name']}` (b{e['subscription_bit']}): `{', '.join(e['payload_fields'])}`"
        for e in data.get("events", ())
        if e["mode"] == "stage" and 17 <= e["subscription_bit"] <= 21
    ]
    ui_audio_a11y_pack = _pack("v5-ui-audio-a11y", "Pillar 05 v5.6 UX, Motion UI, Interactive Audio, Foley, Loc & A11y", [
        "## Fastcalls & Safety (`+0` Domain Bits, LBF `238..=243`)\n"
        "- `Stage.a11y.*` runs on `Stage.platform` (bit 17; short grant `a11y`). `Stage.a11y.speak_menu` uses pause-immune offline Formant TTS.\n"
        "- `LBF 238` (`Stage.ui.{pack,submit}_{patch,spring}_batch`), `239` (`Stage.ui.*_fast`), `240` (`Stage.audio`/`Stage.foley` batch), `241` (`Stage.audio.*_fast`/portal), `242` (`Stage.loc.*`), `243` (`Stage.a11y.*`).\n"
        "- `SAP051` unbatched Stage loops · `SAP052` allocating Stage getters in hot hooks · `SAP053` hardcoded UI strings / `bit32` on `accessibility_flags` · `SAP054` `0x8000` ST8/SO6 bypass or `LocId=0` · `SAP058` deprecated aliases/non-local haptics.",
        "## Frozen Wire Buffers (`#[repr(C, align(16))]`, 0 FMA)\n" + "\n".join(ux_wbs),
        "## Stage.ui\n" + "\n".join(f"- `{s}`" for s in sorted(by_dom["Stage.ui"])),
        "## Stage.audio\n" + "\n".join(f"- `{s}`" for s in sorted(by_dom["Stage.audio"])),
        "## Stage.foley\n" + "\n".join(f"- `{s}`" for s in sorted(by_dom["Stage.foley"])),
        "## Stage.loc\n" + "\n".join(f"- `{s}`" for s in sorted(by_dom["Stage.loc"])),
        "## Stage.a11y (`Stage.platform` bit 17)\n" + "\n".join(f"- `{s}`" for s in ux_a11y_sigs),
        "## Cook Builders (`Stage.define`, v5.6)\n" + "\n".join(f"- `{s}`" for s in ux_cook_sigs),
        "## Stage Events (bits 17..=21)\n" + "\n".join(ux_events),
    ])

    # 13. v5-studio-debug-coop (NEW 14th AI pack): Stage.studio, Stage.debug, Stage.profiler, Stage.platform, Coop, Save, Ugc, LiveOps <= 16 KiB
    sd_wb_names = {"DebugTraceCmd32", "StudioPatchCmd32", "CoopPeerRow32"}
    sd_wbs = [
        f"- `{w['name']}` ({w['stride_bytes']}B,a{w['align_bytes']}): `{', '.join(w['fields'])}`"
        for w in data.get("wire_buffers", ())
        if w["name"] in sd_wb_names
    ]
    sd_studio_sigs = sorted(m["signature"] for m in data["members"] if m["name"].startswith("Stage.studio."))
    sd_debug_sigs = sorted(m["signature"] for m in data["members"] if m["name"].startswith("Stage.debug."))
    sd_platform_sigs = sorted(m["signature"] for m in data["members"] if m["name"].startswith("Stage.platform."))
    sd_liveops_sigs = sorted(m["signature"] for m in data["members"] if m["name"].startswith("LiveOps."))
    sd_coop_sigs = sorted(m["signature"] for m in data["members"] if m["name"].startswith("Coop."))
    sd_save_sigs = sorted(m["signature"] for m in data["members"] if m["name"].startswith("Save."))
    sd_ugc_sigs = sorted(m["signature"] for m in data["members"] if m["name"].startswith("Ugc."))
    sd_events = [
        f"- `{e['domain_alias']}` (b{e['subscription_bit']})"
        for e in data.get("events", ())
        if e.get("since_version") == "5.6" and (e["mode"] == "sim" or e["subscription_bit"] >= 22)
    ]
    studio_debug_coop_pack = _pack("v5-studio-debug-coop", "Pillar 05 v5.6 Studio, Causal Debug/AI-CCS, Profiler, Co-op, Save & LiveOps", [
        "## Fastcalls, Dev-Strip & Determinism (`+0` Domain Bits, LBF `214..=216` & `244..=247`)\n"
        "- `Stage.studio.*` runs on `Stage.debug` (bit 8, `mode=\"dev\"`, `Stage.IS_DEV`, `0 B` shipping). `LiveOps.*` runs on `sapphire.save` (bit 13) / `sapphire.ugc` (bit 30).\n"
        "- `LBF 214` (`Coop.*_fast`/peers), `215` (`Save.*_fast`), `216` (`LiveOps.*`), `244` (`Stage.debug.*`), `245` (`Stage.profiler.*`), `246` (`Stage.studio.*`), `247` (`Stage.sim_read`/`Stage.platform` local telemetry).\n"
        "- `SAP055` unguarded `Stage.studio`/`Stage.debug` causal/MCP or unclosed `begin_tx` · `SAP056` barrier-protected `Save`/`Coop`/`Ugc` without `confirmed_only` · `SAP057` L5 telemetry in `--@sim` or `os.time`/`os.clock` in `Define.liveops_schedule`.",
        "## Frozen Wire Buffers (`#[repr(C, align(16))]`, 0 FMA)\n" + "\n".join(sd_wbs),
        "## Stage.studio (`Stage.debug` bit 8, `IS_DEV`)\n" + "\n".join(f"- `{s}`" for s in sd_studio_sigs),
        "## Stage.debug (`IS_DEV`)\n" + "\n".join(f"- `{s}`" for s in sd_debug_sigs),
        "## Stage.profiler (`IS_DEV`)\n" + "\n".join(f"- `{s}`" for s in sorted(by_dom["Stage.profiler"])),
        "## Stage.platform\n" + "\n".join(f"- `{s}`" for s in sd_platform_sigs),
        "## Coop (`sapphire.coop`) & LiveOps (`sapphire.save`/`sapphire.ugc`)\n"
        + "\n".join(f"- `{s}`" for s in sd_coop_sigs + sd_liveops_sigs),
        "## Save (`sapphire.save`) & Ugc (`sapphire.ugc`)\n"
        + "\n".join(f"- `{s}`" for s in sd_save_sigs + sd_ugc_sigs),
        "## v5.6 Sim & Stage Events\n" + " · ".join(sd_events),
    ])

    # 14. v5-procgen-graphics (NEW 15th AI pack): Full v5.7 Procedural Graphics, Q16 Noise, WFC, Cook Graphs & Desktop WGSL Compute <= 16 KiB
    pg_wb_names = {"DynMeshUploadCmd32", "DynTexUploadCmd32", "CustomDispatchCmd32", "NoiseTileReq32", "WfcCellOut16"}
    pg_wbs = [
        f"- `{w['name']}` ({w['stride_bytes']}B,a{w['align_bytes']}): `{', '.join(w['fields'])}`"
        for w in data.get("wire_buffers", ())
        if w["name"] in pg_wb_names
    ]
    pg_noise = sorted(m["signature"] for m in data["members"] if m.get("since_version") == "5.7" and m["name"].startswith("KernelMath.noise_"))
    pg_sim = sorted(m["signature"] for m in data["members"] if m.get("since_version") == "5.7" and m["domain"] in ("sapphire.craft", "sapphire.politics", "sapphire.world"))
    pg_cook = sorted(m["signature"] for m in data["members"] if m.get("since_version") == "5.7" and m["domain"] in ("sapphire.define", "Stage.define"))
    pg_stage = sorted(m["signature"] for m in data["members"] if m.get("since_version") == "5.7" and m["domain"].startswith("Stage.") and m["domain"] != "Stage.define")
    pg_events = [
        f"- `{e['domain_alias']}` (b{e['subscription_bit']}): `{', '.join(e['payload_fields'])}`"
        for e in data.get("events", ())
        if e.get("since_version") == "5.7"
    ]
    procgen_graphics_pack = _pack("v5-procgen-graphics", "Procedural Graphics & Luau PCG v5.7: Dynamic Mesh/Tex, Q16 Noise, WFC, Cook Graphs & Desktop Compute", [
        "## Budgets, Tier Caps & Fastcall LBF Map (`+0` Domain Bits, `+0` LUTAGs, `+0` ML/MH PSOs)\n"
        "- `DynamicMeshPool` (`DynamicMeshHandle=150`): `0 B` off / `256 KiB` ML / `512 KiB` MH / `2 MiB` DL / `4 MiB` DH (`G2 @0` `CoreVertexMl16`, `+0` PSOs).\n"
        "- `DynamicTexPool` (`DynamicTexHandle=151`): `0 B` off / `1 MiB` ML (`4x256^2`) / `4 MiB` MH / `8 MiB` DL / `16 MiB` DH (`256 B` staging, `+0` PSOs).\n"
        "- `CustomWgslComputeSlots` (`CustomPassHandle=152`, `ComputeKernelHandle=153`): `0` ML / `0` MH (`1` ML/MH compute `L6_SKINNING` locked), `4` DL / `8` DH inside `90/100` ceilings (`0` runtime compiles, mandatory `mobile_fallback`, banned in `.sapphireugc`).\n"
        "- `WfcOffStepScratch` (`WfcSessionHandle=154`): `<= 16 KiB` transient off-step (`0 B` Pool 5, `commit_tick = request_tick + K_lead`).\n"
        "- Physical LBF slots (`133..=199` untouched): `217` (`KernelMath.noise_*` scalar), `218` (`noise_{curl3,fill_tile}_buf`), `219` (`Craft.{solve_wfc,wfc_result_buf,wfc_status_fast}`, `World.pcg_seed_fast`), `248` (`Stage.mesh.*` dyn mesh), `249` (`Stage.mesh.pack_vertex_ml16`), `250` (`Stage.render.*` dyn tex), `251` (`Stage.render.{dispatch_compute,submit_custom_pass,procgen_gpu_stats_fast}`), `252` (`Stage.material.*_texture_override`), `253` (`Stage.sim_read.wfc_result_buf`).",
        "## Frozen Wire Buffers (`#[repr(C, align(16))]`, `CoreVertexMl16` 16 B, 0 FMA)\n"
        "- `CoreVertexMl16` (16B): `0..2:px_q16:i16, 2..4:py_q16:i16, 4..6:pz_q16:i16, 6..8:oct_nrm16:u16, 8..12:uv_unorm16x2:u32, 12..16:rgba8:u32`\n"
        + "\n".join(pg_wbs),
        "## Pure Integer/Q16.16 Noise (`KernelMath.noise_*`, Cross-Mode Sim/Stage/Cook/Test)\n" + "\n".join(f"- `{s}`" for s in pg_noise),
        "## Sim PCG (`Craft`, `Politics`, `World`)\n" + "\n".join(f"- `{s}`" for s in pg_sim),
        "## Cook Builders (`--@cook`: `Define.*`, `Stage.define.*`)\n" + "\n".join(f"- `{s}`" for s in pg_cook),
        "## Stage Dynamic Mesh, Texture, Compute & WFC Projection (`--@stage`)\n" + "\n".join(f"- `{s}`" for s in pg_stage),
        "## v5.7 Events & SARIF (`SAP024`, `SAP059`–`SAP064`)\n"
        + "\n".join(pg_events)
        + "\n- `SAP024` closed-set PSO & audited cook shader gate · `SAP059` dyn mesh/tex leak & pool cap · `SAP060` 0 GPU->Sim readback / L5->L4 isolation · `SAP061` tier & mobile_fallback guard · `SAP062` WFC seed/commit/settlement barrier · `SAP063` G2 noise float/2D loop batch · `SAP064` cook graph cycle & resource cap.",
    ])

    # 15. v5-diagnostics (SAP001-SAP042) & 16. v5-diagnostics-ext (SAP043-SAP072)
    diag_base = [f"- **{code}** (`{sev}`): {summary} Fix: {fix}"
                 for code, (sev, summary, fix, _hint, _p) in sorted(SAP_DIAGNOSTICS.items())
                 if int(code[3:]) <= 42]
    diag_ext = [f"- **{code}** (`{sev}`): {summary} Fix: {fix}"
                for code, (sev, summary, fix, _hint, _p) in sorted(SAP_DIAGNOSTICS.items())
                if int(code[3:]) >= 43]
    diag_pack = _pack("v5-diagnostics", "SARIF SAP001-SAP042 Diagnostics & Engine Hints (part 1/2)", [
        "## Diagnostic Reference (`SAP001`–`SAP042`; see `v5-diagnostics-ext` for `SAP043`–`SAP072`)\n" + "\n".join(diag_base),
    ])
    diag_ext_pack = _pack("v5-diagnostics-ext", "SARIF SAP043-SAP072 Diagnostics & Pillar-02 Rules (part 2/2)", [
        "## Diagnostic Reference (`SAP043`–`SAP072`)\n" + "\n".join(diag_ext),
    ])

    # 17. v5-world-nav-creatures: Complete untruncated World, Nav, Ai, Mounts + v5.8 Fields/Living + Wire Buffers + LBF 224..228 <= 16 KiB
    p2_sim_wb_names = {
        "NavPathReq32", "NavPathPt16", "EqsReq32", "EqsScorePt16", "SensoryReport32",
        "SwarmState32", "SwarmCmd32", "WaterWindSample32", "SpellImpulseCmd64",
    }
    p2_sim_wbs = [
        f"- `{w['name']}` ({w['stride_bytes']}B,a{w['align_bytes']}): `{', '.join(w['fields'])}`"
        for w in data.get("wire_buffers", ())
        if w["name"] in p2_sim_wb_names
    ]
    p2_sim_events = [
        f"- `{e['domain_alias']}` (b{e['subscription_bit']}): `{', '.join(e['payload_fields'])}`"
        for e in data.get("events", ())
        if e["mode"] == "sim" and e.get("since_version") == "5.8"
    ]
    p2_sim_sections = [
        "## Pillar-02 Sim Fastcalls & Safety (`+0` Domain Bits, `LBF 224..=228`, `0` Dropped Members)\n"
        "- `LBF 224` (`World.{sample_water_fast,sample_water_batch,sample_wind_fast,sample_wind_batch,sample_biome_shelter_fast,interior_at_fast}`), `225` (`Nav.{find_path_buf,reachable,reachable_ex,distance_ex,pack_path_req,find_paths_batch,sample_flow_batch,tile_stats_fast}`), `226` (`Ai.{eqs_query_buf,eqs_query_batch,perception_batch,query_smart_objects_buf,statetree_state_fast,light_gem_fast}`), `227` (`Mounts.{read_swarms_batch,pack_swarm_cmd,submit_swarm_cmds_batch,flight_state_fast,mount_state_fast,anatomy_zone_fast}`), `228` (`Fields.{pack_spell_impulse,submit_spell_impulses_batch,carve_sdf_batch}`).\n"
        "- `SAP065` loop batching · `SAP067` `WaterSurfaceState` / `SwarmHandle` · `SAP068` handle leases · `SAP070` `confirmed_only` weather/lightning/carve & `346`/`16` ML caps · `SAP071` `SwarmCmd32 0x8000` & `<=300` ML boids.",
        "## Frozen Wire Buffers (`#[repr(C, align(16))]`, 0 FMA)\n" + "\n".join(p2_sim_wbs),
        "## sapphire.world (ALL)\n" + "\n".join(f"- `{s}`" for s in sorted(by_dom["sapphire.world"])),
        "## sapphire.nav (ALL)\n" + "\n".join(f"- `{s}`" for s in sorted(by_dom["sapphire.nav"])),
        "## sapphire.ai (ALL)\n" + "\n".join(f"- `{s}`" for s in sorted(by_dom["sapphire.ai"])),
        "## sapphire.mounts (ALL)\n" + "\n".join(f"- `{s}`" for s in sorted(by_dom["sapphire.mounts"])),
        "## sapphire.fields & sapphire.living (v5.8; full domains in v5-living-world)\n"
        + "\n".join(f"- `{s}`" for s in sorted(m["signature"] for m in data["members"] if m["domain"] in ("sapphire.fields", "sapphire.living") and m.get("since_version") == "5.8")),
        "## v5.8 Sim Events (bits 57..=59, 170..=173)\n" + "\n".join(p2_sim_events),
    ]
    world_nav_creatures_pack = _pack("v5-world-nav-creatures", "Pillar-02 v5.8 World, NavMesh, EQS/5-Senses AI, Mounts, Swarms & Impulses", p2_sim_sections)

    # 18. v5-cinema-vfx-env: Complete v5.8 Stage.cinema, Stage.vfx, Stage.decal, HeroLightRig16, Splats, SwarmInst, DRR/Waterline, LBF 254/255 <= 16 KiB
    p2_stage_wb_names = {
        "HeroLightRig16", "VfxSpawnCmd32", "CrowdInstance32",
        "SwarmInstanceData32", "InteractSplat32", "CinemaTrackCmd32",
    }
    p2_stage_wbs = [
        f"- `{w['name']}` ({w['stride_bytes']}B,a{w['align_bytes']}): `{', '.join(w['fields'])}`"
        for w in data.get("wire_buffers", ())
        if w["name"] in p2_stage_wb_names
    ]
    p2_stage_events = [
        f"- `{e['name']}` (b{e['subscription_bit']}): `{', '.join(e['payload_fields'])}`"
        for e in data.get("events", ())
        if e["mode"] == "stage" and e["subscription_bit"] >= 26
    ]
    p2_stage_v58_sigs = []
    for dom in ("Stage.render", "Stage.light", "Stage.post", "Stage.material", "Stage.mesh", "Stage.sim_read"):
        dom_sigs = sorted(m["signature"] for m in data["members"] if m["domain"] == dom and m.get("since_version") == "5.8")
        if dom_sigs:
            p2_stage_v58_sigs.append(f"## {dom} (v5.8)\n" + "\n".join(f"- `{s}`" for s in dom_sigs))
    cinema_vfx_env_pack = _pack("v5-cinema-vfx-env", "Pillar-02 v5.8 Cinema, Hero Rigs, VFX Ribbons, Decals, Crowds, Splats & DRR", [
        "## Pillar-02 Stage Fastcalls & Safety (`LBF 236, 254, 255`, `+0` Domain Bits, `0` Dropped Members)\n"
        "- `LBF 254` (`Stage.anim.{pack_cmd,batch_submit,set_facial_weights_buf,get_socket_pose_fast,anim_stats_fast}`, `Stage.vfx.{pack_cmd,spawn_batch,set_ribbon_points_buf,vfx_stats_fast}`, `Stage.cinema.{seek_rational_i64,submit_track_batch,shot_info_fast}`, `Stage.render.{caps_fast,pack_interact_splat,submit_interact_splats_batch}`).\n"
        "- `LBF 255` (`Stage.light.{pack_hero_rig,submit_hero_rigs_batch,submit_batch,cluster_stats_fast}`, `Stage.post.{submit_batch,strobe_budget_fast,drr_stats_fast}`, `Stage.material.{pack_param_cmd,set_batch}`, `Stage.mesh.{submit_instances_buf,submit_batch,set_impostor_crowd_buf,pack_crowd_instance,submit_swarm_buf}`, `Stage.decal.{spawn_batch,stats_fast}`).\n"
        "- `SAP066` zero-alloc hot getters (`strobe_budget_fast`, `cluster_stats_fast`, `caps_fast`, `drr_stats_fast`) · `SAP067` `aerial_perspective_m` · `SAP069` ST8 cut-in ratchet & `<=16 px` halo · `SAP070` `<=64` ML decals.",
        "## Frozen Wire Buffers (`#[repr(C, align(16))]`, 0 FMA)\n" + "\n".join(p2_stage_wbs),
        "## Stage.cinema (ALL)\n" + "\n".join(f"- `{s}`" for s in sorted(by_dom["Stage.cinema"])),
        "## Stage.vfx (ALL)\n" + "\n".join(f"- `{s}`" for s in sorted(by_dom["Stage.vfx"])),
        "## Stage.decal (ALL)\n" + "\n".join(f"- `{s}`" for s in sorted(by_dom["Stage.decal"])),
        *p2_stage_v58_sigs,
        "## v5.8 Stage Events (bits 26..=28; 29..=31 free)\n" + "\n".join(p2_stage_events),
    ])

    return {
        "v5-core": core_pack,
        "v5-sim": sim_pack,
        "v5-stage": stage_pack,
        "v5-anim": anim_pack,
        "v5-render": render_pack,
        "v5-physics": physics_pack,
        "v5-jobs-structs": jobs_structs_pack,
        "v5-ecs": ecs_pack,
        "v5-cook-test": cook_pack,
        "v5-living-world": living_world_pack,
        "v5-polity-economy": polity_economy_pack,
        "v5-ui-audio-a11y": ui_audio_a11y_pack,
        "v5-studio-debug-coop": studio_debug_coop_pack,
        "v5-procgen-graphics": procgen_graphics_pack,
        "v5-diagnostics": diag_pack,
        "v5-diagnostics-ext": diag_ext_pack,
        "v5-world-nav-creatures": world_nav_creatures_pack,
        "v5-cinema-vfx-env": cinema_vfx_env_pack,
    }


def _validate_v5_types(idl, rendered):
    """Strictness gate for luau_api_idl.toml and generated v5_*.d.luau files."""
    # 1. Zero non-zero wire_cmd_id collisions!
    seen_wids = {}
    for m in idl.get("members", ()):
        name = m["name"]
        wid = m.get("wire_cmd_id", 0)
        if wid > 0:
            if wid in seen_wids:
                raise ValueError(f"wire_cmd_id collision 0x{wid:04X}: {seen_wids[wid]} vs {name}")
            seen_wids[wid] = name
        params = [p for p in m.get("params", ()) if p]
        ret = m.get("returns", "()") or "()"
        if not params and ret == "()" and name not in _ZERO_ARG_VOID_ALLOWLIST:
            raise ValueError(f"Stubbed 0-arg void signature in IDL: {name}")
        for p in params:
            if ":" not in p and not p.endswith("..."):
                raise ValueError(f"Untyped parameter {p!r} in IDL member {name}")
        sig = m.get("signature", "")
        if re.search(r"\b(?:any|unknown|PodMap|PodView|DefinitionSpec)\b", sig):
            raise ValueError(f"Forbidden untyped catch-all in IDL member {name}: {sig}")
        if "{" in ret and m["domain"] not in ("sapphire.test", "sapphire.define", "Stage.define"):
            raise ValueError(f"G3-violating table-allocating return {ret!r} on runtime member {name}")
        if (m["domain"] not in ("sapphire.define", "Stage.define", "sapphire.test") and not m.get("required_grants")
                and not name.startswith("KernelMath.noise_")):
            raise ValueError(f"Runtime Sim/Stage member {name} missing required_grants")
        if m["domain"].startswith("Stage.") and m["domain"] != "Stage.define" and m.get("effect") in ("stage_write", "stage_bind") and wid <= 0:
            raise ValueError(f"Mutating Stage member {name} missing non-zero wire_cmd_id")
        if (
            m["domain"].startswith("Stage.")
            and m["domain"] != "Stage.define"
            and m.get("effect") == "read"
            and ret == "()"
            and name != "Stage.events.when"
            and ".pack_" not in name
        ):
            raise ValueError(f"Void-returning Stage member {name} must not have effect='read'")
        if name == "Stage.audio.beat_info" and m.get("effect") == "stage_write":
            raise ValueError("Pure query Stage.audio.beat_info must not have effect='stage_write'")

    # 2. SO6 seal completeness + no mis-tagged read-only Arcane.* queries
    by_name = {m["name"]: m for m in idl.get("members", ())}
    for op in sorted(_REQUIRED_SO6_OPS):
        if not by_name.get(op, {}).get("so6_seals"):
            raise ValueError(f"SO6-critical operation {op} missing so6_seals")
    for m in idl.get("members", ()):
        if m["domain"] == "sapphire.arcane" and m.get("effect") == "read" and m.get("so6_seals"):
            raise ValueError(f"Read-only Arcane query {m['name']} must not carry so6_seals")

    for ev in idl.get("events", ()):
        fields = ev.get("payload_fields", ())
        if not fields:
            raise ValueError(f"Event {ev['name']} has empty payload_fields")
        if ev["mode"] == "sim" and ev["name"] != "Events.beat" and list(fields) == ["tick: Ticks"]:
            raise ValueError(f"Sim event {ev['name']} has stubbed tick-only payload")

    type_ref_re = re.compile(r"\b([A-Z][A-Za-z0-9_]*)\b")
    for filename, content in rendered.items():
        if re.search(r"\b(?:any|unknown|PodMap|PodView|DefinitionSpec)\b", content.replace(SCHEME_PAYLOAD_FIELD, "", 1)):
            raise ValueError(f"Generated {filename} contains forbidden any/unknown/PodMap/PodView/DefinitionSpec")
        if "(...)" in content:
            raise ValueError(f"Generated {filename} contains forbidden '(...)' placeholder")
        if "??" in content:
            raise ValueError(f"Generated {filename} contains invalid double-optional '??' syntax")

        declared = set(_GENERIC_TYPE_PARAMS)
        for decl in re.finditer(r"^(?:export type|declare extern type)\s+([A-Z][A-Za-z0-9_]*)\b", content, re.M):
            declared.add(decl.group(1))
        for decl in re.finditer(r"^declare\s+([A-Z][A-Za-z0-9_]*)\s*:", content, re.M):
            declared.add(decl.group(1))

        for lineno, line in enumerate(content.splitlines(), 1):
            stripped = line.strip()
            if stripped.startswith("--") or not stripped:
                continue
            m_fn = re.match(r"^read\s+[A-Za-z_][A-Za-z0-9_]*\s*:\s*(.+?),\s*$", stripped)
            if m_fn:
                rhs = m_fn.group(1)
                if " -> " in rhs and not rhs.startswith("Signal<") and not rhs.startswith("StageSignal<"):
                    param_str = _extract_outer_params(rhs)
                    if param_str is not None:
                        for param in _split_top_level(param_str):
                            if param.endswith("...") or param.startswith("..."):
                                continue
                            if ":" not in param:
                                raise ValueError(f"{filename}:{lineno}: untyped parameter {param!r} in {stripped}")
                            pname = param.partition(":")[0].strip()
                            if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", pname):
                                raise ValueError(f"{filename}:{lineno}: invalid parameter name {pname!r}")
                # Check all capitalized type references (outside string literals) are declared.
                no_strings = re.sub(r'"[^"]*"', '""', rhs)
                for ref in type_ref_re.findall(no_strings):
                    if ref not in declared:
                        raise ValueError(f"{filename}:{lineno}: undeclared type reference {ref!r} in {stripped}")

    sim_txt = rendered["v5_sim.d.luau"]
    for req_keyed in ("mount_result", "affordance_result", "joint_result", "body_result", "sensor_result", "fact_result", "emergent_result", "nav_cut_result"):
        if not re.search(rf'read {req_keyed}: Signal<[^>]+, "{req_keyed}", \{{ key: string \}}>', sim_txt):
            raise ValueError(f"v5_sim.d.luau {req_keyed} must require non-optional {{ key: string }} filter")

    stage_txt = rendered["v5_stage.d.luau"]
    if re.search(r"\bcombat_contact\b", stage_txt):
        raise ValueError("v5_stage.d.luau must not contain non-IDL 'combat_contact'")
    if "read when: <T, K>(signal: StageSignal<T, K>, fn: (T) -> ()) -> ()" not in stage_txt:
        raise ValueError("v5_stage.d.luau Stage.events.when must use strict StageSignal<T, K>")

    cook_txt = rendered["v5_cook.d.luau"]
    if "read intimacy_presentation: IntimacyPresentation" not in cook_txt:
        raise ValueError("v5_cook.d.luau ExperienceDialsSpec missing Seal #4 intimacy_presentation")

    test_txt = rendered["v5_test.d.luau"]
    for required_global in ("declare Events:", "declare World:", "declare Actor:", "declare Social:",
                            "declare Stealth:", "declare Ticks:", "declare Test:", "declare Character:"):
        if required_global not in test_txt:
            raise ValueError(f"v5_test.d.luau missing required runtime declaration {required_global!r}")


def generate_types(idl=None, *, write=False):
    """Deterministically generate strict v5_{sim,stage,cook,test}.d.luau from luau_api_idl.toml."""
    data = load_idl() if idl is None else idl
    rendered = {
        "v5_sim.d.luau": _render_v5_sim_types(data),
        "v5_stage.d.luau": _render_v5_stage_types(data),
        "v5_cook.d.luau": _render_v5_cook_types(data),
        "v5_test.d.luau": _render_v5_test_types(data),
    }
    _validate_v5_types(data, rendered)
    if write:
        for filename, content in rendered.items():
            (LUAU_TYPES_DIR / filename).write_bytes(content.encode("utf-8"))
    return rendered


def write_surface():
    """Regenerate designs/luau/surface.sha256 in sorted canonical order."""
    global _last_inventory
    proposed = surface_records(*_read_inventory({}))
    content = "\n".join(surface_lines(proposed)) + "\n"
    SURFACE.write_bytes(content.encode("ascii"))
    _last_inventory = None
    return content


_WIRE_SCALARS = {"i8": 1, "u8": 1, "i16": 2, "u16": 2, "i32": 4, "u32": 4, "f32": 4, "i64": 8, "u64": 8, "Handle64": 8}


def _check_wire_buffers(rows, names):
    """Require contiguous, naturally aligned fields and users that exist in the IDL."""
    buffers = {row["name"]: row for row in rows}
    if len(buffers) != len(rows):
        raise ValueError("Duplicate wire buffer name in the IDL")
    for row in rows:
        name, end = row["name"], 0
        for field in row["fields"]:
            match = re.fullmatch(r"(\d+)\.\.(\d+):\w+:(\w+?)(?:x(\d+))?", field)
            if not match:
                raise ValueError(f"Wire buffer {name} has an unreadable field {field!r}")
            first, last, kind, lanes = int(match[1]), int(match[2]), match[3], int(match[4] or 1)
            if kind in buffers:
                size, align = buffers[kind]["stride_bytes"], buffers[kind]["align_bytes"]
            elif kind in _WIRE_SCALARS:
                size = align = _WIRE_SCALARS[kind]
            else:
                raise ValueError(f"Wire buffer {name} has an unknown field type in {field!r}")
            if first != end or last - first != size * lanes:
                raise ValueError(f"Wire buffer {name} field {field!r} must start at byte {end} and hold {size * lanes} bytes")
            if first % align:
                raise ValueError(f"Wire buffer {name} field {field!r} is not aligned to {align} bytes")
            end = last
        if end != row["stride_bytes"] or end % row["align_bytes"]:
            raise ValueError(f"Wire buffer {name} fields end at byte {end}, not at its stride {row['stride_bytes']}")
        unknown = [user for user in row.get("used_by", ()) if user not in names]
        if unknown or not row.get("used_by"):
            raise ValueError(f"Wire buffer {name} must name existing users: {unknown}")


def _check_row_caps(members, text):
    """Require max_rows on each call that takes a buffer and a row count, and the same caps in D35."""
    caps = {}
    for row in members:
        params = row.get("params", ())
        counted = (any(re.search(r": buffer\??$", p) for p in params)
                   and any(re.match(r"(?!max_|vtx_|idx_)(?:\w+_)?count: number$", p) for p in params))
        if counted != ("max_rows" in row):
            raise ValueError(f"IDL member {row['name']} must {'have' if counted else 'not have'} max_rows")
        if counted:
            if type(row["max_rows"]) is not int or row["max_rows"] < 1:
                raise ValueError(f"IDL member {row['name']} has invalid max_rows={row['max_rows']!r}")
            caps[row["name"]] = row["max_rows"]
    table = text.partition('<a id="batch-caps"></a>')[2].partition("\n- ")[0]
    listed = [(name, int(cap.replace(",", ""))) for cap, names in re.findall(r"^\| `([\d,]+)` \| (.+) \|$", table, re.M)
              for name in re.findall(r"`([\w.]+)`", names)]
    if sorted(listed) != sorted(caps.items()):
        raise ValueError(f"D35 row caps differ from max_rows in the IDL: {sorted(set(listed) ^ set(caps.items()))[:5]}")
    after = {row["name"]: row["max_after"] for row in members if "max_after" in row}
    slots = re.search(r"`after: \[u8; (\d+)\]`", text)
    if not slots or after != {"Jobs.define": int(slots[1])}:
        raise ValueError(f"max_after belongs to Jobs.define and must equal the after slots of the D35 borrow row: {after}")


_PAYLOAD_BYTES = {"h64": 8, "mask64": 8, "i64": 8, "vec3": 12, "quat": 16, "f32": 4, "i32": 4, "u32": 4, "bool32": 4,
                  "enum32": 4, "sym32": 4, "sym16": 2, "i16": 2, "u16": 2}
_PAYLOAD_NUMBERS = {"f32", "i32", "u32", "i64", "i16", "u16"}
_PAYLOAD_TYPES = {"number": _PAYLOAD_NUMBERS, "SignedQ8": _PAYLOAD_NUMBERS, "boolean | number": {"i32"}, "boolean": {"bool32"},
                  "string": {"sym32", "sym16"}, "vector": {"vec3"}, "Quat": {"quat"}}
# Commands with plain parameters that still have no payload: two are longer than 40 B, one has its own record tag,
# one takes free text, and the M6 board is written at once.
_PAYLOAD_NONE = {"Nav.request_nav_cut", "Physics.move_kinematic", "Politics.submit_gov_hook_result", "Save.kv_set",
                 "Save.set_board"}


def _check_wire_payloads(idl):
    """Compare wire_payload and wire_records of each command with its signature."""
    handles = {name for tag in idl["handle_tags"] if not tag["reject_in_handle64_inspect"]
               for name in (tag["luau_type"], *tag["aliases"])}
    enums, units = {row["name"] for row in idl["enums"]}, {row["name"] for row in idl["units"]}
    for row in idl["members"]:
        name = row["name"]
        if ("wire_payload" in row) != ("wire_records" in row):
            raise ValueError(f"IDL member {name} must have both of wire_payload and wire_records, or neither")
        plain = (row["effect"] == "sim_command" and not row["so6_seals"] and not row.get("deprecated")
                 and row["returns"] == "SapphireError?" and name not in _PAYLOAD_NONE)
        if "wire_payload" in row and not plain:
            raise ValueError(f"IDL member {name} may not have wire_payload")
        if not plain:
            continue
        params, optional, bad = [], False, None
        for param in row["params"]:
            key, kind = (part.strip() for part in param.split(":", 1))
            if kind.endswith("?"):
                kind, optional = kind[:-1], True
            if kind in _PAYLOAD_TYPES:
                allowed = _PAYLOAD_TYPES[kind]
            elif kind in units:
                allowed = _PAYLOAD_NUMBERS
            elif kind in enums:
                allowed = {"enum32"}
            elif re.fullmatch(r"BitMask64<\w+>", kind):
                allowed = {"mask64"}
            elif all(part.strip() in handles for part in kind.split("|")):
                allowed = {"h64"}
            else:
                bad = param
                break
            params.append((key, allowed))
        if bad is not None:
            if "wire_payload" in row:
                raise ValueError(f"IDL member {name} has a parameter that no payload field can hold: {bad}")
            continue
        if "wire_payload" not in row:
            raise ValueError(f"IDL member {name} needs wire_payload and wire_records")
        if optional:
            params.append(("present", {"u32"}))
        fields, end = [], 0
        for item in row["wire_payload"]:
            match = re.fullmatch(r"((?:host\.)?\w+):(\w+)", item)
            if not match or match[2] not in _PAYLOAD_BYTES:
                raise ValueError(f"IDL member {name} has an unreadable payload field {item!r}")
            size = _PAYLOAD_BYTES[match[2]]
            if end % min(size, 4):
                raise ValueError(f"IDL member {name} payload field {item!r} crosses a 4 B word")
            fields.append((match[1], match[2]))
            end += size
        given = [field for field in fields if not field[0].startswith("host.")]
        if [key for key, _ in given] != [key for key, _ in params] or (optional and fields[-1] != ("present", "u32")):
            raise ValueError(f"IDL member {name} payload fields {given} do not follow its parameters")
        for (key, kind), (_, allowed) in zip(given, params):
            if kind not in allowed:
                raise ValueError(f"IDL member {name} payload field {key} may not be {kind}")
        if not 0 < end <= 40 or row["wire_records"] != (1 if end <= 20 else 2):
            raise ValueError(f"IDL member {name} payload takes {end} bytes, not wire_records={row['wire_records']!r}")


_EVENT_WORDS_BYTES, _EVENT_ROW_BYTES = 24, 64
# The two claim results (D35 "Contested claims"): the ordinal and the two subjects. `flags` holds operation, outcome,
# current and the ordinal, so no other event may use this layout.
_CLAIM_RESULT_FIELDS = {"Events.affordance_result": ("slot", "actor: Actor?", "object: Entity?"),
                        "Events.mount_result": ("seat", "rider: Actor?", "mount: Actor?")}


def _event_field_types(idl):
    """Return a function that gives the wire types an event field may have, or an empty set."""
    handles = {name for tag in idl["handle_tags"] if not tag["reject_in_handle64_inspect"]
               for name in (tag["luau_type"], *tag["aliases"])}
    enums, numbers = {row["name"] for row in idl["enums"]}, {"number", *(row["name"] for row in idl["units"])}

    def types(field):
        kind = field.split(":", 1)[1].strip()
        kind = kind[:-1] if kind.endswith("?") else kind
        if all(part.strip() in handles for part in kind.split("|")):
            return {"h64"}
        if re.fullmatch(r"BitMask64<\w+>", kind):
            return {"mask64"}
        if kind in enums:
            return {"enum32"}
        if kind != "CurrencyQ16" and kind in numbers:
            return {"u32", "i32", "f32"}
        # A string is an interned symbol, or an ID or ordinal that the owner page names.
        return {"CurrencyQ16": {"i64"}, "vector": {"vec3"}, "boolean": {"bool32"}, "string": {"sym32", "u32"}}.get(kind, set())
    return types


_PRINTED_EVENT = re.compile(r"`Events\.((?:\w+\.)?\w+)\(([^`]*)\)`")


def _check_printed_events(idl, pages):
    """Compare each event layout that a page prints, `Events.name(field:type, ...)`, with the IDL. Return the names.

    The name may be the domain alias. The printed type decides a number, so all layouts of one event need the same types.
    """
    types, printed = _event_field_types(idl), {}
    events = {name.split(".", 1)[1]: row for row in idl["events"] if row["mode"] == "sim"
              for name in (row["name"], row.get("domain_alias")) if name}
    for page, text in pages.items():
        for name, body in _PRINTED_EVENT.findall(text):
            row = events.get(name)
            if row is None or "wire_words" in row:
                raise ValueError(f"{page} prints a layout of Events.{name}, which has no layout of its own in the IDL")
            fields = [tuple(part.strip() for part in item.partition(":")[::2]) for item in body.split(",")]
            want = [field.split(":", 1)[0].strip() for field in row["payload_fields"]]
            if [field for field, _ in fields] != want:
                raise ValueError(f"{page} prints Events.{name}({body}), but the IDL has the fields {want}")
            for (field, kind), source in zip(fields, row["payload_fields"]):
                if kind not in types(source):
                    raise ValueError(f"{page} prints {field}:{kind} in Events.{name}, but the IDL has {source!r}")
            first, kinds = printed.setdefault(row["name"].split(".", 1)[1], (page, [kind for _, kind in fields]))
            if kinds != [kind for _, kind in fields]:
                raise ValueError(f"{page} prints Events.{name}({body}), but {first} prints the types {kinds}")
    return set(printed)


def _check_event_layouts(idl):
    """Require one wire form for each Sim event: six words, a payload row of at most 64 B, or the claim result words."""
    types = _event_field_types(idl)
    for row in idl["events"]:
        name, words, claimed = row["name"], row.get("wire_words"), row.get("payload_row_bytes")
        if row["mode"] != "sim":
            if words is not None or claimed is not None:
                raise ValueError(f"IDL Stage event {name} may not have a wire form")
            continue
        claim = _CLAIM_RESULT_FIELDS.get(name)
        if claim:
            ordinal, *pair = claim
            fields = ["key: string", "operation: string", "outcome: string", "current: boolean", f"{ordinal}: number", *pair]
            packed = ["key:sym32", "flags:u32", *(subject.split(":")[0] + ":h64" for subject in pair)]
            if row["payload_fields"] != fields or words != packed or claimed is not None:
                raise ValueError(f"IDL claim result {name} must have the fields {fields} and wire_words = {packed}")
            continue
        if words is not None:
            raise ValueError(f"IDL event {name} may not have wire_words: only the two claim results have packed words")
        size, subjects = 0, 0
        for field in row["payload_fields"]:
            kinds = types(field)
            if not kinds:
                raise ValueError(f"IDL event {name} has a field that no wire form can hold: {field}")
            size += _PAYLOAD_BYTES[min(kinds)]
            subjects += kinds == {"h64"}
        if size <= _EVENT_WORDS_BYTES:
            if claimed is not None:
                raise ValueError(f"IDL event {name} takes {size} bytes and needs no payload_row_bytes")
        elif size > _EVENT_ROW_BYTES or not subjects:
            raise ValueError(f"IDL event {name} fits neither the six words nor a payload row of {_EVENT_ROW_BYTES} bytes "
                             f"with a handle: {size} bytes")
        elif claimed != size:
            raise ValueError(f"IDL event {name} needs payload_row_bytes = {size}, not {claimed!r}")


def check_idl(idl_path=None):
    """Verify 100% parity between luau_api_idl.toml, D35, surface.sha256, v5_*.d.luau & <=16 KiB AI packs."""
    idl = load_idl(idl_path)
    meta = idl.get("meta", {})
    compat = ("compat_v4", "compat_v5_0", *("compat_v" + v.replace(".", "_") for v in V5_MINORS[:-1]))
    lacking = [flag for flag in compat if meta.get(flag) is not True]
    if meta.get("api_version") != API_VERSION or meta.get("abi_version") != API_VERSION or lacking:
        raise ValueError(f"luau_api_idl.toml [meta] must declare api_version and abi_version {API_VERSION} "
                         f"and set every older compat flag{': ' + ', '.join(lacking) if lacking else ''}")
    domains, members = inventory()
    d35_sim = {r["namespace"]: r for r in domains if r["bank"] == "sim"}
    d35_stage = {r["namespace"]: r for r in domains if r["bank"] == "stage"}
    idl_sim = {d["namespace"]: d for d in idl.get("sim_domains", ())}
    idl_stage = {d["namespace"]: d for d in idl.get("stage_domains", ())}
    if len(idl_sim) != 32 or set(idl_sim) != set(d35_sim):
        raise ValueError(f"Sim domain mismatch between IDL and D35: {set(idl_sim) ^ set(d35_sim)}")
    if len(idl_stage) != 24 or set(idl_stage) != set(d35_stage):
        raise ValueError(f"Stage domain mismatch between IDL and D35: {set(idl_stage) ^ set(d35_stage)}")
    for ns, row in d35_sim.items():
        spec = idl_sim[ns]
        if (spec["bit"], spec["mode"], spec["modules"], spec["wasm"]) != (row["bit"], row["mode"], row["modules"], row["wasm"]):
            raise ValueError(f"Sim domain metadata mismatch for {ns}")
    for ns, row in d35_stage.items():
        spec = idl_stage[ns]
        if (spec["bit"], spec["mode"], spec["modules"]) != (row["bit"], row["mode"], row["modules"]):
            raise ValueError(f"Stage domain metadata mismatch for {ns}")

    # D35 v4/v5.0-v5.5 members & events MUST all exist in IDL with identical domain/bit (100% backward compat);
    # additional IDL-first members/events must declare a since_version from V5_MINORS.
    d35_non_ev = {r["canonical_member"]: r["namespace"] for r in canonical_members(members) if "event" not in r}
    idl_non_ev = {m["name"]: m["domain"] for m in idl.get("members", ())}
    missing = sorted(set(d35_non_ev) - set(idl_non_ev))
    if missing:
        raise ValueError(f"D35 members missing in IDL: {missing[:5]}")
    for name, dom in d35_non_ev.items():
        if idl_non_ev[name] != dom:
            raise ValueError(f"Domain mismatch for {name}: D35={dom} vs IDL={idl_non_ev[name]}")
    # A member may need more grants for one receiver type. The index names it "Member(Type)".
    for m in idl.get("members", ()):
        for receiver, grants in m.get("receiver_grants", {}).items():
            row = members.get(f"{m['name']}({receiver})".casefold())
            if not row or [g["namespace"] for g in row.get("required_grants", ())] != grants:
                raise ValueError(f"IDL and D35 disagree on the grants of {m['name']}({receiver})")
    valid_doms = set(idl_sim) | set(idl_stage)
    v5_1_members = []
    for m in idl.get("members", ()):
        if m["domain"] not in valid_doms:
            raise ValueError(f"IDL member {m['name']} references unknown domain {m['domain']}")
        if "SapphireError" in m["returns"]:
            codes = m.get("error_codes") or ()
            if not codes:
                raise ValueError(f"IDL member {m['name']} returns SapphireError without error_codes")
            if m.get("so6_seals") and "so6_denied" not in codes:
                raise ValueError(f"sealed IDL member {m['name']} must list so6_denied")
            if m.get("complete_input_barrier") and "unconfirmed_tick" not in codes:
                raise ValueError(f"barrier IDL member {m['name']} must list unconfirmed_tick")
        if "luau_lbf_slot" in m:
            lbf = m["luau_lbf_slot"]
            if not isinstance(lbf, int) or not (200 <= lbf <= 255):
                raise ValueError(f"IDL member {m['name']} has invalid luau_lbf_slot={lbf!r} (must be in 200..=255)")
            if 229 <= lbf <= 231:
                raise ValueError(f"IDL member {m['name']} uses luau_lbf_slot {lbf}; 229 is internal and 230..=231 are free")
        if m["name"] not in d35_non_ev:
            if m.get("since_version") not in V5_MINORS:
                raise ValueError(f"Extra IDL member {m['name']} must declare since_version in {V5_MINORS}")
            v5_1_members.append(m["name"])

    d35_events = {r["event"]: (r["mode"], r["producer"]["namespace"], r["subscription_bit"])
                  for r in canonical_members(members) if "event" in r}
    idl_events = {e["name"]: (e["mode"], e["producer"], e["subscription_bit"]) for e in idl.get("events", ())}
    missing_ev = sorted(set(d35_events) - set(idl_events))
    if missing_ev:
        raise ValueError(f"D35 events missing in IDL: {missing_ev[:5]}")
    for name, tup in d35_events.items():
        if idl_events[name] != tup:
            raise ValueError(f"Event metadata mismatch for {name}: D35={tup} vs IDL={idl_events[name]}")
    for ev in idl.get("events", ()):
        if ev["name"] not in d35_events and ev.get("since_version") not in V5_MINORS:
            raise ValueError(f"Extra IDL event {ev['name']} must declare since_version in {V5_MINORS}")

    names = set(idl_non_ev) | set(idl_events) | {e["domain_alias"] for e in idl["events"]}
    _check_wire_buffers(idl.get("wire_buffers", ()), names)
    _check_row_caps(idl.get("members", ()), D35.read_text(encoding="utf-8"))
    _check_wire_payloads(idl)
    _check_event_layouts(idl)
    _check_printed_events(idl, {path.name: path.read_text(encoding="utf-8") for path in sorted(m7.D.rglob("*.md"))})
    listed = [(row["name"], row["mode"], row["source"]) for row in idl.get("starters", ())]
    published = [(name, spec.mode, str(spec.source.relative_to(m7.D.parent))) for name, spec in ALL_STARTERS.items()]
    if sorted(listed) != sorted(published):
        raise ValueError(f"IDL starters differ from the published starters: {sorted(set(listed) ^ set(published))}")

    ops = idl.get("pred_vm_ops", ())
    if [op["opcode"] for op in ops] != list(range(24)):
        raise ValueError("pred_vm_ops must contain exactly 24 contiguous opcodes 0x00..=0x17")
    tags = idl.get("handle_tags", ())
    if [t["tag"] for t in tags] != list(range(11)):
        raise ValueError("handle_tags must contain canonical LUTAG 0..=10 (incl. 8=BitMask64, 9=StructRef64, 10=KernelHandle64)")
    by_tag = {t["tag"]: t for t in tags}
    for banned_tag in (5, 8, 9, 10):
        if not by_tag[banned_tag].get("reject_in_handle64_inspect"):
            raise ValueError(f"LUTAG {banned_tag} ({by_tag[banned_tag]['const_name']}) must set reject_in_handle64_inspect = true")

    rendered = generate_types(idl, write=False)
    for filename, expected in rendered.items():
        path = LUAU_TYPES_DIR / filename
        if not path.is_file() or path.read_text(encoding="utf-8") != expected:
            raise ValueError(f"{path.name} is missing or out of sync with luau_api_idl.toml; run --generate-types")

    packs = ai_packs(idl)
    pack_sizes = {k: len(v) for k, v in packs.items()}
    wids = [m["wire_cmd_id"] for m in idl["members"] if m.get("wire_cmd_id", 0) > 0]
    fcs = [m["fastcall_slot"] for m in idl["members"] if m.get("fastcall_slot", -1) >= 0]
    if sorted(fcs) != list(range(len(fcs))):
        raise ValueError(f"IDL logical fastcall_slots must be contiguous 0..{len(fcs) - 1}")

    return dict(
        ok=True,
        api_version=meta["api_version"],
        domains=len(domains),
        sim_domains=len(idl_sim),
        stage_domains=len(idl_stage),
        canonical_members=len(idl_non_ev) + len(idl_events),
        d35_members=len(d35_non_ev) + len(d35_events),
        v5_1_members=len(v5_1_members),
        stage_anim_members=sum(1 for m in idl["members"] if m["domain"] == "Stage.anim"),
        discovery_keys=len(members),
        sim_events=sum(1 for e in idl["events"] if e["mode"] == "sim"),
        stage_events=sum(1 for e in idl["events"] if e["mode"] == "stage"),
        pred_vm_ops=len(ops),
        handle_tags=len(tags),
        wire_buffers=len(idl.get("wire_buffers", ())),
        enums=len(idl.get("enums", ())),
        logical_fastcalls=len(fcs),
        redirects=len(idl.get("redirects", ())),
        unique_wire_cmd_ids=len(wids),
        wire_cmd_id_collisions=0,
        so6_sealed_ops=sum(1 for m in idl["members"] if m.get("so6_seals")),
        starters_v4=len(STARTERS),
        starters_v5=len(V5_STARTERS),
        ai_packs_count=len(packs),
        ai_packs_max_bytes=max(pack_sizes.values()),
        ai_pack_cap_bytes=AI_PACK_CAP,
        sarif_rules=len(SAP_DIAGNOSTICS),
    )


# Only the published starters use this small literal vocabulary. Skip comments
# and string contents before matching direct calls, signal keys and chained
# methods. The Luau AST in m7_needs remains authoritative for edited scripts.
STARTER_LITERAL = re.compile(
    r"(?:--)?\[(?P<level>=*)\[.*?\](?P=level)\]"
    r"|(?P<invalid_long>(?:--)?\[=*\[)"
    r"|--[^\n]*"
    r"""|"(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*'"""
    r"""|(?P<invalid>["'\x60\x00])""", re.DOTALL)
STARTER_TOKEN = re.compile(
    r"(?P<delimiter>[(){}\[\]])"
    r"|(?P<member>(?<![\w.])(?:[A-Z]\w*(?:\.\w+)+|tx?:\w+)|:\w+(?=\())",
    re.ASCII)


def starter_code(text):
    """Keep source offsets intact while excluding inert starter text."""
    def mask(match):
        if match["invalid"] or match["invalid_long"]:
            raise ValueError("Unclosed or unsupported literal in published starter")
        return " " * len(match[0])

    return STARTER_LITERAL.sub(mask, text)


def literal_sites(text):
    code = starter_code(text)
    closing = {"(": ")", "[": "]", "{": "}"}
    stack = []
    for match in STARTER_TOKEN.finditer(code):
        if char := match["delimiter"]:
            if char in closing:
                stack.append(closing[char])
            elif not stack or char != stack.pop():
                raise ValueError("Mismatched delimiter in published starter")
        if member := match["member"]:
            # The only bare values in the fixed corpus are literal signals.
            # A receiver step always continues a parenthesized call.
            before = code[:match.start()].rstrip()
            if not code[match.end():].lstrip().startswith("("):
                if not ((member.startswith("Events.") and before.endswith("Rule.when("))
                        or (member.startswith("Stage.events.") and before.endswith("Stage.events.when("))):
                    raise ValueError(f"Expected a direct call or event key for {member}")
            if member.startswith(":") and not before.endswith(")"):
                raise ValueError(f"Expected a builder chain for {member}")
            if member == "Stage.input.bind_action":
                # The published example must be one exact, closed declaration.
                # The source preview checks the actual AST independently.
                binding = 'Stage.input.bind_action("whistle", {op = "project_action"})'
                if text[match.start():].partition("\n")[0] != binding:
                    raise ValueError("Expected the published literal whistle action route")
                member += "(project_action)"
            line = text.count("\n", 0, match.start()) + 1
            start = text.rfind("\n", 0, match.start()) + 1
            column = len(text[start:match.start()].encode("utf-8")) + 1
            yield dict(member=member, line=line, column=column)
    if stack:
        raise ValueError("Unclosed delimiter in published starter")


def published_starters(mode, index, documents, *, include_requirements=False):
    order = ("sim", "stage", "cook", "test")
    for name, spec in sorted(STARTERS.items(), key=lambda pair: order.index(pair[1].mode)):
        if mode and spec.mode != mode:
            continue
        base = 0
        if spec.select:
            if spec.source not in documents:
                read_design(spec.source, documents)
            source, blocks = documents[spec.source]
            text = starter(name, blocks={spec.source: blocks})
            start = source.find(text)
            if start < 0 or source.find(text, start + 1) >= 0:
                raise ValueError(f"Expected one published location for {name}")
            base = source.count("\n", 0, start)
        else:
            text = starter(name)
        sites = list(literal_sites(text))
        members = list(dict.fromkeys(site["member"] for site in sites))
        row = dict(name=name, mode=spec.mode, purpose=spec.purpose,
                   source=str(spec.source.relative_to(m7.D.parent)), members=members)
        if name in RUNTIME_STARTERS:
            estimate = estimate_grants(members, spec.mode, index=index)
            row["namespace_mask"] = estimate["namespace_mask"]
            if include_requirements:
                # Edit views print the reasons behind this exact mask.
                row["grants"] = estimate["grants"]
                row["subscriptions"] = estimate["subscriptions"]
            if "stage_event_mask" in estimate:
                row["stage_event_mask"] = estimate["stage_event_mask"]
        else:
            # Only this trusted test fixture can drive these Sim operations.
            # It does not acquire a runtime permission mask.
            if not members:
                raise ValueError(f"Expected a direct use in {name}, found 0")
            for member in members:
                found = index[1].get(member.casefold(), {})
                allowed = (found.get("mode") == spec.mode or
                           (name == "case" and member in CASE_SIM_CALLS and found.get("mode") == "sim"))
                if not allowed or found.get("canonical_member") != member:
                    raise ValueError(f"Unexpected {spec.mode} operation {member} in {name}")
        yield row, sites, base, text.removesuffix("\n").split("\n")


CASE_SIM_CALLS = frozenset({"Actor.citizen", "Social.actor", "Social.propose_offer_sheet",
                            "Stealth.incapacitate", "Ticks.min"})


def list_starters(mode=None, *, runtime_only=False):
    """Estimate only the literal member names in the fixed published examples."""
    documents = {}
    index = inventory(documents=documents)
    for row, _, _, _ in published_starters(mode, index, documents):
        if not runtime_only or row["name"] in RUNTIME_STARTERS:
            yield row


MEMBER_SCOPE = ("D35 design names only. Starter sites show direct uses. "
                "Use --find NAME for requirements. No SDK bindings or authorization.")


def member_module(row):
    """Separate public modules even when they share a namespace bit."""
    name = row["canonical_member"]
    if name.startswith(":"):
        # Only these two builders declare receiver steps in qualified_terms.
        owner = {"sapphire.query": "Query", "sapphire.flow": "Rule"}.get(row["namespace"])
    elif ":" in name:
        owner = {"t": "Test", "tx": "Tx"}.get(name.partition(":")[0])
    else:
        owner = name.rpartition(".")[0]
    if owner not in row["modules"]:
        raise ValueError(f"Missing D35 module for {name}")
    return owner


def _produced_event(row, sites):
    """Keep producer, subscription and listener requirements distinct from direct members."""
    event = row["event"]
    grants = "rule_when_grants" if row["mode"] == "sim" else "required_grants"
    result = dict(event=event, producer=dict(row["producer"]), source=row["source"],
                  registration=registration_hint(row), subscription_bit=row["subscription_bit"],
                  starter_sites=[dict(site) for site in sites.get(event, ())])
    result[grants] = [dict(grant) for grant in row[grants]]
    if "event_note" in row:
        result["event_note"] = row["event_note"]
    if event in CLAIM_RESULTS.values():
        result["keyed_result"] = keyed_result_hint(row)
    return result


def browse_members(queries, mode=None):
    """Index public names and actual uses on one checked design snapshot."""
    documents = {}
    domains, members = index = inventory(documents=documents)
    owners = {owner.casefold(): (owner, domain) for domain in domains
              for owner in (domain["namespace"], *domain["modules"])}
    by_owner = defaultdict(list)
    by_producer = defaultdict(list)
    for row in canonical_members(members):
        module = member_module(row)
        by_owner[module].append(row)
        if module != row["namespace"]:
            by_owner[row["namespace"]].append(row)
        if "event" in row:
            producer = row["producer"]
            for name in {producer["module"], producer["namespace"]}:
                by_producer[name].append(row)

    # Keep a routed declaration under its actual selector. Including offline
    # modes matters here because the case starter also uses Sim operations.
    sites = defaultdict(list)
    starters = published_starters(None, index, documents)
    for starter_row, uses, base, _ in sorted(starters, key=lambda s: (len(s[3]), s[0]["name"])):
        for site in uses:
            sites[site["member"]].append(dict(
                starter=starter_row["name"], mode=starter_row["mode"], source=starter_row["source"],
                line=base + site["line"], column=site["column"]))

    reports = []
    for query in queries:
        key = query.strip().casefold()
        owner, domain = owners.get(key, (None, None))
        if not owner or (mode and domain["mode"] != mode):
            miss = dict(query=query, owner=None, suggestions=[])
            if owner:
                miss["required_mode"] = domain["mode"]
            else:
                target = members.get(key, {}).get("migration_target")
                miss["suggestions"] = sorted(
                    name for candidate, (name, row) in owners.items()
                    if (not mode or row["mode"] == mode) and
                    (name == target or (len(key) >= 3 and one_typo(key, candidate))))[:3]
            reports.append(miss)
            continue
        result = {field: domain[field] for field in ("namespace", "bank", "bit", "mode", "source")}
        result.update(query=query, owner=owner, scope=MEMBER_SCOPE, members=[], selectors={},
                      starter_sites={}, keyed_results={},
                      produced_events=[_produced_event(row, sites) for row in by_producer[owner]])
        for row in by_owner[owner]:
            name = row["canonical_member"]
            result["members"].append(name)
            choices = row.get("grant_selectors", ())
            if choices:
                result["selectors"][name] = dict(required=row["selector_required"], choices=list(choices))
            for term in (name, *choices):
                if term in sites:
                    result["starter_sites"][term] = [dict(site) for site in sites[term]]
            if name in CLAIM_RESULTS.values():
                result["keyed_results"][name] = keyed_result_hint(row)
        reports.append(result)
    return reports


def print_members(reports):
    def example(sites):
        return "  --starter {starter} ({mode})".format(**sites[0]) if sites else ""

    if any(report["owner"] for report in reports):
        print(MEMBER_SCOPE, "Use --json for all sites.")
    for report in reports:
        if not report["owner"]:
            reason = f"No matching owner for {report['query']!r}."
            if "required_mode" in report:
                reason += f" Use --mode {report['required_mode']}."
            elif report["suggestions"]:
                reason += " Check " + ", ".join(report["suggestions"]) + "."
            print(reason, file=sys.stderr)
            continue
        print("\n{owner} ({mode})  {namespace}  {bank} bank bit {bit}\n  {source}".format(**report))
        if not report["members"]:
            print("  No canonical members declared.")
        for name in report["members"]:
            print("  " + name + example(report["starter_sites"].get(name)))
            if name in report["keyed_results"]:
                print("    " + report["keyed_results"][name])
            if name in report["selectors"]:
                selectors = report["selectors"][name]
                label = "required" if selectors["required"] else "optional"
                print(f"    --grants selector ({label})")
                for choice in selectors["choices"]:
                    print(f"      '{choice}'" + example(report["starter_sites"].get(choice)))
        if report["produced_events"]:
            print("  Produced events")
            for event in report["produced_events"]:
                bit = event["subscription_bit"]
                subscription = "unassigned" if bit is None else f"bit {bit}"
                registration = event["event"] if "keyed_result" in event else event["registration"]
                print(f"    {registration}  (subscription {subscription})" + example(event["starter_sites"]))
                if "keyed_result" in event:
                    print("      " + event["keyed_result"])


def attach_examples(pending, index, documents):
    """Visit each published use once, shortest complete scripts first."""
    # Cross-mode examples keep the full publication check of a standalone lookup.
    if any(member in CASE_SIM_CALLS for _, member in pending):
        starters = published_starters(None, index, documents)
    else:
        modes = sorted({mode for mode, _ in pending})
        starters = (item for mode in modes for item in published_starters(mode, index, documents))
    examples = {key: dict(starter_sites=[]) for key in pending}
    for row, sites, base, lines in sorted(starters, key=lambda item: (len(item[3]), item[0]["name"])):
        for site in sites:
            member = site["member"]
            # The offline case can demonstrate Sim calls without acquiring Sim permissions.
            mode = "sim" if member in CASE_SIM_CALLS else row["mode"]
            # A routed declaration also illustrates its generic member, never another route.
            names = (member, member.partition("(")[0]) if "(" in member else (member,)
            for name in names:
                result = examples.get((mode, name))
                if result is None:
                    continue
                line = site["line"]
                result["starter_sites"].append(dict(
                    starter=row["name"], mode=row["mode"], source=row["source"], line=base + line,
                    column=site["column"], starter_line=line, example=lines[line - 1].strip()))
                if "starter_example" not in result:
                    # Preserve the surrounding transaction, receiver and binding initializer.
                    example = {k: row[k] for k in ("name", "mode", "purpose", "source")}
                    example["source_line"] = base + 1
                    example["text"] = "\n".join(lines) + "\n"
                    result["starter_example"] = example
    for key, rows in pending.items():
        for row in rows:
            row.update(examples[key])


# One synthetic issuing scope with a distinct request key per result event.
PROBE_REQUESTS = {"mount_result": "take_saddle", "affordance_result": "use_bench"}


def signal_fixture(snippets, members, *, benchmark=False):
    """Analyze the original D35 calls in one public Rule.when catalogue."""
    shapes = {
        "phase": ("Phase", ""),
        "fact_learned": ("Learned", ""),
        "field_reaction": ("Field", ', {reaction: "arcane_overload"}?'),
        **{name: ("QuestEvent", ', {key: "harbor_watch"}?')
           for name in ("quest_started", "quest_failed", "quest_completed")},
    }
    # Count canonical hooks once, excluding migration aliases. Padding has no
    # assigned IDs or grants. The last 32 slots are reserved for custom events.
    names = sorted({row["event"].removeprefix("Events.")
                    for row in members.values()
                    if "event" in row and row["mode"] == "sim"
                    and (not benchmark or row["producer"]["namespace"] != "sapphire.inventory")})
    if (not 125 <= len(names) <= 224 or not (shapes.keys() | PROBE_REQUESTS.keys()) <= set(names)
            or {f"Events.{name}" for name in PROBE_REQUESTS} != set(CLAIM_RESULTS.values())):
        raise ValueError("Incomplete or oversized D35 Sim event catalogue")
    examples = [body.split("\n", 2)[2] for body in snippets
                if body.startswith("--!strict\n--@sim\n") and not body.startswith("--!strict\n--@sim\n--@grants")]
    author = "\n".join(f"do\n{body}\nend" for body in examples)
    if benchmark:
        # The archived timings read one whole gauge (1) here. The live example
        # gives half a gauge, 128 steps of 1/256. Restore the measured input.
        live, archived = (f'Fields.apply_gauge(hit.actor, "arcane", {n})' for n in (128, 1))
        if author.count(live) != 1:
            raise ValueError("Expected one gauge call in the D35 Sim examples")
        author = author.replace(live, archived)
    # Pin coverage of these trusted examples. The SDK must resolve bindings
    # and verify literal selectors independently of the inferred signal type.
    code = starter_code(author)
    sites = re.findall(r"\bRule\.when\(Events\.(\w+)([,)])", code)
    expected = [(name, "," if filters else ")") for name, (_, filters) in shapes.items()]
    if (len(examples) != 4 or sorted(sites) != sorted(expected) or
            len(re.findall(r"\bRule\b", code)) != len(sites)):
        raise ValueError("Expected six literal Rule.when sites in four D35 Sim examples")

    signals, calls = [], [author]
    padding = [f"_pad{i}" for i in range(256 - len(names))]
    for name in names + padding:
        payload, filters = shapes.get(name, (f'{{read probe: "{name}"}}', ""))
        args = ""
        # The historical three-shape timing comparison used unfiltered
        # synthetic tags. Only that benchmark keeps its original calls.
        if not benchmark and name in PROBE_REQUESTS:
            key = PROBE_REQUESTS[name]
            filters = f', {{key: "{key}"}}'
            args = f', {{key = "{key}"}}'
        signals.append(f'    read {name}: Signal<{payload}, "{name}"{filters}>,')
        if name not in shapes:
            calls.append(f'Rule.when(Events.{name}{args}):run(function(ev) '
                         f'local _tag: "{name}" = ev.probe end)')
    source = (PILOT / "tests/signals.luau").read_text(encoding="utf-8")

    # Share the strict frontend's modifier declarations. Only the archived
    # timing comparison keeps the original, narrower builder. Resolve these
    # markers before inserting the examples so their text stays untouched.
    def split_builder(text, tag):
        start, stop = f"-- <{tag}-builder>\n", f"-- </{tag}-builder>\n"
        before, _, rest = text.partition(start)
        builder, _, after = rest.partition(stop)
        if text.count(start) != 1 or text.count(stop) != 1 or stop not in rest or not builder.strip():
            raise ValueError(f"Expected one {tag} builder block")
        return before, builder, after

    head, builder, tail = split_builder(source, "benchmark")
    if not benchmark:
        probe = (m7.D / "tools/luau_types/sim.d.luau").read_text(encoding="utf-8")
        _, builder, _ = split_builder(probe, "signal")
    source = head + builder + tail
    for key, lines in (("signals", signals), ("calls", calls)):
        marker = f"    -- <{key}>"
        if source.count(marker) != 1:
            raise ValueError(f"Expected one {key} insertion point")
        source = source.replace(marker, "\n".join(lines))
    return source, len(names)


def builder_controls(site):
    """Isolate each invalid transition from the rest of the published chain."""
    where = ":where(function() return true end)"
    return [
        (site, f"{site}{chain}:run(function() end)\n{site}", f"Key '{method}' not found in table '{state}")
        for chain, method, state in (
            (where + where, "where", "Filtered"),
            (":atomic()" + where, "where", "Atomic"),
            (":atomic():atomic()", "atomic", "Atomic"),
        )
    ]


def check_signals(analyzer, work, snippets, members):
    source, count = signal_fixture(snippets, members)
    path = work / "signals.luau"
    path.write_text(source, encoding="utf-8")
    typecheck(analyzer, path)
    phase = "Rule.when(Events.phase)"

    def invalid_signal(value, token):
        # Keep errors from the bad argument separate from the real handler.
        return phase, f"Rule.when({value}):run(function() end)\n{phase}", token

    controls = [
        ("ev.health", "ev.heath", "'heath'"),
        ("return ev.phase", "ev.health = 0\n        return ev.phase", "is read-only"),
        ('reaction = "arcane_overload"', 'reaction = "arcane_overlod"', '"arcane_overlod"'),
        ('reaction = "arcane_overload"', 'key = "harbor_watch"', "missing field 'reaction'"),
        ('"arcane_overload" })', '"arcane_overload" }, {bad = 1})', "Argument count mismatch"),
        ("= Events.phase", "= Events.fact_learned", '"fact_learned"'),
        ('local _tag: "_pad0"', 'local _tag: "_pad1"', '"_pad0"'),
        *builder_controls(phase),
        ("= Events.quest_started", "= Events.quest_failed", 'but got `"quest_failed"`'),
        invalid_signal("{}", "but got '{  }'"),
        invalid_signal('"phase"', "but got 'string'"),
        (phase, f"local _key = Events.phase.signature\n{phase}", "key 'signature'"),
        (phase, 'Rule.when(Events.phase, {key = "harbor_watch"})', "Argument count mismatch"),
        ('Events.quest_started, { key = "harbor_watch"', 'Events.quest_started, { key = "harbor_wotch"',
         '"harbor_wotch"'),
        (phase, f"Rule.when = Rule.when\n{phase}", "is read-only"),
        invalid_signal('function() return 1, "phase" end', "-> (number, string)"),
        invalid_signal("setmetatable({}, {})", "read signature:"),
        invalid_signal('setmetatable({}, {__metatable = "Event"})', "read signature:"),
        invalid_signal("setmetatable({}, getmetatable(Events.phase))", "read signature:"),
        invalid_signal("Events.phase()", "Cannot call a value"),
        (phase, "Rule.when(Events.phase, nil)", "Argument count mismatch"),
        ('reaction = "arcane_overload"', 'reaction = "arcane_overload" :: string', "but got 'string'"),
    ]
    for name, key in PROBE_REQUESTS.items():
        call = f'Rule.when(Events.{name}, {{key = "{key}"}})'
        controls.extend([
            (call, f"Rule.when(Events.{name})", "Argument count mismatch"),
            (call, call.replace(key, "unknown_request"), '"unknown_request"'),
        ])
    for n, (before, after, token) in enumerate(controls):
        if source.count(before) != 1:
            raise ValueError(f"Expected one signal mutation site for {before!r}")
        bad = work / f"invalid-signals-{n}.luau"
        bad.write_text(source.replace(before, after), encoding="utf-8")
        line = source.count("\n", 0, source.index(before)) + 1
        typecheck(analyzer, bad, expected=(line, token))
    print(f"Strict Sim check passed for {count} event names padded to 256, "
          f"including {len(controls)} expected rejections.")


def stage_signal_fixture(members):
    """Type-check every published Stage registration with a distinct synthetic payload."""
    fields, overloads, calls = [], [], []
    for key, row in sorted(members.items()):
        if "registration" not in row or key != row["event"].casefold():
            continue
        name = row["event"].split(".")[-1]
        payload = f'{{read probe: "{name}"}}'
        if row["registration"].startswith("Stage.events.when("):
            fields.append(f'    read {name}: "{name}",')
            overloads.append(f'(("{name}", ({payload}) -> ()) -> ())')
        else:
            fields.append(f'    read {name}: (({payload}) -> ()) -> (),')
        callback = f'function(ev: {payload}) local _tag: "{name}" = ev.probe end'
        calls.append("    " + row["registration"].replace("fn)", callback + ")"))
    fields.append("    read when: " + " &\n        ".join(overloads) + ",")
    return "\n".join(["--!strict", "type Subscribers = {", *fields, "}",
                      "local function _check(Stage: {read events: Subscribers})", *calls, "end", ""])


def check_stage_signals(analyzer, work, members):
    source = stage_signal_fixture(members)
    path = work / "stage-signals.luau"
    path.write_text(source, encoding="utf-8")
    typecheck(analyzer, path)
    site = "Stage.events.when(Stage.events.dialogue_turn,"
    bad = work / "invalid-stage-signals.luau"
    bad.write_text(source.replace(site, "Stage.events.when(Stage.events.vo_fallback_tier,"), encoding="utf-8")
    line = source.count("\n", 0, source.index(site)) + 1
    # Luau 0.740 emits both the failed resolution and its candidate list at this call.
    typecheck(analyzer, bad, expected=(line, ("None of the overloads", "Available overloads:")))
    print(f"Strict Stage check passed for {source.count('ev.probe')} registrations and a crossed key rejection.")


def check_pilot(analyzer=None):
    import tempfile

    _, members = inventory()
    negative = {
        **m7_cook_pilot.TYPE_CONTROLS,
        "whistle_map": [('"play"', '"menu"', '"menu"'), ('"whistle"', '"unknown"', '"unknown"'),
                        ('"project_action"', '"send_coop_action"', '"send_coop_action"')],
        "whistle_input": [('"whistle"', '"unknown"', '"unknown"'),
                          ('"project_action"', '"request_skip_vote"', '"request_skip_vote"'),
                          ("Stage.input.bind_action", "Stage.input.project_action", "Key 'project_action'"),
                          ("Stage.input.bind_action", "World.set_flag", "Unknown global 'World'")],
        "whistle": [("ev.key", "ev.origin", "Key 'origin'"),
                    ("return ev.key", "ev.slot = ev.slot\n        return ev.key", "is read-only"),
                    ("return ev.key", 'ev.key = "wave"\n        return ev.key', "is read-only"),
                    ('"signal_heard"', '"foreign"', '"foreign"'),
                    ("true)", "true, 1)", "Argument count mismatch")],
        "ward": [('"ward_lit"', "1", "'number'"),
                 ('"ward_lit"', '"ward_lti"', '"ward_lti"'),
                 ('"ward_answered", 1', '"ward_answered", true', "'boolean'"),
                 ('"ward_answered", 1', '"ward_lit", 1', '"ward_lit"'),
                 ("function()", "function(ev) ev.tick = 0", "is read-only")],
        "ward_order": [('"ward_guard"', '"unknown_role"', '"unknown_role"'),
                       ("Rule.when(Events.beat)", "Rule.when(Events.beat):atomic()", "Key 'atomic'"),
                       ('"ward_guard"', "7", "'number'"),
                       ("not guard or not Actor.is_alive(guard)", "not Actor.is_alive(guard) or not guard", "'Actor?'"),
                       ('"overhead"', '"unknown_move"', '"unknown_move"'),
                       ('"ward_answered", 1', '"ward_answered", true', "'boolean'"),
                       ("Combat.force_move(guard,", "Combat.force_move(7,", "'number'")],
        "ward_panel": [('"ward_reply"', '"unknown_panel"', '"unknown_panel"'),
                       ('"ward_answered"', '"unknown_flag"', '"unknown_flag"'),
                       ("equals = 1", "equals = true", "'boolean'"),
                       ("Stage.ui.bind_panel", 'Stage.ui.bind_panel("ward_reply")\nStage.ui.bind_panel',
                        "Argument count mismatch")],
        "saddle": [("ev.rider, ev.mount, 1", "1, ev.mount, 1", "'Actor'"),
                   ('1, "take_saddle"', '"1", "take_saddle"', "'number'"),
                   ('1, "take_saddle"', '1, "wrong"', '"wrong"'),
                   ("ev.operation", "ev.reason", "Key 'reason'"),
                   ("if not ev.current", "ev.current = true\n    if not ev.current", "is read-only"),
                   ("Mounts.mount_state(rider)", "Mounts.mount_state(ev.rider)", "'Actor?'"),
                   ("local flagErr", "state.seat = 1\n    local flagErr", "is read-only"),
                   ('"first_ride"', '"foreign"', '"foreign"')],
        "sim": [("ev.health", "ev.heath", "'heath'"),
                ('"phase_shift"', '"not_a_move"', '"not_a_move"'),
                ("Rule.when", "Ai.set_brain = function() return nil end\nRule.when", "is read-only"),
                ("Rule.when", "Rule.when(Events.phase).run = function() end\nRule.when", "is read-only"),
                ("Rule.when", "Rule.when(Events.phase):where(function() return true end).run = function() end\n"
                 "Rule.when", "is read-only"),
                ("tx:check(Ai.set_brain", "tx:check(Stage.set_brain", "Unknown global 'Stage'")],
        "stage": [('hp = "hp_ratio"', 'hp = "health"', '"health"'),
                  ("Stage.ui.bind_target", "Stage.ui.bind_target = function() end\nStage.ui.bind_target",
                   "is read-only"),
                  ("Stage.ui.bind_target", "Combat.force_move", "Unknown global 'Combat'")],
        "witness": [("state.fact = ev.fact", "state.fact = 42", "'number'"),
                    ("local state", "World.set_flag = World.set_flag\nlocal state", "is read-only"),
                    ("nil :: FactId?", "nil", "'FactId'")],
        "scene": [("ev.effective_tick", "ev.effective_tik", "'effective_tik'")],
        "quest": [("Events.quest_failed", "Events.quest_falied", ("'quest_falied'", "None of the overloads", "Available overloads:")),
                  *builder_controls('Rule.when(Events.quest_started, { key = "harbor_watch" })')],
        "surge": [("Combat.damage(hit.actor", "Combat.damage(hit.actro", "'actro'"),
                  ("Rng.int(stream,", "Rng.int(ev.caster,", "'Stream'"),
                  *builder_controls('Rule.when(Events.field_reaction, { reaction = "arcane_overload" })')],
        "atomic": [*builder_controls("Rule.when(Events.phase)"),
                   ("Rule.when(Events.phase)", "Rule.when(Events.phase):atomic().run = function() end\n"
                    "Rule.when(Events.phase)",
                    "is read-only"),
                   ("Ai.set_brain(ev.actor", "Ai.set_brain(ev.actro", "'actro'")],
        "signal_quest": [('"whistle"', '"wave"', '"wave"'), ('"signal_watch"', '"other"', '"other"'),
                         ('count = 2', 'count = "two"', "'number'"),
                         ('count = 2', 'cout = 2', "missing field 'count'"),
                         ("Define.quest", "Define.quest = Define.quest\nDefine.quest", "is read-only")],
        "signal_hud": [('"answer"', '"other"', '"other"'), ('"signal_watch"', '"other"', '"other"'),
                       ('"watch_progress"', '"other"', '"other"'),
                       ("Stage.ui.bind_objective", "Quest.advance", "Unknown global 'Quest'"),
                       ("Stage.ui.bind_objective", "Stage.ui.bind_objective = Stage.ui.bind_objective\n"
                        "Stage.ui.bind_objective", "is read-only")],
        "consent": [('"hierarchical_mandate"', '"other"', '"other"'),
                    ('"hierarchical_mandate"', '"hierarchical_mandate", true', "Argument count mismatch"),
                    ("Stage.ui.bind_consent_prompt",
                     "Stage.ui.bind_consent_prompt = function() end\nStage.ui.bind_consent_prompt", "is read-only")],
        "receipts": [("subject = info.external_party", "subject = info.external_prty", "'external_prty'"),
                     ("player_slot = slot", "player_slot = info.external_party", "Slot")],
        "beacon": [("ev.outcome", "ev.outcomes", "'outcomes'"),
                   ('"light_beacon", 1', '"forge_lamp", 1', '"forge_lamp"'),
                   ('ev.quest, "light_beacon"', 'ev.objective, "light_beacon"', "'QuestId'"),
                   ("if not Quest.is_active", 'ev.outcome = "failed"\n        if not Quest.is_active', "is read-only"),
                   ('Codex.discover("beacon_diagram")', 'Codex.discover("tower")', '"tower"'),
                   ('World.set_flag("used_diagram", true)', 'World.set_flag("used_diagram", 1)', "'boolean'")],
    }
    scenes = luau_blocks(D2)
    snippets_d35 = examples()
    blocks = {D2: scenes, D35: snippets_d35}
    fixtures = {name: starter(name, blocks=blocks) for name in STARTERS}
    with tempfile.TemporaryDirectory(prefix="sapphire-luau-pilot-") as work:
        runner = [sys.executable, "-ISB", str(m7.D / "tools/luau_check.py")]
        docs = []
        for design, snippets in (
                ("d35", snippets_d35),
                ("d2", scenes),
                ("d37", luau_blocks(m7.design_path("m7-d37-branching-narrative-quests-voice.md")))):
            if not snippets:
                raise ValueError(f"Missing {design} Luau example")
            for n, snippet in enumerate(snippets, start=1):
                path = Path(work) / f"{design}-{n}.luau"
                path.write_text(snippet, encoding="utf-8")
                docs.append(path)
        if __package__:
            from . import luau_check as _lc
        else:
            import luau_check as _lc
        _run_batch = getattr(_lc, "run_batch", None)
        _binary = _lc.build(quiet=True)

        if callable(_run_batch):
            doc_items = [(str(p), p.read_bytes()) for p in docs]
            for p, (rc, _out, err_b) in zip(docs, _run_batch("compile", doc_items, binary=_binary, timeout=60.0)):
                if rc != 0:
                    raise ValueError(f"Compile failed for {p.name}: {err_b.decode('utf-8', errors='replace')}")
        else:
            subprocess.run([*runner, "--compile-only", *docs], check=True)
        runner.append("--pilot")
        paths = [PILOT / "tests" / "abi.luau"]
        if analyzer:
            typecheck(analyzer, paths[0])
            check_signals(analyzer, Path(work), snippets_d35, members)
            check_stage_signals(analyzer, Path(work), members)
        for name, author in fixtures.items():
            path = Path(work) / f"{name}.luau"
            text = assemble(name, author=author)
            path.write_text(text, encoding="utf-8")
            paths.append(path)
            if analyzer:
                typecheck(analyzer, path)
                for n, (before, after, token) in enumerate(negative[name]):
                    changed = assemble(name, author=author, mutation=(before, after))
                    bad = path.with_name(f"invalid-{name}-{n}.luau")
                    bad.write_text(changed, encoding="utf-8")
                    line = next(i for i, (a, b) in enumerate(
                        zip(text.splitlines(), changed.splitlines()), 1) if a != b)
                    if before == "nil :: FactId?":
                        # A bare nil default fails at the later assignment.
                        line = changed.splitlines().index("    state.fact = ev.fact") + 1
                    typecheck(analyzer, bad, expected=(line, token))
        if callable(_run_batch):
            pilot_items = [(str(p), p.read_bytes()) for p in paths]
            out_chunks = []
            for p, (rc, out_b, err_b) in zip(paths, _run_batch("pilot", pilot_items, binary=_binary, timeout=60.0)):
                if rc != 0:
                    raise ValueError(f"Pilot failed for {p.name}: {err_b.decode('utf-8', errors='replace')}")
                out_chunks.append(out_b.decode("utf-8", errors="replace"))
            pilot_stdout = "".join(out_chunks)
        else:
            run = subprocess.run([*runner, *paths], stdout=subprocess.PIPE, text=True, check=True)
            pilot_stdout = run.stdout
        print(pilot_stdout, end="")
        check_results(pilot_stdout)
        count = runtime_controls(runner, Path(work), fixtures)
        print(f"All {count} runtime controls caught the expected failures.")
        if __package__:
            from . import m7_harbor, m7_signal, m7_ward
        else:
            import m7_harbor
            import m7_signal
            import m7_ward
        print(m7_harbor.run(runner=runner, analyzer=analyzer), end="")
        print(m7_signal.run(runner=runner, analyzer=analyzer), end="")
        print(m7_ward.run(runner=runner, analyzer=analyzer), end="")
    if analyzer:
        print(f"Strict typing passed for the ABI probe and {len(fixtures)} examples, "
              f"including {sum(map(len, negative.values()))} expected rejections.")
    else:
        print("Static analysis skipped. Supply --analyzer with the Luau 0.740 luau-analyze binary.")


def print_search(query, result, hints, *, labeled=False):
    if labeled:
        print(f"--find {query!r}")
    for row in result:
        print(f"{row['mode']:6} {', '.join(row['modules']):36} {row['namespace']}")
        if "migration_target" in row:
            print(f"  Migrate {query.strip()} to {row.get('migration_signature', row['migration_target'])}")
            if "migration_note" in row:
                print("  " + row["migration_note"])
        elif "canonical_member" in row:
            print(f"  Luau member {row['canonical_member']}")
        if row.get("starter_sites"):
            example = row["starter_example"]
            label = "v4 migration example · " if row["mode"] == "legacy" else ""
            print(f"  {label}{example['mode'].title()} starter · {example['purpose']}")
            print()
            print(example["text"])
            seen = set()
            for site in row["starter_sites"]:
                if site["starter"] not in seen:
                    print("  --starter {starter}  {source}:{line}:{column}".format(**site))
                    seen.add(site["starter"])
        if "grant_selectors" in row:
            if row["selector_required"]:
                print("  Choose a route for --grants")
            else:
                print(f"  Assuming {row['grant_context']}. For a prompt use the selector below.")
            for selector in row["grant_selectors"]:
                print(f"    '{selector}'")
        print_binding(row)
        if "namespace_mask" in row:
            print(f"  Stage namespace mask {row['namespace_mask']}")
        if "expansion" in row:
            print(f"  {row['grant_context']}(fn) expands to {row['expansion']}")
        if "required_grants" in row and "event" not in row:
            grants = grant_list([f"{grant['namespace']} (bit {grant['bit']})"
                                 for grant in row["required_grants"]])
            print(f"  Required {row['mode'].title()} grants for {row['grant_context']} include {grants}")
        if "event" in row:
            producer = row["producer"]
            needs = row.get("rule_when_grants") or row["required_grants"]
            grants = ", ".join(f"{grant['namespace']} (bit {grant['bit']})" for grant in needs)
            registration = registration_hint(row)
            if "keyed_result" in row:
                print("  " + row["keyed_result"])
                registration = row["event"]
            print(f"  {registration} requires {row['mode'].title()} grants for {grants}")
            if row.get("grant_context", registration) != registration:
                print(f"  Applies to {row['grant_context']}")
            print(f"  Produced by {producer['module']} at {producer['source']}")
            if "event_note" in row:
                print("  " + row["event_note"])
            if row["subscription_bit"] is not None:
                print(f"  Event subscription bit {row['subscription_bit']}")
            print(f"  Events API at {row['source']}")
        elif "declaration" in row or "migration_note" in row or row.get("starter_sites"):
            print("  " + row["source"])
        elif query:
            print("  " + row["description"] + "\n  " + row["source"])
    prefix = f"{query!r}  " if labeled else ""
    if hints:
        print(prefix + "No exact match. Check " + ", ".join(hints) + ".", file=sys.stderr)
    elif not result:
        print(prefix + "No matching domains. Try a shorter term or omit --mode.", file=sys.stderr)


class SingleValue(argparse.Action):
    """Reject a second value instead of silently replacing the first one."""

    def __call__(self, parser, namespace, values, option_string=None):
        if getattr(namespace, self.dest) is not None:
            parser.error(f"supply exactly one {option_string}")
        setattr(namespace, self.dest, values)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--find", action=SingleValue,
                       help="exact member and published starter sites (shortest first), or space-separated domain terms. "
                            "Each starter site carries its own mode. Keyed events include keyed_result restrictions.")
    group.add_argument("--find-many", metavar="QUERY", nargs="+", action=SingleValue,
                       help="run several --find lookups in order on one snapshot. --json returns query/results "
                            "pairs. Exit 1 if any query has no matches.")
    group.add_argument("--members", metavar="OWNER", nargs="+", action=SingleValue,
                       help="browse exact modules (Rule Tx Stage.ui) or namespaces (sapphire.flow). "
                            "Show canonical members, grant selectors, direct starter uses and produced events. "
                            "--json returns an ordered array. Exit 1 for any unmatched owner.")
    group.add_argument("--grants", metavar="NAME", nargs="+", action="extend",
                       help="estimate named calls only with --mode sim or --mode stage. Use exact Luau "
                            "names such as Events.phase :run Ai.set_brain or Stage.ui.bind_target. "
                            "Quote selectors such as 'Stage.ui.bind_target(prompt)'. "
                            "Use --find Stage.input.bind_action to see routes. "
                            "Sim signals assume Rule.when. Stage keys assume Stage.events.when. "
                            "List the key to include its producer. No source analysis or authorization.")
    group.add_argument("--list-starters", action="store_true",
                       help="show typed examples by purpose, optionally filtered by sim, stage, cook or test")
    group.add_argument("--starter", action=SingleValue, choices=ALL_STARTERS, metavar="NAME",
                       help="print a typed example from --list-starters (" + ", ".join(STARTERS) + ")")
    group.add_argument("--check", action="store_true", help="execute reference tests in the pinned Luau VM")
    group.add_argument("--review-surface", action="store_true",
                       help="show proposed D35 discovery digests or full --json review data without updating files")
    group.add_argument("--write-surface", action="store_true",
                       help="regenerate designs/luau/surface.sha256 in canonical sorted order")
    group.add_argument("--check-idl", action="store_true",
                       help="verify 100%% parity across luau_api_idl.toml, D35, surface.sha256 and v5_*.d.luau")
    group.add_argument("--generate-types", action="store_true",
                       help="deterministically generate designs/tools/luau_types/v5_{sim,stage,cook,test}.d.luau")
    group.add_argument("--ai-packs", action="store_true",
                       help="print the size and digest of the 18 AI context packs, each at most 16 KiB")
    group.add_argument("--sarif", metavar="FILE", nargs="+", type=Path,
                       help=f"lint Luau scripts for {len(SAP_DIAGNOSTICS) - len(LINT_UNCHECKED)} of the {len(SAP_DIAGNOSTICS)} SAP rules and emit SARIF 2.1.0 JSON. "
                            "The report lists the rules that only the compiler checks")
    group.add_argument("--check-example", action=SingleValue, choices=STARTERS, metavar="NAME",
                       help="type-check an edited starter without running it. Use the same NAME as --starter")
    parser.add_argument("--package", action="store_true",
                        help="the --sarif files are the whole package: also report a name in after that is none of its L4 kernels")
    parser.add_argument("--source", action=SingleValue, type=Path, help="edited UTF-8 file for --check-example")
    parser.add_argument("--mode", action=SingleValue, choices=["sim", "stage", "cook", "test", "dev", "legacy"])
    parser.add_argument("--api", action=SingleValue, choices=["v4", "v5", "all"],
                        help="select starter API generation for --list-starters (default v4)")
    parser.add_argument("--json", action="store_true", help="structured domain index, grant estimate or starter list")
    parser.add_argument("--analyzer", action=SingleValue, help="Luau 0.740 luau-analyze for --check or --check-example")
    args = parser.parse_args()
    if args.api and not args.list_starters:
        parser.error("--api requires --list-starters")
    if args.mode and args.list_starters and args.mode not in {spec.mode for spec in ALL_STARTERS.values()}:
        parser.error("--list-starters accepts --mode sim, stage, cook or test")
    if args.package and not args.sarif:
        parser.error("--package needs --sarif")
    if args.source and not args.check_example:
        parser.error("--source needs --check-example")
    if args.analyzer and not (args.check or args.check_example):
        parser.error("--analyzer needs --check or --check-example")
    if (args.check or args.check_example or args.starter) and (args.json or args.mode):
        parser.error("--json and --mode apply only to domain searches, --grants and --list-starters")
    if args.check_idl:
        if args.mode:
            parser.error("--check-idl checks all modes")
        try:
            report = check_idl()
        except (ValueError, OSError, KeyError) as error:
            parser.error(f"IDL parity failed: {error}")
        if args.json:
            print(json.dumps(report, indent=2, sort_keys=True))
        else:
            print(f"OK IDL v{report['api_version']}: {report['domains']} domains "
                  f"({report['sim_domains']} sim + {report['stage_domains']} stage), "
                  f"{report['canonical_members']} canonical members, {report['discovery_keys']} discovery keys, "
                  f"{report['sim_events']} sim + {report['stage_events']} stage events, "
                  f"{report['pred_vm_ops']} PredOp8 ops, {report['handle_tags']} Handle64 tags.")
    elif args.generate_types:
        try:
            rendered = generate_types(write=True)
        except (ValueError, OSError, KeyError) as error:
            parser.error(f"type generation failed: {error}")
        for filename, content in rendered.items():
            print(f"Wrote luau_types/{filename} ({len(content.encode('utf-8')):,} bytes)")
    elif args.ai_packs:
        try:
            packs = ai_packs()
        except (ValueError, OSError, KeyError) as error:
            parser.error(f"AI pack generation failed: {error}")
        summary = {k: dict(bytes=len(v), sha256=sha256(v).hexdigest(), cap=AI_PACK_CAP) for k, v in packs.items()}
        if args.json:
            print(json.dumps(summary, indent=2, sort_keys=True))
        else:
            for k, row in summary.items():
                print(f"{k:16} {row['bytes']:5} / {AI_PACK_CAP} B  {row['sha256'][:12]}")
    elif args.sarif:
        sources = []
        for path in args.sarif:
            try:
                sources.append((str(path), path.read_text(encoding="utf-8")))
            except OSError as error:
                parser.error(str(error))
        jobs = set().union(*(l4_job_names(src) for _, src in sources)) if args.package else None
        all_findings = [f for name, src in sources
                        for f in lint_source(src, filename=name, mode=args.mode, package_jobs=jobs)]
        print(json.dumps(format_sarif(all_findings), indent=2))
        if any(f["severity"] == "error" for f in all_findings):
            return 1
    elif args.write_surface:
        try:
            content = write_surface()
        except (ValueError, OSError, KeyError) as error:
            parser.error(f"invalid D35 catalogue: {error}")
        print(f"Wrote {SURFACE.relative_to(m7.D.parent)} ({len(content.splitlines())} groups)")
    elif args.review_surface:
        if args.mode:
            parser.error("--review-surface checks all modes")
        try:
            proposed = surface_records(*_read_inventory({}))
        except (ValueError, OSError, KeyError) as error:
            parser.error(f"invalid D35 catalogue: {error}")
        if args.json:
            print(json.dumps(proposed, sort_keys=True, indent=2))
        else:
            print("\n".join(surface_lines(proposed)))
    elif args.members:
        try:
            reports = browse_members(args.members, args.mode)
        except (OSError, ValueError) as error:
            parser.error(str(error))
        if args.json:
            json.dump(reports, sys.stdout, indent=2, ensure_ascii=False)
            print()
        else:
            print_members(reports)
        if any(not report["owner"] for report in reports):
            return 1
    elif args.grants:
        try:
            report = estimate_grants(args.grants, args.mode)
        except (ValueError, OSError) as error:
            parser.error(str(error))
        if args.json:
            print(json.dumps(report, indent=2, ensure_ascii=False))
        else:
            print_estimate(report)
    elif args.list_starters:
        try:
            api_ver = args.api or "v4"
            if api_ver == "v4":
                rows = list(list_starters(args.mode))
            elif api_ver == "v5":
                rows = list(list_v5_starters(args.mode))
            else:
                rows = [*list_starters(args.mode), *list_v5_starters(args.mode)]
        except (ValueError, OSError) as error:
            parser.error(str(error))
        if args.json:
            print(json.dumps(rows, indent=2, ensure_ascii=False))
        else:
            width = max(len(row["name"]) for row in rows) if rows else max(len(name) for name in STARTERS)
            print(f"{'Starter':{width}} Mode   Purpose")
            for row in rows:
                print(f"{row['name']:{width}} {row['mode']:6} {row['purpose']}")
    elif args.starter:
        try:
            print(starter(args.starter), end="")
        except (ValueError, OSError) as error:
            parser.error(str(error))
    elif args.check_example:
        if __package__:
            from . import m7_edit
        else:
            import m7_edit
        if not args.source or not args.analyzer:
            parser.error("--check-example needs --source and --analyzer")
        try:
            spec = STARTERS[args.check_example]
            m7_edit.check(spec.mode, spec.wrapper, args.source, args.analyzer, author_template(args.check_example))
        except (ValueError, OSError, subprocess.SubprocessError) as error:
            print(error, file=sys.stderr)
            return 1
        print(f"{args.source} passed strict analysis in the {args.check_example} pilot. No script ran.")
    elif args.check:
        try:
            check_pilot(args.analyzer)
        except (ValueError, OSError, RuntimeError, subprocess.SubprocessError) as error:
            parser.error(str(error))
    else:
        try:
            hints = [] if not args.json else None
            reports = _search_reports(args.find_many or [args.find or ""], args.mode, hints)
        except (ValueError, OSError) as error:
            parser.error(str(error))
        if args.json:
            output = reports if args.find_many else reports[0]["results"]
            json.dump(output, sys.stdout, indent=2, ensure_ascii=False)
            print()
        else:
            for report, nearby in zip(reports, hints):
                print_search(report["query"], report["results"], nearby, labeled=bool(args.find_many))
        if any(not report["results"] for report in reports):
            return 1
    return 0


if __name__ == "__main__":
    # Redirected examples and JSON must survive non-UTF-8 shell defaults intact.
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    sys.exit(main())
