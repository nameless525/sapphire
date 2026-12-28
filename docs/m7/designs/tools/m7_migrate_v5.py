#!/usr/bin/env python3
"""Deterministic AST-backed SapphireHostApi v4 -> v5 Luau migration codemod.

Uses m7_needs (Luau 0.740 real C++ parser in --edit mode) so edits operate on AST node
spans. The text of comments and string literals stays the same. A comment between the
steps of a Rule.when chain moves to the line above the new Rule.on call.

A construct that has no exact v5 form stops the migration with a LINE:COLUMN error.
A name that needs a manual change is kept and listed under "warnings".

CLI:
    python3 -ISB designs/tools/m7_migrate_v5.py --source FILE [--out FILE | --diff | --check] [--json]
"""
import argparse
import difflib
from functools import lru_cache
import json
from pathlib import Path
import re
import sys
from typing import Dict, List, Optional, Sequence, Set, Tuple

if __package__:
    from . import m7_api, m7_needs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api
    import m7_needs


# Redirects without an old signature in the IDL. The v4 call and the v5 target take the same arguments.
SAME_CALL = frozenset((
    "Fsm", "Progression.evolve_entity", "Progression.possess_entity", "Query.actors_in_radius",
    "Combat.request_combat_contact", "Stage.narrative.skip_current_line", "Events.coop_action",
    "Stage.narrative.dialogue_turn", "Stage.narrative.vo_fallback_tier",
))

PRIORITY_NAMES = {
    "0": '"early"',
    "1": '"normal"',
    "2": '"late"',
}

# Complete event->domain map (covers all 125 v4 Sim events + 4 v5 Inventory events;
# superseded/augmented dynamically by m7_api.inventory() when available).
V5_EXTRA_EVENTS = {
    "action_pressed": "Coop", "actor_spotted": "Ai", "affordance_claimed": "Ai",
    "affordance_result": "Ai", "anomaly_spotted": "Stealth", "anomaly_triggered": "Arcane",
    "barrier_break": "Fields", "beat": "World", "boss_phase": "Combat",
    "breakthrough": "Actor", "circle_scuffed": "Arcane", "circuit_triggered": "Fields",
    "citizen_born": "Social", "citizen_died": "Social", "condition_changed": "Actor",
    "contract_settled": "Economy", "contraption_state": "Craft", "convoy_arrived": "Economy",
    "coop_action_rpc": "Coop", "coop_ping": "Coop", "coop_resync": "Coop",
    "coop_roster_changed": "Coop", "coop_vote_resolved": "Coop", "coop_vote_started": "Coop",
    "coup_triggered": "Politics", "crisis_escalated": "Politics", "curse_triggered": "Arcane",
    "day_tick": "World", "defeat": "Combat", "dialogue_choice": "Narrative",
    "dialogue_end": "Narrative", "dialogue_start": "Narrative", "director_beat": "Ai",
    "disguise_blown": "Stealth", "dispatch_arrived": "Social", "district_flipped": "Politics",
    "docket_enacted": "Politics", "document_published": "Entity", "dungeon_floor_ready": "Craft",
    "evidence_verdict": "Politics", "evolution": "Actor", "fact_learned": "Social",
    "festival_event": "Living", "field_reaction": "Fields", "fish_hooked": "Craft",
    "fracture": "Physics", "guard_break": "Combat", "harvest": "Economy",
    "heist_alert_changed": "Stealth", "hit": "Combat", "hitch_broken": "Vehicles",
    "ice_breakthrough": "Physics", "item_added": "Inventory", "item_equipped": "Inventory",
    "item_removed": "Inventory", "item_synthesized": "Craft", "item_transferred": "Entity",
    "inventory_full": "Inventory", "joint_break": "Physics", "kuran_cascade": "Politics",
    "lair_invader_escaped": "Living", "loot_rolled": "Craft", "mandate_issued": "Politics",
    "manual_carry_changed": "Entity", "milestone": "Social", "mount_change": "Mounts",
    "mount_result": "Mounts", "move": "Combat", "move_window": "Combat",
    "objective_changed": "Quest", "offer_received": "Social", "org_vote": "Politics",
    "outbreak": "Living", "parry_clash": "Combat", "parry_deflect": "Combat",
    "patron_edict": "Arcane", "pet_event": "Mounts", "phase": "Combat",
    "platform_board": "Vehicles", "platform_leave": "Vehicles", "portal_crossed": "World",
    "projectile_hit": "Combat", "quest_completed": "Quest", "quest_failed": "Quest",
    "quest_started": "Quest", "road_ambush": "Nav", "rollback": "World",
    "scry_detected": "Arcane", "sdf_carved": "Entity", "season_change": "World",
    "sensor_enter": "Physics", "sensor_exit": "Physics", "sensor_witness": "Fields",
    "service_ticket_ordered": "Economy", "shift_complete": "Economy", "skill_check_rolled": "Narrative",
    "social_act": "Social", "sound_heard": "Ai", "spy_caught": "Politics",
    "squad_rout": "Combat", "status_changed": "Combat", "stealth_spotted": "Stealth",
    "storylet_fired": "Living", "summon_rebelled": "Arcane", "tame_complete": "Mounts",
    "tether_broken": "Social", "thermoreg_band": "Actor", "threat_leader_changed": "Combat",
    "threat_stage_changed": "Arcane", "time_volume_thaw": "Arcane", "trade_closed": "Economy",
    "trap_triggered": "Stealth", "traversal_chain": "Vehicles", "trespass": "Stealth",
    "trial_verdict": "Politics", "turn_start": "Combat", "ugc_blueprint_imported": "Ugc",
    "ugc_book_imported": "Ugc", "ugc_pawn_hired": "Ugc", "ugc_pawn_returned": "Ugc",
    "vehicle_enter": "Vehicles", "vehicle_exit": "Vehicles", "vehicle_impact": "Vehicles",
    "vignette_event": "Living", "war_declared": "Politics", "warrant_issued": "Politics",
    "water_entry": "Vehicles", "weather_change": "World", "weld_broken": "Physics",
}


@lru_cache(maxsize=1)
def _idl() -> dict:
    return m7_api.load_idl()


@lru_cache(maxsize=1)
def _idl_tables():
    """Read redirects, namespaces and their order from the IDL.

    Returns (renames, manual, modules, order). `renames` holds the redirects whose arguments
    and results do not change. `manual` holds the others. `modules` maps each module root to
    its namespace and `order` gives the header position of each namespace.
    """
    idl = _idl()
    signatures = {row["name"]: row["signature"] for row in idl["members"]}

    def shape(name):
        inputs, _, result = signatures[name].partition("(")[2].rpartition(") -> ")
        return [part.partition(":")[2].strip() for part in m7_api._split_top_level(inputs)], result

    renames, manual = {}, {}
    for row in idl["redirects"]:
        alias, target = row["alias"], row["target"]
        if not alias[0].isalpha():
            continue  # A chain step such as :do_actions. See _pass_rule_on.
        same = alias in SAME_CALL or alias in signatures and shape(alias) == shape(target)
        (renames if same else manual)[alias] = target
    modules, order = {}, {}
    for row in (*idl["sim_domains"], *idl["stage_domains"]):
        order[row["namespace"]] = len(order)
        modules.update(dict.fromkeys(row["modules"], row["namespace"]))
    for row in idl["members"]:
        parts = row["name"].split(".")
        if len(parts) > 1:
            modules.setdefault(".".join(parts[:2]) if parts[0] == "Stage" and len(parts) > 2 else parts[0], row["domain"])
    return renames, manual, modules, order


def _lines(source: str) -> List[str]:
    """Split only at LF, as Luau does. str.splitlines also splits at U+0085 and U+2028."""
    return re.findall(r"[^\n]*\n|[^\n]+$", source)


_LITERAL = re.compile(
    r"(?P<comment>--\[(?P<c>=*)\[.*?(?:\](?P=c)\]|\Z)|--[^\n]*)"
    r"|\[(?P<s>=*)\[.*?(?:\](?P=s)\]|\Z)"
    r"""|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`""", re.DOTALL)


def _literal_lines(text: str) -> Set[int]:
    """Zero-based numbers of the lines that begin inside a string or a block comment."""
    inside: Set[int] = set()
    for token in _LITERAL.finditer(text):
        first = text.count("\n", 0, token.start())
        inside.update(range(first + 1, first + token[0].count("\n") + 1))
    return inside


class LineIndex:
    """Convert Luau 1-based (line, byte_column) coordinates to UTF-8 byte offsets."""

    def __init__(self, source: str):
        self.source = source
        self.raw = source.encode("utf-8")
        starts = [0]
        pos = 0
        while True:
            idx = self.raw.find(b"\n", pos)
            if idx < 0:
                break
            starts.append(idx + 1)
            pos = idx + 1
        self.line_starts = starts

    def offset(self, line: int, col: int) -> int:
        if line < 1 or line > len(self.line_starts):
            raise ValueError(f"line out of range: {line}")
        return self.line_starts[line - 1] + (col - 1)

    def span(self, node) -> Tuple[int, int]:
        if node.end_line is None or node.end_column is None:
            raise ValueError(f"AST node {node.kind} missing end span")
        return self.offset(node.line, node.column), self.offset(node.end_line, node.end_column)

    def slice_bytes(self, start: int, end: int) -> str:
        return self.raw[start:end].decode("utf-8")

    def slice(self, node) -> str:
        start, end = self.span(node)
        return self.slice_bytes(start, end)


def _apply_edits(source: str, edits: List[Tuple[int, int, str]]) -> str:
    """Apply non-overlapping byte-range edits deterministically from back to front."""
    if not edits:
        return source
    ordered = sorted(edits, key=lambda item: (item[0], item[1]))
    for i in range(1, len(ordered)):
        if ordered[i][0] < ordered[i - 1][1]:
            raise ValueError(f"overlapping AST edits: {ordered[i - 1]} vs {ordered[i]}")
    buf = bytearray(source.encode("utf-8"))
    for start, end, repl in reversed(ordered):
        buf[start:end] = repl.encode("utf-8")
    return buf.decode("utf-8")


def _parse_ast(source: str, binary=None):
    """Parse with m7_needs real Luau 0.740 parser, handling line-3 --@grants compatibly."""
    try:
        return m7_needs.parse(source, binary=binary, edit=True)
    except ValueError as err:
        if "keep directives in the two line header" not in str(err):
            raise
        lines = _lines(source)
        masked = []
        changed = False
        for idx, line in enumerate(lines):
            if idx >= 2 and line.startswith("--@grants"):
                # Exact same byte length (9 bytes) so every line/col coordinate stays 1:1!
                masked.append("-- grants" + line[9:])
                changed = True
            else:
                masked.append(line)
        if not changed:
            raise
        return m7_needs.parse("".join(masked), binary=binary, edit=True)


def _walk(node):
    """Pre-order traversal over AST expression nodes (including interleaved bodies)."""
    yield node
    children = getattr(node, "body", None) if hasattr(node, "body") else node.children
    for child in children:
        yield from _walk(child)


def _walk_exprs(node):
    """Pre-order traversal over expression children only."""
    yield node
    for child in node.children:
        yield from _walk_exprs(child)


def _safe_inventory():
    """Load live m7_api.inventory() when synchronized, falling back cleanly during mid-wave edits."""
    try:
        return m7_api.inventory()
    except ValueError:
        return None


def _event_domain_map(index) -> Dict[str, str]:
    mapping = dict(V5_EXTRA_EVENTS)
    if index is None:
        return mapping
    _, members = index
    for key, row in members.items():
        if "event" in row and key.startswith("events."):
            ev_name = row["event"].split(".", 1)[1]
            producer_mod = row["producer"]["module"]
            mapping[ev_name] = producer_mod
    return mapping


def _pass_renames(source: str, binary, event_domains: Dict[str, str], transforms: List[str],
                  warnings: List[dict]) -> str:
    """Pass 1: Apply the IDL redirects and rename flat Events.<sig> -> Events.<Domain>.<sig>.

    This pass runs first, so each warning has its position in the input file.
    """
    renames, manual, _, _ = _idl_tables()
    root = _parse_ast(source, binary=binary)

    def warn(node, message):
        warnings.append({"line": node.line, "column": node.column, "message": message})

    li = LineIndex(source)
    edits: List[Tuple[int, int, str]] = []
    covered: List[Tuple[int, int]] = []

    def is_covered(start: int, end: int) -> bool:
        for c0, c1 in covered:
            if start >= c0 and end <= c1:
                return True
        return False

    # Visit outer field expressions first so Events.Combat.phase is recognized before Events.Combat.
    for node in _walk_exprs(root):
        if node.kind not in ("field", "global"):
            continue
        path = node.path()
        if not path:
            continue
        start, end = li.span(node)
        if is_covered(start, end):
            continue

        if path in ("Timer.after", "Timer.every"):
            warn(node, f"{path} takes a closure. Convert it to Timer.define and Timer.arm by hand")
        if path in manual:
            warn(node, f"{path} is deprecated. Change the call to {manual[path]} by hand, because the arguments or results differ")
        base = next((old for old in renames if path == old or path.startswith(old + ".")), None)
        if base is not None and not (base.startswith("Events.") or renames[base].startswith("Events.")):
            target = renames[base] + path[len(base):]
            edits.append((start, end, target))
            covered.append((start, end))
            transforms.append(f"rename:{path}->{target}")
            continue
        if base is not None:
            path = renames[base]  # The domain is added below.

        parts = path.split(".")
        if len(parts) == 3 and parts[0] == "Events":
            # Already hierarchical Events.<Domain>.<sig>: mark covered so inner Events.<Domain> is untouched.
            covered.append((start, end))
            continue
        if len(parts) == 2 and parts[0] == "Events":
            sig = parts[1]
            domain = event_domains.get(sig)
            if domain:
                target = f"Events.{domain}.{sig}"
                edits.append((start, end, target))
                covered.append((start, end))
                transforms.append(f"event:{node.path()}->{target}")

    return _apply_edits(source, edits)


def _unwrap_simple(node):
    while node.kind in ("group", "cast", "minus"):
        node = node.children[0]
    return node


def _string_literal_key(node, li: LineIndex) -> Optional[str]:
    node = _unwrap_simple(node)
    if node.kind != "string":
        return None
    raw = li.slice(node).strip()
    if len(raw) >= 2 and raw[0] in ("'", '"') and raw[-1] == raw[0]:
        return raw[1:-1]
    return node.token or None


def _is_number_expr(node) -> bool:
    return _unwrap_simple(node).kind == "number"


def _is_bool_expr(node) -> bool:
    return _unwrap_simple(node).kind == "boolean"


_COMPARE = ("<", ">", "<=", ">=")
_ARITHMETIC = ("+", "-", "*", "/", "//", "%", "^")


def _operator(node, li: LineIndex) -> str:
    """Read a binary operator from the source. The parser names only a few of them."""
    left, right = node.children
    return _LITERAL.sub(" ", li.slice_bytes(li.span(left)[1], li.span(right)[0])).strip()


def _written_kind(node, li: LineIndex) -> Optional[str]:
    """Classify a value given to World.set_flag. None means that the source does not show it."""
    while node.kind in ("group", "cast"):
        node = node.children[0]
    if node.kind in ("number", "minus", "divide"):
        return "number"
    if node.kind in ("boolean", "not", "equal", "unequal"):
        return "boolean"
    if node.kind == "call":
        return _results().get(node.children[0].path())
    if node.kind == "choice":
        yes, no = (_written_kind(arm, li) for arm in node.children[1:])
        return yes if yes == no else None
    if node.kind == "other" and len(node.children) == 2:
        operator = _operator(node, li)
        if operator in _COMPARE:
            return "boolean"
        if operator in _ARITHMETIC:
            return "number"
    return None


def _is_v5(source: str, binary, index) -> bool:
    """True when the file already uses Rule.on, a domain event name or a name that v4 does not have."""
    members = index[1] if index is not None else {}
    paths = {node.path() for node in _walk_exprs(_parse_ast(source, binary=binary)) if node.kind == "field"} - {None}
    return any(path == "Rule.on" or re.fullmatch(r"Events\.[A-Z]\w*\.\w+", path) or m7_needs.v5_only(path, members)
               for path in paths)


def _pass_world_counters(source: str, binary, transforms: List[str], *, v5: bool = False) -> str:
    """Pass 2: Convert integer World.flag / World.set_flag to World.counter / World.set_counter.

    One key has one store in v5. Stop when the source uses a key as both a number and a
    boolean, or writes a value whose kind it does not show. World.set_flag only accepts a
    boolean in v5, so the second check does not apply to a file that is already v5.
    """
    root = _parse_ast(source, binary=binary)
    li = LineIndex(source)
    parents = {id(child): node for node in _walk_exprs(root) for child in node.children}

    def read_kind(call) -> Optional[str]:
        node, parent = call, parents.get(id(call))
        while parent is not None and parent.kind in ("group", "cast"):
            node, parent = parent, parents.get(id(parent))
        if node.condition or parent is not None and parent.kind == "not":
            return "boolean"
        if parent is None or len(parent.children) != 2:
            return "number" if parent is not None and parent.kind == "minus" else None
        left, right = parent.children
        other = right if left is node else left
        if parent.kind in ("equal", "unequal"):
            return "number" if _is_number_expr(other) else "boolean" if _is_bool_expr(other) else None
        if parent.kind == "divide":
            return "number"
        if parent.kind == "other":
            operator = _operator(parent, li)
            if operator in _COMPARE or operator in _ARITHMETIC:
                return "number"
            if operator == "or" and left is node and _is_number_expr(right):
                return "number"  # `World.flag(key) or 0` gives a missing number its default.
            if operator in ("and", "or"):
                return "boolean"
        return None

    # 1. Collect each read and write as (call, key, kind, v5 name).
    uses = []
    for node in _walk_exprs(root):
        if node.kind not in ("call", "statement"):
            continue
        path, args = node.children[0].path(), node.children[1:]
        if path == "World.flag" and len(args) == 1:
            uses.append((node, _string_literal_key(args[0], li), read_kind(node), "counter"))
        elif path == "World.set_flag" and len(args) == 2:
            uses.append((node, _string_literal_key(args[0], li), _written_kind(args[1], li), "set_counter"))

    # 2. Give each literal key one kind. A computed key is judged at its own call.
    kinds: Dict[str, str] = {}
    for node, key, kind, _ in uses:
        if key is not None and kind is not None and kinds.setdefault(key, kind) != kind:
            raise ValueError(f'{node.line}:{node.column}: World flag "{key}" is used as both a number and a boolean. '
                             "Split it into a counter and a flag before migrating")
    edits: List[Tuple[int, int, str]] = []
    for node, key, kind, name in uses:
        kind = kind or kinds.get(key)
        if kind is None and name == "set_counter" and not v5:
            raise ValueError(f"{node.line}:{node.column}: cannot tell whether this World.set_flag value is a number or a "
                             "boolean. Use World.set_counter for a number, or write a boolean expression before migrating")
        if kind == "number":
            start, end = li.span(node.children[0])
            edits.append((start, end, "World." + name))
            transforms.append(f"world_counter:{'flag' if name == 'counter' else 'set_flag'}({key or '?'})")
    return _apply_edits(source, edits)


def _pass_bitmask64(source: str, binary, transforms: List[str]) -> str:
    """Pass 3: Convert `local lo, hi = expr:to_mask64()` to `local mask = expr:to_mask64()`.

    v5 has no separate halves, so each later use must be an adjacent (lo, hi) argument pair.
    """
    root = _parse_ast(source, binary=binary)
    li = LineIndex(source)
    edits: List[Tuple[int, int, str]] = []
    pairs: Dict[Tuple[str, str], str] = {}  # Binding identities -> new local name.
    names: Dict[Tuple[str, str], str] = {}  # Old local names -> new local name.
    taken = set(re.findall(r"[A-Za-z_]\w*", source))

    # Locate every `to_mask64()` call that initializes a pair of locals.
    for node in _walk_exprs(root):
        if node.kind not in ("call", "statement"):
            continue
        callee = node.children[0]
        if callee.kind not in ("method", "field") or callee.token != "to_mask64":
            continue
        call_start, _ = li.span(node)
        before = li.slice_bytes(0, call_start)
        match = re.search(r"\blocal\s+([A-Za-z_]\w*)\s*,\s*([A-Za-z_]\w*)\s*=\s*\Z", before)
        if not match:
            if re.search(r"(?:\blocal\s[^;=()]*|[\w\]]\s*),[^;=()]*=\s*\Z", before):
                raise ValueError(f"{node.line}:{node.column}: assign to_mask64() to two plain locals before migrating")
            continue
        lo, hi = (_binding_at(li, before[:match.start(i)]) for i in (1, 2))
        if node.binding != lo:
            raise ValueError(f"{node.line}:{node.column}: assign to_mask64() to two plain locals before migrating")
        var_lo, var_hi = match.groups()
        target = names.get((var_lo, var_hi))
        if target is None:
            if var_lo.endswith("_lo") and var_hi == var_lo[:-3] + "_hi" and len(var_lo) > 3:
                target = var_lo[:-3]
            else:
                target = "mask" if var_lo == "lo" else var_lo + "_mask"
            stem, count = target, 2
            while target in taken:
                target, count = f"{stem}_{count}", count + 1
            taken.add(target)
            names[var_lo, var_hi] = target
        edits.append((len(before[:match.start(1)].encode("utf-8")), len(before[:match.end(2)].encode("utf-8")), target))
        pairs[lo, hi] = target
        transforms.append(f"bitmask64:{var_lo},{var_hi}->{target}")

    if not edits:
        return source

    halves = {half for pair in pairs for half in pair}
    joined = set()
    for node in _walk_exprs(root):
        if node.kind not in ("call", "statement"):
            continue
        args = node.children[1:]
        for a, b in zip(args, args[1:]):
            target = pairs.get((a.token, b.token)) if a.kind == b.kind == "local" else None
            if target:
                edits.append((li.span(a)[0], li.span(b)[1], target))
                joined.update((id(a), id(b)))
    for node in _walk_exprs(root):
        if node.kind in ("local", "local_write") and node.token in halves and id(node) not in joined:
            raise ValueError(f"{node.line}:{node.column}: v5 has no separate halves of a to_mask64() mask. "
                             "Pass both halves together or use BitMask functions before migrating")
    return _apply_edits(source, edits)


def _binding_at(li: LineIndex, before: str) -> str:
    """The parser names a local by the zero-based line and byte column of its declaration."""
    offset = len(before.encode("utf-8"))
    line = li.raw.count(b"\n", 0, offset)
    return f"{line}_{offset - li.line_starts[line]}"


@lru_cache(maxsize=1)
def _results() -> Dict[str, str]:
    """Host members that return exactly one number or one boolean."""
    rows = ((row["name"], row["signature"].rpartition(") -> ")[2]) for row in _idl()["members"])
    return {name: result for name, result in rows if result in ("number", "boolean")}


@lru_cache(maxsize=1)
def _fallible() -> frozenset:
    """Host members that return SapphireError?, alone or as the last result."""
    return frozenset(row["name"] for row in _idl()["members"]
                     if row["signature"].rpartition(") -> ")[2].rstrip(")").endswith("SapphireError?"))


def _relies_on_errors(fn_node, li: LineIndex, callbacks, seen=None, *, nested=False, checked=()) -> bool:
    """True unless every command result in this body is ignored or only stops the handler.

    v5 rolls the whole handler back after an error. Code that recovers, continues or passes
    the error on needs `atomic = false` to keep its earlier commands.
    """
    seen = set() if seen is None else seen
    if id(fn_node) in seen:
        return False
    seen.add(id(fn_node))
    body = list(fn_node.body)
    settled = set(checked)
    for i, node in enumerate(body[:-1]):
        if not node.condition or body[i + 1].kind != "split" or body[i + 1].token != "condition":
            continue
        # Reduce the test to one call or local, and note which arm runs after an error.
        test, on_error = node, True
        while True:
            if test.kind in ("group", "cast"):
                test = test.children[0]
            elif test.kind == "not":
                test, on_error = test.children[0], not on_error
            elif test.kind in ("equal", "unequal") and test.children[1].kind == "nil":
                test, on_error = test.children[0], on_error == (test.kind == "unequal")
            else:
                break
        call = test
        if test.kind == "local":
            call = body[i - 1] if i else node
            if call.kind not in ("call", "statement") or not call.binding:
                continue
            before = li.slice_bytes(0, li.span(call)[0])
            local = re.search(r"\blocal\s+(?:[A-Za-z_]\w*\s*,\s*)?([A-Za-z_]\w*)\s*=\s*\Z", before)
            uses = sum(n.kind in ("local", "local_write") and n.token == test.token for n in _walk_exprs(fn_node))
            if not local or _binding_at(li, before[:local.start(1)]) != test.token or uses != 1:
                continue
        if call.kind not in ("call", "statement") or call.children[0].path() not in _fallible():
            continue
        depth, arms = 1, [[]]
        for item in body[i + 2:]:
            depth += (item.kind == "split") - (item.kind == "join")
            if not depth:
                break
            if item.kind == "alternative" and depth == 1:
                arms.append([])
            else:
                arms[-1].append(item)
        arm = arms[0] if on_error else arms[1]
        if [item.kind for item in arm] == ["return"] and not arm[0].token and not nested:
            settled.add(id(call))
    for node in body:
        for inner in _walk_body(node):
            if inner.kind in ("function", "local_function"):
                if _relies_on_errors(inner, li, callbacks, seen, nested=True, checked=checked):
                    return True
            elif inner.kind in ("call", "statement"):
                callee = inner.children[0]
                if callee.path() in ("Tx.run", "pcall", "xpcall"):
                    return True
                if callee.kind == "local":
                    target = callbacks.resolve(callee)
                    if target is None or _relies_on_errors(target, li, callbacks, seen, nested=True):
                        return True
                discarded = inner.kind == "statement" or inner.token == "discarded"
                if callee.path() in _fallible() and not discarded and id(inner) not in settled:
                    return True
    return False


def _walk_body(node):
    """Walk one statement. Yield a nested function, but not its content."""
    yield node
    if node.kind not in ("function", "local_function"):
        for child in node.children:
            yield from _walk_body(child)


def _strip_trivial_err_guards(fn_node, li: LineIndex, base_indent: str, callbacks) -> Tuple[str, bool, int]:
    """Inspect a Rule handler body.

    Returns (cleaned_fn_source, relies_on_errors, guards_dropped).
    - If the entire body is `local err = Tx.run(function(tx) ... end); if err then return end`
      and each line can move without loss, unwraps `Tx.run` and strips `tx:check(...)`,
      because Rule.on is atomic by default. Any other Tx.run stays and needs atomic = false.
    - Otherwise drops each `if err then return end` directly after its command, but only when
      no other code in the handler uses a command error.
    """
    fn_start, fn_end = li.span(fn_node)
    fn_text = li.slice_bytes(fn_start, fn_end)
    body_nodes = list(fn_node.body)

    # Check if the handler body is a single `local err = Tx.run(function(tx) ... end); if err then return end`.
    if (len(body_nodes) >= 6
            and body_nodes[0].kind == "call"
            and body_nodes[0].children[0].path() == "Tx.run"
            and body_nodes[0].binding
            and len(body_nodes[0].children) == 2
            and body_nodes[0].children[1].kind == "function"):
        tx_call = body_nodes[0]
        tx_binding = tx_call.binding
        # Verify the remaining nodes are ONLY `if err then return end` (exact 5-node marker pattern).
        tail = body_nodes[1:]
        if (len(tail) == 5
                and tail[0].kind == "local" and tail[0].token == tx_binding and tail[0].condition
                and tail[1].kind == "split" and tail[1].token == "condition"
                and tail[2].kind == "return"
                and tail[3].kind == "alternative"
                and tail[4].kind == "join"):
            tx_fn = tx_call.children[1]
            tx_param = tx_fn.token
            # Extract lines inside tx_fn and unwrap `tx:check(inner)` -> `inner`.
            inner_edits: List[Tuple[int, int, str]] = []
            for child in _walk_exprs(tx_fn):
                if child.kind in ("call", "statement") and len(child.children) == 2:
                    m = child.children[0]
                    if (m.kind == "method" and m.token == "check"
                            and m.children[0].kind == "local" and m.children[0].token == tx_param):
                        c_start, c_end = li.span(child)
                        arg_src = li.slice(child.children[1])
                        inner_edits.append((c_start, c_end, arg_src))
            tx_start, tx_end = li.span(tx_fn)
            # Keep Tx.run unless every line can move and tx only occurs in `tx:check(command)` statements.
            raw_tx = li.slice_bytes(tx_start, tx_end).split("\n")
            head = li.slice_bytes(fn_start, max(fn_start, li.line_starts[tx_call.line - 1]))
            rest = li.slice_bytes(tx_end, fn_end)
            tx_uses = sum(n.kind == "local" and n.token == tx_param for n in _walk_exprs(tx_fn))
            checks = [n for n in tx_fn.body if (n.kind == "statement" or n.kind == "call" and n.token == "discarded")
                      and len(n.children) == 2 and n.children[0].kind == "method" and n.children[0].token == "check"
                      and n.children[0].children[0].kind == "local" and n.children[0].children[0].token == tx_param
                      and n.children[1].kind == "call"]
            commands = {id(n.children[1]) for n in checks}
            stray = any(n.kind in ("call", "statement") and id(n) not in commands
                        and (n.children[0].path() in _fallible() or n.children[0].path() == "Tx.run"
                             or n.children[0].kind == "local")
                        for n in _walk_exprs(tx_fn))
            if (len(raw_tx) < 3 or not re.fullmatch(r"function\s*\(\s*\w+[^()]*\)[ \t]*", raw_tx[0])
                    or raw_tx[-1].strip(" \t") != "end"
                    or not re.fullmatch(r"function\s*\([^()]*\)[ \t]*\n", head)
                    or not re.fullmatch(r"\)\s*;?\s*if\s+\w+\s+then\s+return;?\s+end\s*end", rest)
                    or stray or len(checks) != tx_uses or len(inner_edits) != tx_uses):
                return fn_text, True, 0
            # Apply inner edits relative to tx_fn span
            rel_edits = [(s - tx_start, e - tx_start, r) for s, e, r in inner_edits]
            tx_text = _apply_edits(li.slice_bytes(tx_start, tx_end), rel_edits)
            # Extract header of outer fn_node (`function(ev)` or `function()`)
            header_end = fn_text.find("\n")
            header_line = fn_text[:header_end] if header_end >= 0 else fn_text
            # Extract inner body lines of tx_text (between first newline and last `end`)
            inner_lines = tx_text.split("\n")[1:-1]
            literal = {i - 1 for i in _literal_lines(tx_text)}
            # Re-indent inner lines to base_indent + 4 spaces
            body_indent = base_indent + "    "
            dedented = []
            non_empty = [ln for i, ln in enumerate(inner_lines) if i not in literal and ln.strip(" \t")]
            min_ws = min((len(ln) - len(ln.lstrip(" \t")) for ln in non_empty), default=0)
            for i, ln in enumerate(inner_lines):
                if i in literal:
                    dedented.append(ln)
                elif ln.strip(" \t"):
                    dedented.append(body_indent + ln[min_ws:])
                else:
                    dedented.append("")
            rebuilt = header_line + "\n" + "\n".join(dedented) + "\n" + base_indent + "end"
            return rebuilt, False, 1

    # Otherwise inspect individual `local err = <call>; if err then ... end` pairs in body_nodes.
    if _relies_on_errors(fn_node, li, callbacks):
        return fn_text, True, 0

    trivial_pairs: List[Tuple[object, object]] = []
    i = 0
    while i < len(body_nodes):
        node = body_nodes[i]
        if node.kind == "call" and node.binding and node.token == "tested":
            bind_id = node.binding
            # Look immediately ahead for: local(bind_id, condition), split, ..., alternative, ..., join
            if (i + 5 < len(body_nodes)
                    and body_nodes[i + 1].kind == "local"
                    and body_nodes[i + 1].token == bind_id
                    and body_nodes[i + 1].condition
                    and body_nodes[i + 2].kind == "split"
                    and body_nodes[i + 2].token == "condition"):
                # Scan to matching join
                depth = 1
                j = i + 3
                alt_idx = -1
                while j < len(body_nodes) and depth > 0:
                    if body_nodes[j].kind == "split":
                        depth += 1
                    elif body_nodes[j].kind == "join":
                        depth -= 1
                        if depth == 0:
                            break
                    elif body_nodes[j].kind == "alternative" and depth == 1:
                        alt_idx = j
                    j += 1
                then_nodes = body_nodes[i + 3:alt_idx] if alt_idx >= 0 else []
                else_nodes = body_nodes[alt_idx + 1:j] if alt_idx >= 0 else []
                if [n.kind for n in then_nodes] == ["return"] and not then_nodes[0].token and not else_nodes:
                    trivial_pairs.append((node, body_nodes[j]))
                    i = j + 1
                    continue
        i += 1

    if not trivial_pairs:
        return fn_text, False, 0

    # Replace each trivial `local err = <call>\n<indent>if err then return end` with bare `<call>`.
    edits: List[Tuple[int, int, str]] = []
    for call_node, join_node in trivial_pairs:
        call_start, call_end = li.span(call_node)
        line_start = li.line_starts[call_node.line - 1]
        prefix = li.slice_bytes(line_start, call_start)
        m = re.match(r"^([ \t]*)local\s+[A-Za-z_]\w*\s*=\s*$", prefix)
        if not m:
            continue
        indent = m.group(1)
        tail_chunk = li.slice_bytes(call_end, fn_end)
        guard_match = re.match(
            r"^[ \t]*\n[ \t]*if[ \t]+[A-Za-z_]\w*[ \t]+then\s+return\s+end",
            tail_chunk,
        )
        if not guard_match:
            continue
        guard_end = call_end + len(guard_match.group(0).encode("utf-8"))
        call_src = li.slice_bytes(call_start, call_end)
        edits.append((line_start - fn_start, guard_end - fn_start, indent + call_src))

    if not edits:
        return fn_text, False, 0
    return _apply_edits(fn_text, edits), False, len(edits)


def _reindent_block(block: str, target_indent: str) -> str:
    """Re-indent a multi-line Luau expression to `target_indent`.

    Lines that begin inside a string or a block comment keep every byte.
    """
    lines = block.split("\n")
    if len(lines) <= 1:
        return block.strip()
    literal = _literal_lines(block)
    rest = [(ln, i in literal) for i, ln in enumerate(lines[1:], 1)]
    # Determine the closing line's indentation (usually `end`) as the block's original base indent.
    last_non_empty = next((ln for ln, fixed in reversed(rest) if not fixed and ln.strip(" \t")), "")
    orig_base = len(last_non_empty) - len(last_non_empty.lstrip(" \t"))
    out = [lines[0].lstrip(" \t")]
    for ln, fixed in rest:
        if fixed:
            out.append(ln)
        elif not ln.strip(" \t"):
            out.append("")
        else:
            code = ln.lstrip(" \t")
            out.append(target_indent + ln[orig_base:len(ln) - len(code)] + code)
    return "\n".join(out)


@lru_cache(maxsize=1)
def _payload_fields() -> Dict[str, frozenset]:
    """Payload field names of each Sim event, under its flat and its domain name."""
    out = {}
    for row in _idl()["events"]:
        names = frozenset(field.partition(":")[0].strip() for field in row["payload_fields"])
        out[row["name"]] = out[row["domain_alias"]] = names
    return out


def _fold_filter(record, li: LineIndex, signal: str) -> Tuple[Optional[str], List[Tuple[str, str]]]:
    """Split a literal v4 filter into the Rule.on key and payload comparisons for `where`."""
    key, tests = None, []
    for name_node, value in zip(record.children[::2], record.children[1::2]):
        name = name_node.token if name_node.kind == "string" else None
        if name == "key":
            key = li.slice(value).strip()
        elif (name and value.kind in ("string", "number", "boolean", "minus")
              and name in _payload_fields().get(signal, ())):
            tests.append((name, li.slice(value).strip()))
        else:
            raise ValueError(f"{name_node.line}:{name_node.column}: use a literal filter record before migrating")
    return key, tests


def _where_source(where_node, tests, li: LineIndex, indent: str) -> str:
    """Join payload comparisons with the author's predicate, without a nested function."""
    if not tests:
        return _reindent_block(li.slice(where_node), indent)
    if where_node is None:
        return f"function(ev) return {' and '.join(f'ev.{name} == {value}' for name, value in tests)} end"
    if where_node.kind == "local":
        checks = " and ".join(f"ev.{name} == {value}" for name, value in tests)
        return f"function(ev) return {checks} and {li.slice(where_node).strip()}(ev) end"
    match = re.fullmatch(r"function\s*\(\s*(\w+)[^()]*\)\s*return\b(.*)\bend", li.slice(where_node), re.DOTALL)
    if (not match or "--" in match[2] or "\n" in match[2].strip() or any(
            node.kind in ("split", "loop", "local_write", "write") for node in where_node.body)
            or sum(node.kind == "return" for node in where_node.body) != 1):
        raise ValueError(f"{where_node.line}:{where_node.column}: move the filter fields into this predicate before migrating")
    checks = " and ".join(f"{match[1]}.{name} == {value}" for name, value in tests)
    return f"function({match[1]}) return {checks} and ({match[2].strip().rstrip(';').rstrip()}) end"


def _pass_rule_on(source: str, binary, transforms: List[str]) -> Tuple[str, int]:
    """Pass 4: Convert Rule.when(...)...:run(fn) -> Rule.on(Events.<Domain>.<sig>, opts, fn). A rule without options gets {}."""
    root = _parse_ast(source, binary=binary)
    li = LineIndex(source)
    comments = [token.span() for token in _LITERAL.finditer(source) if token["comment"]]
    comments = [(len(source[:a].encode("utf-8")), len(source[:b].encode("utf-8"))) for a, b in comments]
    edits: List[Tuple[int, int, str]] = []
    rules_migrated = 0

    for node in _walk_exprs(root):
        if node.kind not in ("statement", "call"):
            continue
        base_name, steps = m7_needs.chain(node)
        if base_name != "Rule.when" or not steps:
            continue
        if steps[0] != "run":
            if node.kind == "statement" or node.token == "discarded":
                raise ValueError(f"{node.line}:{node.column}: finish this Rule.when chain with :run(handler) before migrating")
            continue

        # Walk the method chain outer->inner collecting all arguments.
        cur = node
        chain_items = []
        while cur.kind in ("statement", "call") and cur.children[0].kind == "method":
            method_node = cur.children[0]
            chain_items.append((method_node.token, cur.children[1:]))
            cur = method_node.children[0]
        # Now `cur` is the innermost `Rule.when(signal, filter?)` call.
        when_args = cur.children[1:]
        if not when_args:
            continue
        signal_src = li.slice(when_args[0]).strip()
        key_src, tests = None, []
        if len(when_args) >= 2:
            if when_args[1].kind != "record":
                raise ValueError(f"{when_args[1].line}:{when_args[1].column}: use a literal filter record before migrating")
            key_src, tests = _fold_filter(when_args[1], li, signal_src)

        where_node = None
        cooldown_src = None
        priority_src = None
        confirmed_only = False
        has_atomic = False
        handler_node = None

        for step_name, step_args in reversed(chain_items):
            if step_name == "where" and step_args:
                where_node = step_args[0]
            elif step_name == "cooldown" and step_args:
                cooldown_src = li.slice(step_args[0]).strip()
            elif step_name == "priority" and step_args:
                raw_p = li.slice(step_args[0]).strip()
                priority_src = PRIORITY_NAMES.get(raw_p, raw_p)
            elif step_name == "confirmed_only":
                confirmed_only = True
            elif step_name == "atomic":
                has_atomic = True
            elif step_name == "run" and step_args:
                handler_node = step_args[0]

        if handler_node is None:
            continue

        stmt_start, stmt_end = li.span(node)
        line_start = li.line_starts[node.line - 1]
        base_indent = li.slice_bytes(line_start, stmt_start)
        if base_indent.strip():
            base_indent = ""

        # Clean handler body & detect explicit non-atomic error handling.
        if handler_node.kind == "function":
            cleaned_handler, has_custom_err, guards_dropped = _strip_trivial_err_guards(
                handler_node, li, base_indent, root.callbacks
            )
            cleaned_handler = _reindent_block(cleaned_handler, base_indent)
            if guards_dropped:
                transforms.append(f"drop_redundant_guard:{guards_dropped}")
        else:
            cleaned_handler = li.slice(handler_node).strip()
            handler = root.callbacks.resolve(handler_node)
            has_custom_err = handler is None or _relies_on_errors(handler, li, root.callbacks)

        # Assemble ordered option entries for Rule.on.
        opt_entries: List[str] = []
        if key_src is not None:
            opt_entries.append(f"key = {key_src}")
        if where_node is not None or tests:
            opt_entries.append(f"where = {_where_source(where_node, tests, li, base_indent + '    ')}")
        if cooldown_src is not None:
            opt_entries.append(f"cooldown = {cooldown_src}")
        if priority_src is not None:
            opt_entries.append(f"priority = {priority_src}")
        if confirmed_only:
            opt_entries.append("confirmed_only = true")
        if not has_atomic and has_custom_err:
            opt_entries.append("atomic = false")

        # A comment inside an argument moves with that argument. Keep the others above the call.
        kept = [li.span(arg) for _, step_args in chain_items for arg in step_args] + [li.span(when_args[0])]
        if len(when_args) >= 2:
            kept += [li.span(value) for value in when_args[1].children[1::2]]
        moved = [li.slice_bytes(a, b) for a, b in comments if stmt_start <= a < stmt_end
                 and not any(c <= a < d for c, d in kept)]

        if not opt_entries:
            replacement = f"Rule.on({signal_src}, {{}}, {cleaned_handler})"
        else:
            field_indent = base_indent + "    "
            formatted_opts = ",\n".join(f"{field_indent}{entry}" for entry in opt_entries)
            replacement = f"Rule.on({signal_src}, {{\n{formatted_opts},\n{base_indent}}}, {cleaned_handler})"

        replacement = "".join(comment + "\n" + base_indent for comment in moved) + replacement
        edits.append((stmt_start, stmt_end, replacement))
        rules_migrated += 1
        transforms.append(f"rule_on:{signal_src}")

    return _apply_edits(source, edits), rules_migrated


def _detect_mode(source: str) -> str:
    for line in source.split("\n")[:4]:
        s = line.strip()
        if s in ("--@sim", "--@stage", "--@cook", "--@test"):
            return s[3:]
    return "sim"


def _compute_grants(source: str, mode: str, binary, index, *, v5: bool = False) -> List[str]:
    """Collect the namespaces that the calls in a file need, in IDL bit order.

    A v4 Entity.pos call also gets the grant for an Actor receiver. A v5 file declares
    that grant itself, because its receiver can be a RigidBody.
    """
    root = _parse_ast(source, binary=binary)
    li = LineIndex(source)
    members = index[1] if index is not None else {}
    _, _, modules, order = _idl_tables()
    needs, _, event_needs, _ = m7_api._lint_index()
    grants: Set[str] = set()
    v4_members: Set[str] = set()
    by_receiver = {row["name"] for row in _idl()["members"] if row.get("receiver_grants")}

    # Collect routed Stage.input.bind_action(key, { op = "..." }) selectors from call AST nodes.
    routed_stage_calls: Dict[int, str] = {}
    for node in _walk_exprs(root):
        if node.kind in ("call", "statement") and len(node.children) >= 3 and node.children[2].kind == "record":
            callee, _, rec = node.children[:3]
            if callee.path() == "Stage.input.bind_action":
                for k_node, v_node in zip(rec.children[::2], rec.children[1::2]):
                    if (_string_literal_key(k_node, li) or k_node.token) == "op":
                        op_val = _string_literal_key(v_node, li)
                        if op_val:
                            routed_stage_calls[id(callee)] = f"Stage.input.bind_action({op_val})"

    for node in _walk_exprs(root):
        path = node.path() if node.kind in ("field", "global") else None
        if not path or path == "Stage.IS_DEV":
            continue
        parts = path.split(".")
        if needs.get(path) or path.startswith("KernelMath.noise_"):
            grants.update(needs.get(path, ()))
        elif path in event_needs:
            grants.update(event_needs[path])
            if mode != "stage":
                grants.add("sapphire.events")
        elif len(parts) > 1:  # Also Define and Test, whose IDL rows name no grant.
            namespace = modules.get(".".join(parts[:2]) if parts[0] == "Stage" else parts[0])
            if namespace:
                grants.add(namespace)
        # D35 lists more grants than the IDL for some v4 contexts, such as a routed action.
        name = routed_stage_calls.get(id(node), path)
        if path in event_needs and mode == "sim":
            name = f"Events.{parts[-1]}"
        row = members.get(name.casefold())
        if row and row["mode"] == mode and name in (row["canonical_member"], row.get("grant_context")):
            if not row.get("selector_required") and not (v5 and path in by_receiver):
                v4_members.add(name)

    if v4_members and mode in ("sim", "stage"):
        grants.update(item["namespace"] for item in
                      m7_api.estimate_grants(sorted(v4_members), mode, index=index)["grants"])
    if mode in ("sim", "stage") and not v5 and index is not None:
        # m7_needs also sees Query chain steps, but it refuses a file with any newer construct.
        try:
            grants.update(item["namespace"] for item in m7_needs.infer(root, mode, index)["grants"])
        except ValueError:
            pass
    if mode in ("sim", "stage"):
        prefix = "Stage." if mode == "stage" else "sapphire."
        grants = {name for name in grants if name.startswith(prefix)}
    return sorted(grants, key=order.__getitem__)


def _short_grant(name: str, mode: str) -> str:
    short = name.partition(".")[2]
    return short if m7_api.normalize_grant(short, mode) == name else name


def _update_grants_header(source: str, grants: List[str], mode: str, transforms: List[str]) -> str:
    """Add the missing names to `--@grants`, or insert the header on line 3.

    A header that already covers every call stays as it is. Declared names are never removed.
    """
    lines = _lines(source)
    if not grants or len(lines) < 2 or not lines[0].startswith("--!strict") or not lines[1].startswith("--@"):
        return source
    headers = []
    for i, line in enumerate(lines):
        if line.strip() and not line.startswith("--"):
            break
        if line.startswith("--@grants"):
            headers.append(i)
    declared = m7_api.parse_grants_header(source, mode)[1]
    if set(grants) <= set(declared):
        return source
    order = _idl_tables()[3]
    names = sorted({*grants, *declared}, key=lambda name: (order.get(name, len(order)), name))
    header = "--@grants " + ", ".join(_short_grant(name, mode) for name in names) + "\n"
    for i in reversed(headers):
        del lines[i]
    lines.insert(headers[0] if headers else 2, header)
    transforms.append("update_grants_header" if headers else "emit_grants_header")
    return "".join(lines)


def migrate_source(source: str, *, filename: str = "<input>", binary=None, index=None) -> dict:
    """Deterministically migrate a v4 Luau script to SapphireHostApi v5."""
    if binary is None:
        binary = m7_needs.parser_binary()
    if index is None:
        index = _safe_inventory()
    event_domains = _event_domain_map(index)
    mode = _detect_mode(source)
    transforms: List[str] = []
    warnings: List[dict] = []

    v5 = _is_v5(source, binary, index)
    current = source
    current = _pass_renames(current, binary, event_domains, transforms, warnings)
    current = _pass_world_counters(current, binary, transforms, v5=v5)
    current = _pass_bitmask64(current, binary, transforms)
    current, rules_migrated = _pass_rule_on(current, binary, transforms)
    grants = _compute_grants(current, mode, binary, index, v5=v5)
    current = _update_grants_header(current, grants, mode, transforms)

    # Validate the migrated output parses cleanly with Luau 0.740!
    _parse_ast(current, binary=binary)

    diff_text = "".join(difflib.unified_diff(
        _lines(source),
        _lines(current),
        fromfile=f"a/{filename}",
        tofile=f"b/{filename}",
    ))
    return {
        "ok": True,
        "source": filename,
        "mode": mode,
        "changed": current != source,
        "grants": grants,
        "rules_migrated": rules_migrated,
        "transforms": transforms,
        "warnings": warnings,
        "diff": diff_text,
        "output": current,
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--source", type=Path, required=True, help="Input Luau file (never mutated in-place unless --out equals --source)")
    actions = parser.add_mutually_exclusive_group()
    actions.add_argument("--out", type=Path, help="Write migrated Luau script to FILE")
    actions.add_argument("--diff", action="store_true", help="Print unified diff")
    actions.add_argument("--check", action="store_true", help="Exit 0 if already migrated, 1 if migration changes the file")
    parser.add_argument("--json", action="store_true", help="Print JSON summary")
    args = parser.parse_args(argv)

    if not args.source.is_file():
        print(f"error: source file not found: {args.source}", file=sys.stderr)
        return 2

    source_text = args.source.read_text(encoding="utf-8")
    try:
        report = migrate_source(source_text, filename=args.source.as_posix())
    except ValueError as err:
        if args.json:
            print(json.dumps({"ok": False, "source": args.source.as_posix(), "error": str(err)}, indent=2))
        else:
            print(f"{args.source}: {err}", file=sys.stderr)
        return 1

    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(report["output"], encoding="utf-8")

    if not args.json:
        for row in report["warnings"]:
            print(f"{args.source}:{row['line']}:{row['column']}: warning: {row['message']}", file=sys.stderr)
    if args.json:
        print(json.dumps(report, indent=2))
    elif args.diff:
        if report["diff"]:
            sys.stdout.write(report["diff"])
    elif args.check:
        if report["changed"]:
            print(f"{args.source}: migration required ({len(report['transforms'])} transform(s))", file=sys.stderr)
    elif not args.out:
        sys.stdout.write(report["output"])

    if args.check:
        return 1 if report["changed"] else 0
    return 0


if __name__ == "__main__":
    sys.exit(main())
