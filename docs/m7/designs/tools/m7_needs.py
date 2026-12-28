#!/usr/bin/env python3
"""Preview D35 grants for direct calls in trusted Luau pilot edits.

Reads --!strict and --@sim or --@stage. Reports syntactic sites, including unused
branches. Batch checks keep each source and its grants separate. No execution,
import resolution or authorization.
Needs the same cached Luau 0.740 source and C++17 compiler as luau_check.py.
"""
import argparse
from copy import deepcopy
from functools import cached_property, lru_cache
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys

if __package__:
    from . import luau_check, m7_api, m7_edit, m7_literals
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api
    import m7_edit
    import m7_literals


_IDENT_KEY = re.compile(r"^[A-Za-z0-9_]{1,96}$")


def parse_grants_header(source):
    """Return the full names from an optional `--@grants ns1, ns2, ...` directive on line 3."""
    lines = source.split("\n", 3)
    if len(lines) < 3:
        return None
    line3 = lines[2].rstrip("\r")
    if line3 != "--@grants" and not line3.startswith("--@grants "):
        return None
    try:
        return m7_api.exact_grants(line3, lines[1].removeprefix("--@"))
    except ValueError as error:
        raise ValueError(f"3:1: {error}") from None


V5_FILE = "m7_needs.py covers the v4 starters. Check v5 files with `m7_api.py --sarif FILE`."


@lru_cache(maxsize=1)
def _v5_names():
    """Every member and event of the v5 IDL, and each constant that its types declare."""
    idl = m7_api.load_idl()
    names = {row["name"] for table in ("members", "events") for row in idl[table]}
    for mode in ("sim", "stage"):
        types = (m7_api.LUAU_TYPES_DIR / f"v5_{mode}.d.luau").read_text(encoding="utf-8")
        tables = []
        for line in types.split("\n"):
            opened = re.fullmatch(r"(?:declare|\s+read) (\w+): \{", line)
            field = re.match(r"\s+read (\w+):", line)
            if opened:
                tables.append(opened[1])
            elif tables and line.strip().rstrip(",") == "}":
                tables.pop()
            elif tables and field:
                names.add(".".join((*tables, field[1])))
    return frozenset(names)


def v5_only(name, members):
    """True when the v5 IDL has this name and the v4 inventory does not."""
    return name.casefold() not in members and name in _v5_names()


def verify_parser(binary):
    luau_check.verify_executable(binary)
    result = subprocess.run([binary], input=b"local x = X", capture_output=True, timeout=5)
    if result.returncode or result.stderr or result.stdout != b'["root",1,1,"",["global",1,11,"X"]]\n':
        raise RuntimeError("Luau parser failed its global reference check")


class Expr:
    condition = False
    end_line = end_column = None
    # Operands only. The helper emits binding, condition and end markers first.
    ARITY = {
        "global": 0, "local": 0, "boolean": 0, "nil": 0, "number": 0, "string": 0,
        "field": 1, "method": 1, "cast": 1, "group": 1, "minus": 1, "not": 1,
        "write": 1, "local_write": 1,
        "index": 2, "divide": 2, "equal": 2, "unequal": 2, "choice": 3,
    }

    def __init__(self, kind, line, column, token, *children):
        if (not isinstance(kind, str) or not isinstance(token, str)
                or type(line) is not int or line < 1 or type(column) is not int or column < 1):
            raise ValueError("invalid parser node")
        self.module_initializer = kind == "initializer"
        if self.module_initializer:
            kind = "call"
        self.kind, self.line, self.column, self.token = kind, line, column, token
        self.binding = None
        if children and children[0][0] == "binding":
            _, row, col, self.binding = children[0]
            if (row, col) != (0, 0) or not isinstance(self.binding, str) or not self.binding:
                raise ValueError("invalid parser binding")
            children = children[1:]
        if children and children[0][0] == "condition":
            if children[0] != ["condition", 0, 0, ""]:
                raise ValueError("invalid parser condition")
            self.condition = True
            children = children[1:]
        if children and children[0][0] == "end":
            _, self.end_line, self.end_column = children[0]
            if (type(self.end_line) is not int or self.end_line < 1
                    or type(self.end_column) is not int or self.end_column < 1):
                raise ValueError("invalid parser end position")
            children = children[1:]
        # Reject incomplete trees here so a bad batch falls back before any
        # caller mistakes an unpacking error for a problem in the user's file.
        arity = self.ARITY.get(kind)
        if (arity is not None and len(children) != arity) or (kind in ("call", "statement") and not children):
            raise ValueError("invalid parser operands")
        self.children = [Expr(*child) for child in children]
        if kind in ("call", "statement") and len(self.children) > 1 and self.children[-1].kind in ("cast", "group"):
            # Share the callback's actual identity across grant, predicate,
            # event-literal and transaction checks. Keep casts on ordinary
            # data, computed callbacks and the callee itself intact.
            func, arg = self.children[0], self.children[-1]
            name = func.path() or ""
            if ((func.kind == "method" and func.token in ("where", "run", "filter", "each"))
                    or name in ("Tx.run", "Rule.on") or name in m7_api.STATIC_EVENTS or name.startswith("Stage.events.")):
                while arg.kind in ("cast", "group"):
                    arg, = arg.children
                if arg.kind in ("function", "local"):
                    self.children[-1] = arg
        if (kind in ("call", "statement") and len(self.children) == 4
                and self.children[0].path() == "Rule.on" and self.children[2].kind == "record"):
            opts_children = self.children[2].children
            for idx in range(0, len(opts_children) - 1, 2):
                k, v = opts_children[idx], opts_children[idx + 1]
                if k.kind == "string" and k.token in ("where", "on_result") and v.kind in ("cast", "group"):
                    inner = v
                    while inner.kind in ("cast", "group"):
                        inner, = inner.children
                    if inner.kind in ("function", "local"):
                        opts_children[idx + 1] = inner
        if kind in ("function", "local_function", "root"):
            # Other consumers inspect the exact expression list, e.g. a
            # predicate with a single comparison. Only the transaction walk
            # needs the statement boundaries interleaved with expressions.
            self.body = self.children
            self.children = [child for child in self.body
                             if child.kind not in ("split", "alternative", "join", "return",
                                                   "loop", "until", "end_loop", "break", "continue")]

    def reject(self, message):
        raise ValueError(f"{self.line}:{self.column}: {message}")

    @cached_property
    def callbacks(self):
        # All checks of this immutable parse use the same declaration at each site.
        return CallbackBindings(self)

    def path(self):
        """Only a dotted global has a public spelling. A local can shadow any name."""
        node, parts = self, []
        while node.kind == "field":
            parts.append(node.token)
            node, = node.children
        if node.kind == "global":
            return ".".join([node.token, *reversed(parts)])
        return None


def parser_binary(*, quiet=None):
    if quiet is None:
        quiet = os.environ.get("SAPPHIRE_LUAU_VERBOSE") != "1"
    return luau_check.build_helper(
        Path(__file__).with_suffix(".cpp"), ("Ast", "Common"), verify_parser, quiet=quiet
    )


def parse(source, *, binary=None, edit=False, declarations_only=False):
    command = [binary or parser_binary()]
    if declarations_only:
        command.append("--declarations-only")
    elif edit:
        command.append("--edit")
    run = subprocess.run(command, input=source.encode(), capture_output=True, timeout=5)
    if run.returncode or run.stderr:
        if run.returncode == 1:
            if re.fullmatch(rb"[0-9]+:[0-9]+: [a-zA-Z ]{1,80}\n", run.stderr):
                raise ValueError(run.stderr.decode().strip())
            syntax = re.fullmatch(rb"([0-9]+:[0-9]+: Luau syntax error: )((?:[0-9a-f]{2}){1,1024})\n", run.stderr)
            if syntax and not run.stdout:
                # Preserve Unicode and the original opening line, but never
                # allow quoted source to inject control codes or another row.
                detail = bytes.fromhex(syntax[2].decode("ascii")).decode("utf-8", "replace")
                message = "".join(c if c.isprintable() else "?" for c in detail[:200])
                raise ValueError(syntax[1].decode("ascii") + message + ("…" if len(detail) > 200 else ""))
        raise ValueError("Luau parser failed")
    return Expr(*json.loads(run.stdout))


def check_literal(expr, label, maximum, minimum=1):
    """Check direct constants. Computed values still need runtime bounds."""
    node, sign = expr, 1
    while node.kind in ("minus", "cast", "group"):
        if node.kind == "minus":
            sign = -sign
        node, = node.children
    if node.kind == "number":
        value = sign * float(node.token)
        if value.is_integer() and minimum <= value <= maximum:
            return int(value)
    elif node.kind not in ("string", "boolean", "nil", "record", "array", "function"):
        check_finite(node, label)
        return
    expr.reject(f"{label} must be a whole number in {minimum}..{maximum}")


def check_finite(value, label):
    """Reject direct nonfinite constants and division by literal zero."""
    while value.kind in ("minus", "cast", "group"):
        value, = value.children
    if value.path() in ("math.huge", "math.nan") or (
            value.kind == "number" and not math.isfinite(float(value.token))):
        value.reject(f"{label} must be finite")
    if value.kind == "divide":
        denominator = value.children[1]
        while denominator.kind in ("minus", "cast", "group"):
            denominator, = denominator.children
        if denominator.kind == "number" and float(denominator.token) == 0:
            value.reject(f"{label} must be finite")


def check_signed_flags(root):
    """Ward has signed reads only. Follow direct, never reassigned locals by declaration."""
    reads, writes, guards = set(), set(), []

    def direct(expr):
        expr = m7_literals.uncast(expr)
        if expr.kind == "local" or (expr.kind == "call" and expr.children[0].path() == "World.flag"):
            guards.append(expr)

    def visit(node, truth=False):
        truth = truth or node.condition
        if node.kind in ("write", "local_write") and node.token:
            writes.add(node.token)
        if node.kind in ("call", "statement"):
            func, *args = node.children
            name = func.path()
            if name == "World.flag" and node.binding:
                reads.add(node.binding)
                # The immediately following test precedes any later
                # reassignment. Keep this narrower witness as well.
                if node.token == "tested":
                    guards.append(node)
            if name == "World.set_flag" and len(args) == 2:
                check_literal(args[1], "World.set_flag signed value", 2**31 - 1, minimum=-(2**31))
            if name == "assert" and args:
                visit(args[0], True)
                for arg in args[1:]:
                    visit(arg)
                return
        if truth and node.kind in ("call", "local"):
            direct(node)
        if node.kind == "other" and node.token in ("and", "or"):
            left, right = node.children
            # "enabled and flag or 0" can select a numeric result. A
            # further "and" before the fallback tests the flag itself.
            candidate = m7_literals.uncast(left)
            selects = node.token == "or" and candidate.kind == "other" and candidate.token == "and"
            visit(left, truth or not selects)
            visit(right, truth)
        elif node.kind == "choice":
            condition, yes, no = node.children
            visit(condition, True)
            visit(yes, truth)
            visit(no, truth)
        else:
            if node.kind in ("equal", "unequal"):
                left, right = map(m7_literals.uncast, node.children)
                if left.kind == "nil" or right.kind == "nil":
                    direct(right if left.kind == "nil" else left)
            for child in node.children:
                visit(child, node.kind == "not" or (truth and node.kind == "cast"))

    visit(root)
    for expr in guards:
        if expr.kind == "call" or expr.token in reads and expr.token not in writes:
            expr.reject("compare a signed World.flag with a number, e.g. ~= 0. Zero is truthy in Luau")


def check_shapes(root, published, *, signed_flags=False):
    """Use the starter's own closed option records. Save defaults are user-defined."""
    positions = {"Rule.when": 1, "Query.actors_near": 2, "Stage.ui.bind_target": 1,
                 "Stage.foley.bind_receipt": 1, "Stage.ui.request_consent_dialog": 0}
    require_test = {"Tx.run", "Stage.ui.request_consent_dialog", *m7_api.SCENE_CONTROLS}

    if signed_flags:
        check_signed_flags(root)

    def records(node):
        if node.kind in ("call", "statement"):
            func, *args = node.children
            name = func.path()
            if name == "Stage.anim.set_scene_tempo" and len(args) == 2:
                check_finite(args[1], "Stage.anim.set_scene_tempo scale")
            if name == "Query.actors_near" and len(args) >= 2:
                check_finite(args[1], "Query.actors_near radius")
            if name == "Fields.apply_gauge" and len(args) == 3:
                check_finite(args[2], "Fields.apply_gauge amount")
            if name == "Combat.damage" and len(args) >= 2:
                check_finite(args[1], "Combat.damage amount")
            if name == "Quest.advance" and len(args) >= 3:
                check_literal(args[2], "Quest.advance delta", 0xffffffff)
            if name == "Rng.int" and len(args) == 3:
                lo = check_literal(args[1], "Rng.int lo", 2**31 - 1, minimum=-(2**31))
                hi = check_literal(args[2], "Rng.int hi", 2**31 - 1, minimum=-(2**31))
                if lo is not None and hi is not None and lo > hi:
                    args[2].reject("Rng.int hi must be greater than or equal to lo")
            if name in require_test and node.token != "tested":
                node.reject(f"SAP013 pilot: check the outer {name} result directly in an if or bind one local and "
                            "test it immediately with 'if err then return end'")
            if name in positions and len(args) > positions[name]:
                record = args[positions[name]]
                if record.kind != "record":
                    record.reject(f"use a literal {name} record with named fields")
                fields = {}
                for key, value in zip(record.children[::2], record.children[1::2]):
                    if not key.token:
                        key.reject(f"use a named {name} field")
                    if key.token in fields:
                        key.reject(f"duplicate {name} field '{key.token}'")
                    fields[key.token] = key
                    if name == "Query.actors_near" and key.token == "max_hits":
                        check_literal(value, "Query.actors_near max_hits", 64)
                    if name == "Stage.foley.bind_receipt" and key.token in ("max_dist_m", "chatter_ms"):
                        check_finite(value, f"{name} {key.token}")
                yield name, record, fields
        for child in node.children:
            yield from records(child)

    expected = {}
    for name, _, fields in records(published):
        if expected.setdefault(name, set(fields)) != set(fields):
            raise ValueError(f"ambiguous {name} fields in the selected starter")
    if published is root:
        return
    for name, record, fields in records(root):
        if name not in expected:
            record.reject(f"this pilot has no {name} record")
        for field, key in fields.items():
            if field not in expected[name]:
                key.reject(f"unexpected {name} field '{field}', expected {', '.join(sorted(expected[name]))}")
        missing = expected[name] - fields.keys()
        if missing:
            record.reject(f"missing {name} fields: {', '.join(sorted(missing))}")


# Fallible Sim commands checked in the pilot. Tx.run has its own
# stricter check above. Binding or forwarding a result is not proof of handling.
SIM_COMMANDS = {
    "Ai.set_brain", "Ai.give_brain", "Ai.propose_npc_intent",
    "Combat.force_move", "Combat.damage", "Combat.aoe_damage_and_gauge",
    "Fields.apply_gauge", "StateMachine.start", "StateMachine.transition",
    "Quest.start", *m7_api.QUEST_UPDATES, "Codex.discover", "Social.record_fact",
    "World.set_flag", "World.set_counter", "World.add_counter",
    "Inventory.add", "Inventory.remove", "Inventory.move_slot", "Inventory.equip",
    "Inventory.unequip", "Inventory.split_stack", "Inventory.drop", "Inventory.consume",
    *m7_api.CLAIM_RESULTS,
}
SIM_DECLARATIONS = {"Save.state", "Save.state_v2", "Rng.fork", "StateMachine.define", "Timeline.define"}
SIM_DRAWS = {"Rng.int", "Rng.u32", "Rng.unit", "Rng.chance", "Rng.weighted"}
SIM_EFFECTS = SIM_COMMANDS | SIM_DRAWS | {"Save.set_board", "Save.kv_set"}


def chain(node):
    """Return the direct builder and method names outside in."""
    methods = []
    while node.kind in ("statement", "call"):
        func = node.children[0]
        if func.kind != "method":
            return func.path(), methods
        methods.append(func.token)
        node, = func.children
    return None, methods


# Live reads exposed by the fixtures need a callback even when they are
# pure enough to use in a predicate. A declaration or a builtin need not.
SIM_PREDICATE_READS = {
    "StateMachine.is", "Quest.is_active", "Codex.is_discovered", "Social.knows_fact",
    "Social.sfdb_axis", "Social.memory_has_milestone",
    "Coop.player_actor", "Actor.is_alive", "World.flag", "World.counter",
}
SIM_LIVE_READS = SIM_PREDICATE_READS | {"Actor.by_role", "Actor.citizen", "Social.actor", "Mounts.mount_state"}
RECEIPT_READS = {
    "Stage.sim_read.local_slot", "Stage.sim_read.pending_mandate_for_slot", "Stage.sim_read.mandate_info",
}

# Neither a namespace grant nor the absence of a command result proves purity
# (for example, Rng.int consumes a draw).
PREDICATE_READS = SIM_PREDICATE_READS | {
    "type", "typeof", "select", "tonumber", "string.len", "string.byte", "string.find",
    "table.find", "table.isfrozen", "vector.dot", "vector.magnitude",
    *("math." + key for key in m7_edit.PILOT_MATH),
    *("bit32." + key for key in (
        "band bor bxor bnot btest lshift rshift arshift lrotate rrotate extract replace countlz countrz byteswap"
    ).split()),
}


def check_predicates(root):
    """Check direct predicates and their statically bound local helpers."""
    functions, reassigned, predicates = {}, set(), []
    modified_globals, aliases = set(), {}

    def collect(node):
        if node.kind == "local_function":
            functions[node.token] = node
        elif node.binding and node.kind == "global":
            aliases[node.binding] = node.token
        elif node.binding and node.kind == "local" and node.token in aliases:
            aliases[node.binding] = aliases[node.token]
        elif node.kind in ("write", "local_write") and node.token:
            reassigned.add(node.token)
            aliases.pop(node.token, None)
        elif node.kind == "write":
            target, = node.children
            while target.kind in ("field", "index", "other", "cast") and target.children:
                target = target.children[0]
            if target.kind == "global":
                modified_globals.add(target.token)
            elif target.kind == "local" and target.token in aliases:
                modified_globals.add(aliases[target.token])
        elif node.kind in ("call", "statement") and len(node.children) == 2:
            name, steps = chain(node)
            if name == "Rule.when" and steps[:1] == ["where"]:
                predicates.append((node.children[1], "SAP011", ":where", ":run"))
            elif name and name.startswith("Query.") and steps[:1] == ["filter"]:
                predicates.append((node.children[1], "SAP012", ":filter", ":each"))
        elif node.kind in ("call", "statement") and len(node.children) == 4 and node.children[0].path() == "Rule.on":
            opts = node.children[2]
            if opts.kind == "record":
                for k, v in zip(opts.children[::2], opts.children[1::2]):
                    if k.kind == "string" and k.token == "where":
                        predicates.append((v, "SAP011", "where", "Rule.on"))
        for child in node.children:
            collect(child)

    collect(root)
    checked = set()
    for callback, code, step, handler in predicates:
        prefix = f"{code} pilot: {step} predicate must be pure"

        def resolve(ref):
            if ref.kind == "local" and ref.token in functions and ref.token not in reassigned:
                return functions[ref.token]
            ref.reject(f"{prefix}, use an inline predicate or a directly declared local function "
                       "that is never reassigned")

        # Local helpers can form chains much deeper than the expression tree.
        # Use an explicit stack, visiting shared helpers only once.
        pending, active = [], set()

        def schedule(fn):
            if fn not in checked:
                active.add(fn)
                pending.append(fn)  # Mark complete after checking the body.
                pending.extend(reversed(fn.children))

        schedule(callback if callback.kind == "function" else resolve(callback))
        while pending:
            node = pending.pop()
            if node in active:
                active.remove(node)
                checked.add(node)
                continue
            if node.kind in ("function", "local_function"):
                node.reject(f"{prefix}, declare helpers at module scope")
            elif node.kind == "write":
                node.reject(f"{prefix}, move writes to {handler}")
            elif node.kind == "iterator":
                node.reject(f"{prefix}, avoid implicit iterator calls")

            pending.extend(reversed(node.children))
            if node.kind in ("call", "statement"):
                func = node.children[0]
                if func.kind == "local":
                    helper = resolve(func)
                    if helper in active:
                        func.reject(f"{prefix}, avoid recursive helpers")
                    schedule(helper)
                else:
                    name = func.path()
                    if name not in PREDICATE_READS:
                        node.reject(f"{prefix}, move {name or 'this indirect call'} to {handler} "
                                    "or use a supported read")
                    if name.split(".")[0] in modified_globals:
                        node.reject(f"{prefix}, do not reassign {name.split('.')[0]} or its members")


def state_write(node, states):
    if node.kind != "write":
        return False
    target, = node.children
    if target.kind not in ("field", "index"):
        return False
    while target.kind in ("field", "index", "cast", "group"):
        target = target.children[0]
    return target.kind == "local" and target.token in states


def fault_guard(expr):
    """Return the tested result and whether the true arm is the fault arm."""
    expr, fault = m7_literals.uncast(expr), True
    while expr.kind == "not":
        expr, fault = m7_literals.uncast(expr.children[0]), not fault
    if expr.kind in ("equal", "unequal"):
        a, b = map(m7_literals.uncast, expr.children)
        if a.kind == "nil" or b.kind == "nil":
            fault = fault != (expr.kind == "equal")
            expr = b if a.kind == "nil" else a
    return expr, fault


def unchecked(command):
    command.reject(f"SAP013 pilot: check {command.children[0].path()} with tx:check inside Tx.run, "
                   "returning from the callback does not roll back earlier writes")


def transaction_checks(callback, tx, callbacks):
    """Follow direct command results in execution order within one callback.

    Each pending local has one witness for an unchecked path. Only a test of
    that particular result can clear the obligation on its nil arm.
    """
    handled, pending, branches, loops = set(), {}, [], []

    def account(result, binding=None):
        result = m7_literals.uncast(result)
        if result.kind == "choice":
            for arm in result.children[1:]:
                account(arm, binding)
        elif result.kind == "call" and result.children[0].path() in SIM_COMMANDS:
            handled.add(result)
            if binding:
                pending[binding] = result

    for i, node in enumerate(callback.body):
        if node.kind == "split":
            other = pending.copy()
            if node.token == "condition":
                tested, on_fault = fault_guard(callback.body[i - 1])
                if tested.kind == "local":
                    (other if on_fault else pending).pop(tested.token, None)
            pending, other = callbacks.split(node, pending, other, {})
            branches.append(other)
        elif node.kind == "alternative":
            pending, branches[-1] = branches[-1], pending
        elif node.kind == "join":
            pending.update(branches.pop())
        elif node.kind == "loop":
            loops.append((pending.copy(), callbacks.loop_kinds[node], {}))
        elif node.kind in ("break", "continue", "end_loop") and loops:
            before, kind, exits = loops[-1]
            # A result that predates this loop can still be checked after
            # it. A fresh result could be lost on the next iteration.
            if kind not in ("none", "once") and node.kind != "break":
                for key, command in pending.items():
                    if before.get(key) is not command:
                        unchecked(command)
            if node.kind == "break" or kind != "forever":
                exits.update(pending)
            if node.kind == "end_loop":
                pending = exits
                loops.pop()
            else:
                pending = {}
        elif node.kind == "return" and pending:
            unchecked(next(iter(pending.values())))
        elif node.kind in ("local_write", "write") and node.token in pending:
            unchecked(pending[node.token])
        else:
            expr = m7_literals.uncast(node)
            if expr.binding:
                account(expr, expr.binding)
            if expr.kind != "call" or expr.token != "discarded" or len(expr.children) < 2:
                continue
            method, arg = expr.children[:2]
            if method.kind != "method" or method.token not in ("check", "require"):
                continue
            base, = method.children
            if base.kind != "local" or base.token != tx:
                continue
            result = m7_literals.uncast(arg)
            if method.token == "require":
                result, on_fault = fault_guard(result)
                if on_fault:
                    continue
            if result.kind == "local":
                pending.pop(result.token, None)
            else:
                account(result)
    if pending:
        unchecked(next(iter(pending.values())))
    return handled


def check_state_declaration(args, keys):
    key = m7_literals.uncast(args[0])
    if key.kind != "string" or not _IDENT_KEY.fullmatch(key.token):
        key.reject("use a literal Save.state key (1 to 96 ASCII letters, digits or underscores)")
    if key.token in keys:
        key.reject(f'duplicate Save.state declaration for key "{key.token}"')
    keys.add(key.token)
    defaults = None
    if len(args) == 2 and args[1].kind == "record":
        defaults = args[1]
    elif len(args) == 3 and args[2].kind == "record":
        defaults = args[2]
    if defaults is None:
        return
    for value in defaults.children[1::2]:
        if value.kind == "nil":
            value.reject("annotate nil Save.state defaults with the optional field type")
        check_finite(value, "Save.state defaults")


def command_references(root, groups, members, transactions):
    """Summarize local command helpers once, without recursively inlining calls.

    A single direct return preserves the command site. More complex helpers
    and indirect calls that could select a command need an explicit form.
    """
    calls, users, effects, indirect = {}, {}, set(), []
    stack = [(root, None)]
    while stack:
        node, owner = stack.pop()
        if node.kind in ("function", "local_function"):
            owner = node
        elif owner is not None and node.kind == "call":
            calls.setdefault(owner, []).append(node)
            func = m7_literals.uncast(node.children[0])
            name = func.path()
            if name in members:
                effects.add(owner)
            elif not name:
                target = root.callbacks.resolve(func)
                if target is not None:
                    users.setdefault(target, []).append((owner, node))
                elif not (func.kind == "method" and func.children[0].kind == "local"
                          and func.children[0].token == transactions.get(owner)):
                    indirect.append((owner, node))
        stack.extend((child, owner) for child in node.children)

    references = {}
    if effects.difference(groups):
        for owner, node in indirect:
            effects.add(owner)
            references[node] = None
    pending = list(effects)
    while pending:
        fn = pending.pop()
        forwarded = None
        if len(fn.body) == 2 and fn.body[1].kind == "return" and len(calls[fn]) == 1:
            value = m7_literals.uncast(fn.body[0])
            if value.kind == "call" and value.children[0].path() in members:
                forwarded = value
        for caller, site in users.get(fn, ()):
            references[site] = forwarded
            if caller not in effects:
                effects.add(caller)
                pending.append(caller)
    return references


def command_paths(expr, start, merge, observe, references):
    """Follow evaluated operands once, keeping truthy and falsey paths apart.

    None means unreachable. The third result describes values on which a
    nil or Boolean comparison can safely refine the path. In particular a
    false Actor.is_alive result is not nil.
    """
    def visit(node, state):
        if state is None:
            return None, None, None
        node = m7_literals.uncast(node)
        if node.kind in ("function", "local_function", "string", "number"):
            return state, None, None  # Creating a function does not run its body.
        if node.kind == "nil":
            return None, state, "optional"
        if node.kind == "boolean":
            return (state, None, "boolean") if node.token == "true" else (None, state, "boolean")
        if node.kind == "not":
            yes, no, _ = visit(node.children[0], state)
            return no, yes, "boolean"
        if node.kind == "other" and node.token in ("and", "or"):
            left, right = node.children
            yes, no, first = visit(left, state)
            if node.token == "and":
                both, other, second = visit(right, yes)
                return both, merge(no, other), first if first == second else None
            other, neither, second = visit(right, no)
            return merge(yes, other), neither, first if first == second else None
        if node.kind == "choice":
            condition, left, right = node.children
            yes, no, _ = visit(condition, state)
            a, b, x = visit(left, yes)
            c, d, y = visit(right, no)
            return merge(a, c), merge(b, d), x if x == y else None
        comparison = node.kind in ("equal", "unequal")
        if comparison:
            value, test = map(m7_literals.uncast, node.children)
            if value.kind in ("nil", "boolean"):
                value, test = test, value
            if test.kind in ("nil", "boolean"):
                yes, no, kind = visit(value, state)
                if test.kind == "boolean" and test.token == "true":
                    same = yes
                    different = no if kind == "boolean" else merge(yes, no)
                else:
                    # A nil or false match is always falsey. A mismatch
                    # can still be the other falsey value on mixed types.
                    same = no
                    known = (kind == "optional" and test.kind == "nil") or kind == test.kind == "boolean"
                    different = yes if known else merge(yes, no)
                if node.kind == "unequal":
                    same, different = different, same
                return same, different, "boolean"
        # All remaining operands (including indices and arguments) run in
        # source order, before the enclosing call. Never cross a closure.
        for child in node.children:
            yes, no, _ = visit(child, state)
            state = merge(yes, no)
        if node.kind in ("local", "call"):
            command = references.get(node, node)
            if command is None:
                node.reject("call the command directly or use a local helper returning one direct command")
            return observe(command, state)
        return state, state, "boolean" if comparison else None

    yes, no, _ = visit(expr, start)
    return yes, no


def check_reservation(callback, pilot, members, references, callbacks):
    """Knell and Ward Order each reserve two records per group.

    Keep the longest direct path, including straight-line forced loops.
    Do not assume an index-dependent branch fires on every iteration.
    """
    # Paths contain at most two call sites. None means this arm has exited.
    def longest(a, b):
        return b if a is None or (b is not None and len(b) > len(a)) else a

    def charge(path, call):
        if len(path) == 2:
            call.reject(f"the {pilot} pilot reserves only two command records per transaction")
        return (*path, call)

    def observe(node, path):
        if node.kind == "call" and node.children[0].path() in members:
            path = charge(path, node)
        return path, path, None

    branches, loops, used, conditions = [], [], (), 0
    outcomes = None
    for node in callback.body:
        if node.kind == "split":
            arms = outcomes if node.token == "condition" and used is not None else (used, used)
            used, other = callbacks.split(node, *arms)
            if node.token == "condition" and used is not None and other is not None:
                conditions += 1
            branches.append(other)
        elif node.kind == "alternative":
            used, branches[-1] = branches[-1], used
        elif node.kind == "join":
            used = longest(used, branches.pop())
        elif node.kind == "loop":
            kind = callbacks.loop_kinds[node]
            trips = {"none": 0, "twice": 2, "many": 3, "forever": 3}.get(kind, 1)
            loops.append(dict(start=used, kind=kind, trips=trips, conditions=conditions, exits=None, back=None))
        elif node.kind in ("break", "continue") and loops:
            key = "exits" if node.kind == "break" else "back"
            loops[-1][key] = longest(loops[-1][key], used)
            used = None
        elif node.kind == "until":
            # The condition can itself submit a command, even when every
            # path through the body ends with continue.
            loop = loops[-1]
            used, loop["back"] = longest(used, loop["back"]), None
        elif node.kind == "end_loop":
            loop = loops.pop()
            used = longest(used, loop["back"])
            if used is not None and conditions == loop["conditions"]:
                body = used[len(loop["start"]):]
                for _ in range(1, loop["trips"]):
                    for call in body:
                        used = charge(used, call)
            # Earlier iterations still cost commands on a later break.
            used = (None if loop["kind"] == "forever" and loop["exits"] is None
                    else longest(used, loop["exits"]))
        elif node.kind == "return":
            used = None
        elif used is not None:
            outcomes = command_paths(node, used, longest, observe, references)
            used = longest(*outcomes)


def check_ward_role(callback, references, callbacks):
    """Check direct Ward Order guards by local identity on each reaching branch."""
    roles, alive_tests, written = set(), {}, callbacks.written

    def actor(call, facts):
        if len(call.children) < 2:
            call.reject("pass the actor resolved by Actor.by_role")
        arg = m7_literals.uncast(call.children[1])
        if arg.kind != "local" or arg.token not in roles or arg.token in written:
            arg.reject("use the same unchanged local from Actor.by_role in the Ward Order handler")
        if ("present", arg.token) not in facts:
            arg.reject("check the optional Actor.by_role result for nil before using the actor")
        return arg.token

    def observe(node, facts):
        if node.kind == "local":
            if node.token in roles:
                return facts | {("present", node.token)}, facts, "optional"
            if node.token in alive_tests and node.token not in written:
                return facts | {("alive", alive_tests[node.token])}, facts, "boolean"
            return facts, facts, None
        name = node.children[0].path()
        if name == "Actor.by_role" and node.binding:
            roles.add(node.binding)
        elif name == "Actor.is_alive":
            who = actor(node, facts)
            if node.binding:
                alive_tests[node.binding] = who
            return facts | {("alive", who)}, facts, "boolean"
        elif name == "Combat.force_move":
            who = actor(node, facts)
            if ("alive", who) not in facts:
                node.reject("check Actor.is_alive on the resolved role before Combat.force_move")
            facts = facts | {"moved"}
        elif name == "World.set_flag" and "moved" not in facts:
            node.reject("stage Combat.force_move for the living guard before World.set_flag in Ward Order")
        return facts, facts, None

    def meet(left, right):
        # A return leaves no reaching path. All other arms have to agree.
        if left is None:
            return right
        return left if right is None else left & right

    facts, branches, loops = set(), [], []
    outcomes = None
    for node in callback.body:
        if node.kind == "split":
            arms = outcomes if node.token == "condition" and facts is not None else (facts, facts)
            facts, other = callbacks.split(node, *arms)
            branches.append(other)
        elif node.kind == "alternative":
            facts, branches[-1] = branches[-1], facts
        elif node.kind == "join":
            facts = meet(facts, branches.pop())
        elif node.kind == "loop":
            loops.append(dict(kind=callbacks.loop_kinds[node], exits=None, back=None))
        elif node.kind in ("break", "continue") and loops:
            key = "exits" if node.kind == "break" else "back"
            loops[-1][key] = meet(loops[-1][key], facts)
            facts = None
        elif node.kind == "until":
            loop = loops[-1]
            facts, loop["back"] = meet(facts, loop["back"]), None
        elif node.kind == "end_loop":
            loop = loops.pop()
            # Only a break can leave a statically endless loop. Its facts
            # must hold on every such exit, regardless of earlier continues.
            natural = None if loop["kind"] == "forever" else meet(facts, loop["back"])
            facts = meet(natural, loop["exits"])
        elif node.kind == "return":
            facts = None
        elif facts is not None:
            outcomes = command_paths(node, facts, meet, observe, references)
            facts = meet(*outcomes)


class CallbackBindings:
    """Resolve direct callback references in source order, by Luau local identity."""

    def __init__(self, root):
        self.targets = {}
        self.written = set()
        self.booleans = {}
        self.loop_kinds = {}
        self.guards = {}
        bodies = []
        functions, last_write, closure_written = {}, {}, set()
        stack = [(root, False)]
        while stack:
            node, in_closure = stack.pop()
            if node.kind in ("root", "function", "local_function"):
                bodies.append(node.body)
            if node.kind in ("local_write", "write") and node.token:
                last_write[node.token] = max(last_write.get(node.token, ()), (node.line, node.column))
                if in_closure:
                    closure_written.add(node.token)
            elif node.kind == "boolean" and node.binding:
                self.booleans[node.binding] = node.token == "true"
            child_in_closure = in_closure or node.kind in ("function", "local_function")
            for child in node.children:
                stack.append((child, child_in_closure))

        _NON_RHS = frozenset((
            "local_write", "write", "statement", "local_function",
            "split", "alternative", "join", "return",
            "loop", "until", "end_loop", "break", "continue", "iterator",
        ))

        def unwrap(expr):
            while expr.kind in ("cast", "group"):
                expr, = expr.children
            return expr

        _NON_INVOKING_PATHS = frozenset((
            "Rule.when", "Rule.on", "Stage.events.when",
            "Save.state", "Save.state_v2", "Rng.fork", "StateMachine.define", "Timeline.define",
        ))
        _NON_INVOKING_PREFIXES = ("math.", "bit32.", "vector.")
        _NON_INVOKING_METHODS = frozenset((
            "where", "cooldown", "priority", "confirmed_only", "atomic", "run",
            "filter", "filter_alive",
        ))

        def _may_invoke_closure(call_node):
            func = call_node.children[0]
            if func.kind == "method":
                base_name, _ = chain(call_node)
                return not (base_name == "Rule.when" and func.token in _NON_INVOKING_METHODS)
            path = func.path()
            if path is None:
                return True
            if path in _NON_INVOKING_PATHS or path.startswith(_NON_INVOKING_PREFIXES):
                return False
            return True

        def walk(node, closure=None, *, direct=False, lookup=None, staged=None, lhs_block=None):
            env = functions if lookup is None else lookup
            if node.kind in ("local_write", "write") and node.token:
                functions.pop(node.token, None)
                self.written.add(node.token)
                return
            if node.kind == "local_function":
                functions[node.token] = node
            if node.kind == "local" and node.token in env:
                # A registration captures its argument immediately. A reference
                # inside a deferred closure can instead see a later assignment
                # or a mutation performed by an earlier closure.
                if closure is None or (node.token not in closure_written and last_write.get(node.token, ()) < closure):
                    self.targets[node] = env[node.token]
            if node.binding and (direct or node.binding not in self.written):
                target = self.resolve(node)
                if target is not None:
                    (functions if staged is None else staged)[node.binding] = target
            if node.kind in ("function", "local_function"):
                child_closure = (node.line, node.column) if closure is None else closure
                # Inside a closure nested on a multi-assignment RHS, LHS locals
                # will be observed post-assignment, not with pre-assignment values.
                child_lookup = None
                if lookup is not None and lhs_block:
                    child_lookup = {k: v for k, v in lookup.items() if k not in lhs_block}
                walk_seq(node.children, child_closure, direct=False, lookup=child_lookup)
                return
            for child in node.children:
                walk(child, closure, direct=direct and node.kind in ("cast", "group"),
                     lookup=lookup, staged=staged, lhs_block=lhs_block)
            if closure is None and closure_written and node.kind in ("call", "statement") and _may_invoke_closure(node):
                # Any synchronous call at module scope that may invoke a closure
                # (direct local call or higher-order builtin like string.gsub /
                # table.sort) invalidates all closure-mutated upvalues in BOTH
                # functions and any active multi-assignment pre_env snapshot.
                for tok in closure_written:
                    functions.pop(tok, None)
                    if lookup is not None:
                        lookup.pop(tok, None)

        def walk_seq(nodes, closure=None, *, direct=False, lookup=None):
            i, n = 0, len(nodes)
            depth = 0
            while i < n:
                node = nodes[i]
                if node.kind in ("split", "loop"):
                    depth += 1
                    i += 1
                    continue
                if node.kind in ("join", "end_loop"):
                    depth -= 1
                    i += 1
                    continue
                if node.kind in ("alternative", "return", "until", "break", "continue"):
                    i += 1
                    continue
                cur_direct = direct and depth == 0
                if node.kind in ("local_write", "write"):
                    j = i
                    while j < n and nodes[j].kind in ("local_write", "write"):
                        j += 1
                    writes = nodes[i:j]
                    if len(writes) >= 2:
                        # Simultaneous multi-assignment: evaluate all RHS values
                        # against the pre-assignment bindings before committing.
                        pre_env = dict(functions if lookup is None else lookup)
                        lhs_tokens = {w.token for w in writes if w.token}
                        for w in writes:
                            if w.token:
                                functions.pop(w.token, None)
                                self.written.add(w.token)
                            else:
                                for child in w.children:
                                    walk(child, closure, direct=False, lookup=pre_env)
                        staged = {}
                        k = j
                        for w in writes:
                            if k >= n:
                                break
                            rhs = nodes[k]
                            if rhs.kind in _NON_RHS:
                                break
                            inner = unwrap(rhs)
                            if inner.binding is not None and inner.binding != w.token:
                                break
                            if w.token and inner.kind in ("local", "function") and inner.binding != w.token:
                                break
                            walk(rhs, closure, direct=cur_direct, lookup=pre_env, staged=staged, lhs_block=lhs_tokens)
                            k += 1
                        functions.update(staged)
                        i = k
                        continue
                walk(node, closure, direct=cur_direct, lookup=lookup)
                i += 1

        walk_seq(root.body, direct=True)
        # Only after all writes are known can a Boolean local be folded.
        for body in bodies:
            self.classify_flow(body)

    def resolve(self, ref):
        return ref if ref.kind == "function" else self.targets.get(ref)

    def truth(self, expr):
        """Only direct literal guards and unchanged Boolean locals are known."""
        while expr.kind in ("cast", "group"):
            expr, = expr.children
        if expr.kind == "boolean":
            return expr.token == "true"
        if expr.kind == "local" and expr.token not in self.written:
            return self.booleans.get(expr.token)
        if expr.kind == "nil":
            return False
        if expr.kind in ("number", "string"):
            return True
        if expr.kind == "minus":
            while expr.kind in ("minus", "cast", "group"):
                expr, = expr.children
            return True if expr.kind == "number" else None
        if expr.kind == "not":
            value = self.truth(expr.children[0])
            return None if value is None else not value
        return None

    def split(self, node, yes, no, empty=None):
        """Keep both paths on unknown guards, including a possible zero-trip loop."""
        truth = self.guards.get(node)
        return (empty if truth is False else yes, empty if truth is True else no)

    def classify_flow(self, body):
        """Share direct branch and loop reachability across all effect checks."""
        kinds, stack = self.loop_kinds, []
        for i, node in enumerate(body):
            if node.kind == "split" and node.token == "condition":
                self.guards[node] = self.truth(body[i - 1])
            elif node.kind == "loop":
                stack.append(node)
                kinds[node] = node.token
                if node.token == "while":
                    # A while test precedes the zero-trip split.
                    condition = self.truth(body[i - 2])
                    if condition is not None:
                        kinds[node] = "forever" if condition else "none"
                # A repeat enters its body directly. Never consume the enclosing
                # if's alternative, even if the repeat is its first statement.
                if i and body[i - 1].kind == "split" and body[i - 1].token == "zero_trip":
                    if kinds[node] in ("none", "once", "twice", "many", "forever"):
                        self.guards[body[i - 1]] = kinds[node] != "none"
            elif node.kind == "end_loop":
                loop = stack.pop()
                if loop.token == "repeat":
                    condition = self.truth(body[i - 1])
                    if condition is not None:
                        kinds[loop] = "once" if condition else "forever"

    def installed_helpers(self, root, *, live_reads, handler):
        """Reject live reads on direct install paths and return the helpers reached."""
        pending, installed = list(reversed(root.children)), set()
        while pending:
            node = pending.pop()
            if node.kind in ("function", "local_function"):
                continue
            if node.kind in ("call", "statement"):
                func = node.children[0]
                name = func.path()
                if name in live_reads:
                    node.reject(f"move {name} out of module initialization and into {handler}")
                helper = self.resolve(m7_literals.uncast(func))
                if helper is not None and helper not in installed:
                    installed.add(helper)
                    pending.extend(reversed(helper.children))
            pending.extend(reversed(node.children))
        return installed

    def atomic_groups(self, root):
        """A body gets implicit checks only if *every* use supplies an atomic context."""
        roots, arguments, parents, iterations = set(), set(), {}, {}

        def collect(node, owner=None):
            if node.kind in ("function", "local_function"):
                owner = node
            if node.kind in ("statement", "call") and len(node.children) == 2:
                func, arg = node.children
                if func.kind == "method" and func.token in ("run", "each"):
                    name, methods = chain(node)
                    target = self.resolve(arg)
                    if target is not None:
                        if node.kind == "statement" and name == "Rule.when" and "atomic" in methods:
                            roots.add(target)
                            arguments.add(arg)
                        elif name and name.startswith("Query.") and func.token == "each":
                            parents.setdefault(target, set()).add(owner)
                            iterations.setdefault(owner, set()).add(target)
                            arguments.add(arg)
            if node.kind == "statement" and len(node.children) in (3, 4) and node.children[0].path() == "Rule.on":
                is_atomic = True
                on_result = None
                if len(node.children) == 4 and node.children[2].kind == "record":
                    for k, v in zip(node.children[2].children[::2], node.children[2].children[1::2]):
                        if k.kind == "string" and k.token == "atomic":
                            raw = v
                            while raw.kind in ("cast", "group"):
                                raw, = raw.children
                            if raw.kind == "boolean" and raw.token == "false":
                                is_atomic = False
                        elif k.kind == "string" and k.token == "on_result":
                            on_result = v
                if is_atomic:
                    target = self.resolve(node.children[-1])
                    if target is not None:
                        roots.add(target)
                        arguments.add(node.children[-1])
                    if on_result is not None:
                        res_target = self.resolve(on_result)
                        if res_target is not None:
                            roots.add(res_target)
                            arguments.add(on_result)
            for child in node.children:
                collect(child, owner)

        collect(root)
        # Copying a local creates another name for that same function. Calling it
        # separately or registering it outside :atomic requires explicit checks.
        ordinary = {fn for ref, fn in self.targets.items() if not ref.binding and ref not in arguments}
        pending = list(roots - ordinary - parents.keys())
        implicit = set()
        while pending:
            fn = pending.pop()
            implicit.add(fn)
            for child in iterations.get(fn, ()):
                parents[child].remove(fn)
                if not parents[child] and child not in ordinary:
                    pending.append(child)
        return roots, implicit


def check_commands(root, *, knell=False, ward_order=False):
    """Check Sim declarations, direct module effects and command results."""
    roots, atomic_callbacks = root.callbacks.atomic_groups(root)
    installed = root.callbacks.installed_helpers(root, live_reads=SIM_LIVE_READS, handler="a :run handler")

    states, keys = set(), set()
    # Ordinary helpers do not inherit implicit checks from their callers.
    transactions, pending, unread, groups = {}, [], {}, []

    def commands(node, atomic=False, in_function=False, tx=None):
        if node.kind in ("function", "local_function"):
            in_function = node not in installed
            atomic = node in atomic_callbacks
            tx = transactions.get(node)
            if (knell or ward_order) and (node in roots or tx):
                groups.append(node)
        elif not in_function and state_write(node, states):
            node.reject("move Save.state writes out of module initialization and into a :run handler")
        elif node.kind == "local":
            if not in_function and node.token in states:
                node.reject("access Save.state records in a handler, outside module initialization")
            unread.pop(node.token, None)
        elif node.kind in ("write", "local_write") and node.token:
            if node.token in states:
                node.reject("keep the Save.state binding and update its fields in a handler")
            if node.token in unread:
                call = unread[node.token]
                call.reject(f"SAP013 pilot: overwritten {call.children[0].path()} error result")
            return
        elif node.kind in ("statement", "call"):
            func, *args = node.children
            name = func.path()
            if name in SIM_DECLARATIONS and not node.module_initializer:
                node.reject(f"bind {name} directly to a local at module scope")
            if name in ("Save.state", "Save.state_v2") and args:
                states.add(node.binding)
                check_state_declaration(args, keys)
            if not in_function and (name in SIM_COMMANDS or name in SIM_DRAWS
                                    or name in ("Tx.run", "Query.actors_near")):
                node.reject(f"move {name} out of module initialization and into a :run handler")
            if name == "Tx.run" and len(args) == 1 and args[0].kind == "function":
                transactions[args[0]] = args[0].token
            elif name in SIM_COMMANDS and not atomic:
                if node.token == "discarded":
                    node.reject(f"SAP013 pilot: discarded {name} error result, check it explicitly "
                                "or use tx:check inside Tx.run")
                if tx:
                    pending.append(node)
                elif node.binding:
                    unread[node.binding] = node
            elif tx and func.kind == "method" and func.token == "each" and len(args) == 1:
                # An inline query body runs in the same transaction. Other
                # closures start a fresh scope, even within an atomic handler.
                query, _ = chain(node)
                if query and query.startswith("Query.") and args[0].kind == "function":
                    transactions[args[0]] = tx
        for child in node.children:
            commands(child, atomic, in_function, tx)

    commands(root)
    checked = {call for fn, tx in transactions.items() for call in transaction_checks(fn, tx, root.callbacks)}
    for node in pending:
        if node not in checked:
            unchecked(node)
    for node in unread.values():
        node.reject(f"SAP013 pilot: unused {node.children[0].path()} error result, test the local or use :atomic()")
    if groups:
        pilot = "Ward Order" if ward_order else "Knell"
        members = ("Combat.force_move", "World.set_flag" if ward_order else "Ai.set_brain")
        references = command_references(root, groups, members, transactions)
        for callback in groups:
            check_reservation(callback, pilot, members, references, root.callbacks)
            if ward_order:
                check_ward_role(callback, references, root.callbacks)


def named_iteration_effects(iterations, states):
    """Propagate one direct effect through each named query, without expanding shared bodies."""
    calls = {site: fn for fn, sites in iterations.items() for site in sites}
    if not any(site.children[1].kind == "local" for site in calls):
        return {}
    parents, effects = {}, {}
    for fn in iterations:
        stack = list(reversed(fn.children))
        while stack:
            node = stack.pop()
            if node.kind in ("function", "local_function"):
                continue
            if node in calls:
                parents.setdefault(calls[node], []).append(fn)
            if ((node.kind == "call" and node.children[0].path() in SIM_EFFECTS)
                    or state_write(node, states)):
                effects[fn] = node
                break
            stack.extend(reversed(node.children))
    pending = list(effects)
    while pending:
        fn = pending.pop()
        for parent in parents.get(fn, ()):
            if parent not in effects:
                effects[parent] = effects[fn]
                pending.append(parent)
    return {site: effects[fn] for site, fn in calls.items()
            if site.children[1].kind == "local" and fn in effects}


def check_rule_transactions(callback, atomic, callbacks, *, iteration=False, states=(), named_effects=None):
    """Track direct effects that can reach each site, without enumerating paths."""
    def mixed(command):
        effect = command.children[0].path() if command.kind == "call" else "Save.state writes"
        advice = " and check its result with tx:check" if effect in SIM_COMMANDS else ""
        command.reject(f"SAP013 pilot: move {effect} inside Tx.run{advice}")

    # A transaction nested in an expression still belongs to the enclosing
    # handler's loops, even if its own path ends with a break or return.
    last_tx = None

    def visit(nodes, effects, returns=None):
        nonlocal last_tx
        # Keep one witness per effect. A join can contain both kinds from
        # disjoint arms. Only a new effect after the join can conflict.
        branches = []
        loops = []
        before_expr = last_tx
        for node in nodes:
            if node.kind == "split":
                effects, other = callbacks.split(node, effects, effects, {})
                branches.append(other)
            elif node.kind == "alternative":
                effects, branches[-1] = branches[-1], effects
            elif node.kind == "join":
                effects = branches.pop() | effects
            elif node.kind == "loop":
                # The while test immediately precedes the zero-trip split.
                # Unlike for-loop bounds, it runs again on every back edge.
                before = before_expr if node.token == "while" else last_tx
                loops.append((callbacks.loop_kinds[node], before, {}, {}))
            elif node.kind == "until":
                _, _, _, back = loops[-1]
                effects = effects | back
                back.clear()
            elif node.kind in ("break", "continue", "end_loop") and loops:
                trips, before, exits, back = loops[-1]
                if node.kind != "break":
                    back.update(effects)
                if node.kind == "end_loop":
                    # A transaction can exit via break or return after an
                    # earlier iteration reached the back edge with a command.
                    if trips not in ("none", "once") and last_tx is not before:
                        if "tx" in back:
                            back["tx"].reject("SAP013 pilot: Tx.run can repeat inside this loop, "
                                              "wrap the loop in one Tx.run and use tx:check inside it")
                        if "command" in back:
                            mixed(back["command"])
                    # A previous trip's effects can reach a later break. With
                    # no break, an endless loop cannot reach the next statement.
                    effects = {} if trips == "forever" and not exits else back | exits
                    loops.pop()
                else:
                    if node.kind == "break":
                        exits.update(effects)
                    effects = {}
            elif node.kind == "return":
                if returns is not None:
                    returns.update(effects)
                effects = {}
            else:
                before_expr = last_tx
                if node.kind in ("function", "local_function"):
                    continue
                if node.kind == "choice":
                    condition, yes, no = node.children
                    start = visit([condition], effects, returns)
                    effects = visit([yes], start, returns) | visit([no], start, returns)
                    continue
                effects = visit(node.children, effects, returns)
                if node.kind != "call" and not state_write(node, states):
                    continue
                name = node.children[0].path() if node.kind == "call" else None
                if name == "Tx.run":
                    if atomic:
                        node.reject("SAP013 pilot: Tx.run inside :atomic() would nest transactions, "
                                    "remove :atomic() to keep the explicit transaction")
                    if iteration or returns is not None:
                        node.reject("SAP013 pilot: Tx.run inside :each can run once per row, "
                                    "wrap the query in one Tx.run and use tx:check in :each")
                    if not effects:
                        continue
                    last_tx = node
                    if "tx" in effects:
                        node.reject("SAP013 pilot: use only one Tx.run per handler, "
                                    "combine the checks in a single transaction")
                    if "command" in effects:
                        mixed(effects["command"])
                    effects = {"tx": node}
                elif name in SIM_EFFECTS or node.kind == "write" or (named_effects and node in named_effects):
                    if not effects:
                        continue
                    effect = named_effects.get(node, node) if named_effects else node
                    if "tx" in effects:
                        mixed(effect)
                    effects = {"command": effect}
                elif not iteration and len(node.children) == 2 and node.children[1].kind == "function":
                    name, methods = chain(node)
                    if name and name.startswith("Query.") and methods[:1] == ["each"]:
                        # An inline iteration may return to the same handler.
                        exits = {}
                        after = visit(node.children[1].body, effects, exits)
                        effects = effects | exits | after
        return effects

    # {} means no path reaches the site. A clean path can still take a back edge.
    visit(callback.body, {"clean": None})


def binding(name, site, args):
    def literal(expr):
        if expr.kind != "string" or not _IDENT_KEY.fullmatch(expr.token):
            expr.reject("use a literal key or value in this binding")
        return expr.token

    if len(args) != 2 or args[1].kind != "record":
        site.reject("expected a literal key and a record with named fields")
    literal(args[0])
    if name == "Stage.ui.bind_panel":
        def fields_of(record, label, expected):
            if record.kind != "record":
                record.reject(f"use a literal {label} record")
            fields = {}
            for key, value in zip(record.children[::2], record.children[1::2]):
                field = literal(key)
                if field not in expected or field in fields:
                    key.reject(f"unexpected or duplicate {label} field '{field}'")
                fields[field] = value
            missing = expected - fields.keys()
            if missing:
                record.reject(f"missing {label} fields: {', '.join(sorted(missing))}")
            return fields

        panel = fields_of(args[1], name, {"visible_when"})
        clause = fields_of(panel["visible_when"], "visible_when", {"flag", "equals"})
        literal(clause["flag"])
        value = clause["equals"]
        if value.kind != "boolean" and check_literal(value, "visible_when.equals", 2**31 - 1, minimum=-(2**31)) is None:
            value.reject("use a boolean or signed integer literal for visible_when.equals")
        return name
    if name == "Stage.foley.bind_receipt":
        # The cue includes numbers and a boolean. Its fields do not select grants.
        return name
    fields = {}
    items = iter(args[1].children)
    for key, value in zip(items, items):
        field = literal(key)
        if field in fields:
            key.reject("duplicate binding field")
        fields[field] = literal(value)
    if name == "Stage.ui.bind_objective":
        if fields.keys() != {"quest", "objective"}:
            args[1].reject("use exactly one literal quest and objective in this binding")
        return name
    if name == "Stage.ui.bind_target":
        if not fields or fields.keys() - {"hp", "name", "prompt"}:
            args[1].reject("pilot target fields are hp, name and prompt")
        return name + ("(prompt)" if "prompt" in fields else "")
    op = fields.get("op")
    if fields.keys() != ({"op", "key", "variant"} if op == "send_coop_action" else {"op"}):
        args[1].reject("expected exact binding fields for the selected op")
    return f"{name}({op})"


BUILTINS = set("buffer math string table bit32 vector assert error select ipairs pairs tonumber tostring type typeof".split())
# D35 L13. Each step is optional and :run terminates the chain.
FLOW_STEPS = (":where", ":cooldown", ":priority", ":confirmed_only", ":atomic")
QUERY_STEPS = {":filter", ":filter_hostile", ":filter_alive", ":sort_by", ":top_k"}


def claim_key(expr, name):
    if expr.kind != "string" or not _IDENT_KEY.fullmatch(expr.token):
        expr.reject(f"use a literal result key for {name} (1 to 96 ASCII letters, digits or underscores)")
    return expr.token


def check_installation(body, registrations, callbacks):
    """A module-level return can skip an otherwise direct registration.

    Only walk the installation block. A handler's own early return is local
    to that invocation. Other direct calls keep their branch-inclusive grants.
    """
    def outcome(expr):
        """Return truth on continuing paths and a witness if none continue."""
        while expr.kind in ("group", "cast"):
            expr, = expr.children
        if expr.kind == "choice":
            condition, yes, no = expr.children
            truth, stop = outcome(condition)
            if stop:
                return None, stop
            if truth is not None:
                return outcome(yes if truth else no)
            # An unknown guard can select either arm. Only a failure on
            # both paths prevents the next registration.
            left, left_stop = outcome(yes)
            right, right_stop = outcome(no)
            if left_stop and right_stop:
                return None, expr
            if left_stop:
                return right, None
            if right_stop:
                return left, None
            return (left if left == right else None), None
        if expr.kind in ("statement", "call"):
            func, *args = expr.children
            name = func.path()
            if name == "error" or (name == "assert" and args and callbacks.truth(args[0]) is False):
                return None, expr
        return callbacks.truth(expr), None

    branches, loops, active = [], [], True
    stop = None
    for node in body:
        if stop is not None:
            if node in registrations:
                stop.reject(f"module control flow can skip {registrations[node]} at {node.line}:{node.column}. "
                            "Keep registrations ahead of module exits and loops")
            continue
        if node.kind == "split":
            active, other = callbacks.split(node, active, active, False)
            branches.append(other)
        elif node.kind == "alternative":
            active, branches[-1] = branches[-1], active
        elif node.kind == "join":
            active = branches.pop() or active
        elif node.kind == "loop":
            loops.append((active, node, set()))
        elif node.kind in ("break", "continue"):
            if active and loops:
                loops[-1][2].add(node.kind)
            active = False
        elif node.kind == "until":
            active = active or "continue" in loops[-1][2]
        elif node.kind == "end_loop":
            active, loop, jumps = loops.pop()
            if active and "break" not in jumps and callbacks.loop_kinds[loop] == "forever":
                stop = loop
        elif active and node.kind == "return":
            stop = node
        elif active:
            _, stop = outcome(node)


def infer(root, mode, index):
    """Collect complete direct chains. Return no report if any host reference escapes."""
    sites = []
    transactions, registrations = {}, {}
    states = set()
    callbacks, handlers, iterations = root.callbacks, {}, {}
    result_events = {row["requires_result"] for row in index[1].values() if "requires_result" in row}
    quest_events = {event for row in index[1].values() for event in row.get("quest_events", ())}
    claims, listeners, bindings = [], set(), set()
    fn_claims, fn_stack = {}, []

    def register_result(event, args):
        name = event.path()
        if not args:
            event.reject(f'add {{key = "..."}} to the {name} registration')
        fields = args[0].children
        if len(fields) < 2 or fields[0].kind != "string" or fields[0].token != "key":
            args[0].reject(f'use {{key = "..."}} for {name}')
        if len(fields) > 2:
            fields[2].reject(f"use only one key and no other filters for {name}")
        key = claim_key(fields[1], name)
        if (name, key) in listeners:
            fields[1].reject(f'duplicate {name} listener for key "{key}"')
        listeners.add((name, key))

    def record(node, name, binding_key=None):
        try:
            row = m7_api.grant_member(name, index[1], mode)
        except ValueError as error:
            if v5_only(name, index[1]):
                node.reject(V5_FILE)
            node.reject(str(error))
        site = dict(member=name, line=node.line, column=node.column)
        if binding_key is not None:
            site["binding_key"] = binding_key
        sites.append(site)
        return row

    def walk(node, handler=None):
        if node.kind in ("call", "statement"):
            if call(node, handler):
                node.reject("finish a Rule or Query chain directly, without an alias")
            return
        if node.kind == "field" and (path := node.path()) and v5_only(path, index[1]):
            node.reject(V5_FILE)
        if node.kind == "global" and node.token not in BUILTINS:
            node.reject(f"use a direct host call instead of an alias, import or dynamic reference to {node.token}")
        if node.kind == "local" and node.token in transactions:
            node.reject("use the transaction context directly in its callback")
        if node.kind in ("function", "local_function"):
            fn_stack.append(node)
            try:
                for child in node.children:
                    walk(child, None)
            finally:
                fn_stack.pop()
            return
        for child in node.children:
            walk(child, handler)

    def call(node, handler):
        # Resolve inside out. Only a direct receiver call can consume the
        # builder returned by the previous link. Plain calls return no builder.
        func, *args = node.children
        name = func.path()
        site = node
        builder = None
        if func.kind == "method":
            base, = func.children
            if base.kind == "call":
                builder = call(base, handler)
                if not builder:
                    func.reject("expected a direct Rule or Query builder")
                name, site = ":" + func.token, func
            elif base.kind == "local" and base.token in transactions:
                if handler != base.token:
                    base.reject("transaction context captured by a nested function")
                name = "tx:" + func.token
        if not name or name.split(".")[0] in BUILTINS:
            # Includes ordinary local calls, even if named like an API member.
            # Visit their entire callee to catch computed or escaped host values.
            walk(func, handler)
            if func.kind not in ("field", "method", "local", "global"):
                func.reject("use a direct call instead of a computed callee")
            for arg in args:
                walk(arg, handler)
            return

        binding_key = None
        if name == "Stage.ui.bind_consent_prompt":
            if node.kind != "statement" or len(args) != 1 or args[0].kind != "string" or args[0].token != "hierarchical_mandate":
                site.reject('use Stage.ui.bind_consent_prompt("hierarchical_mandate") at module scope')
            if any(previous["member"] == name for previous in sites):
                site.reject("duplicate consent prompt binding")
            binding_key = args[0].token
        if name in ("Stage.ui.bind_target", "Stage.ui.bind_objective", "Stage.ui.bind_panel", "Stage.input.bind_action",
                    "Stage.foley.bind_receipt"):
            if node.kind != "statement":
                site.reject("declare this binding at module scope")
            selector = binding(name, node, args)
            binding_key = args[0].token
            # A timeline skip and a dialogue skip can have disjoint focus.
            # A prompt field, however, still binds the same HUD target.
            identity = (selector if name == "Stage.input.bind_action" else name, binding_key)
            if identity in bindings:
                args[0].reject(f'duplicate {name} binding for key "{binding_key}"')
            bindings.add(identity)
            name = selector
        row = record(site, name, binding_key)
        if binding_key is not None or name in SIM_DECLARATIONS:
            registrations[node] = name
        if name == "Actor.by_role" and (len(args) != 1 or args[0].kind != "string" or not _IDENT_KEY.fullmatch(args[0].token)):
            site.reject("use one literal scenario role key for Actor.by_role")
        if name in ("Save.state", "Save.state_v2") and node.binding:
            states.add(node.binding)
        if "requires_result" in row:
            if len(args) != 4:
                site.reject(f"expected {row['signature']}")
            ordinal = "slot" if name == "Ai.reserve_affordance" else "seat"
            check_literal(args[2], f"{name} {ordinal}", 0xffff, minimum=0)
            entry = (site, name, row["requires_result"], claim_key(args[-1], name))
            claims.append(entry)
            if fn_stack:
                fn_claims.setdefault(fn_stack[-1], []).append(entry)
        if "quest_events" in row and transactions.get(handler, handler) not in row["quest_events"]:
            choices = " or ".join(row["quest_events"])
            site.reject(f"use {name} in an inline :confirmed_only():run handler for {choices} "
                        "with the matching quest occurrence")
        if row.get("requires_handler") and handler != row["requires_handler"]:
            site.reject(f"use {name} directly inside {row['requires_handler']}")
        if "literal_key_type" in row and (len(args) != 1 or args[0].kind != "string" or not args[0].token):
            site.reject(f"use one literal {row['literal_key_type']} from {row['definition_dependencies'][0]}")
        if name == "Entity.pos":
            site.reject("Entity.pos needs a typed Actor receiver to determine grants")
        if builder:
            namespace, used, signal_name = builder
            if row["namespace"] != namespace or name in used:
                site.reject("wrong builder method or repeated step")
            if signal_name in result_events and name in (":where", ":cooldown"):
                site.reject(f"remove {name} from {signal_name} and branch inside :run to handle every result")
            if name in FLOW_STEPS:
                if ":atomic" in used:
                    site.reject(f"SAP011 pilot: only :run follows :atomic(). Move {name} before :atomic()")
                later = FLOW_STEPS[FLOW_STEPS.index(name) + 1:]
                for step in later:
                    if step in used:
                        site.reject(f"SAP011 pilot: move {name} before {step} in the Rule.when chain")
            if name in (":cooldown", ":priority"):
                if len(args) != 1:
                    site.reject(f"SAP011 pilot: {name} expects one argument")
                check_literal(args[0], f"SAP011 pilot: {name}", 0xffffffff if name == ":cooldown" else 2, minimum=0)
            if name in FLOW_STEPS or name in QUERY_STEPS:
                builder = namespace, used | {name}, signal_name
            else:
                builder = None
            if name == ":run":
                if node.kind != "statement":
                    site.reject("register rules at module scope")
                registrations[node] = signal_name
            if name in (":run", ":where", ":each", ":filter") and (
                    len(args) != 1 or args[0].kind not in ("function", "local")):
                site.reject("expected a callback")
            if name in (":confirmed_only", ":atomic", ":filter_alive") and args:
                site.reject("unexpected builder arguments")
            if name in (":run", ":each"):
                callback = callbacks.resolve(args[0])
                if callback is None:
                    args[0].reject(f"use an inline {name} callback or a directly bound local function")
                if name == ":run":
                    handlers[callback] = ":atomic" in used or handlers.get(callback, False)
                else:
                    iterations.setdefault(callback, []).append(node)
                    # A direct synchronous iteration keeps its transaction
                    # or confirmed quest occurrence. No other closure does.
                    if args[0].kind == "function" and (handler in transactions or handler in quest_events):
                        for child in callback.children:
                            walk(child, handler)
                        return
            # Only the terminal callback carries its own event context.
            # A filter, another registration or a nested closure cannot lend one.
            if name == ":run" and ":confirmed_only" in used and args[0].kind == "function":
                for child in args[0].children:
                    walk(child, signal_name)
                return
        if name.startswith("Query."):
            builder = "sapphire.query", set(), None
        if name == "Rule.on":
            if node.kind != "statement":
                site.reject("register rules at module scope")
            if len(args) not in (2, 3) or not args[0].path():
                site.reject("expected Rule.on(event, [opts,] handler)")
            event = args[0]
            opts = args[1] if len(args) == 3 else None
            cb_node = args[-1]
            key = event.path()
            if error := m7_api.when_key_error(key, index[1], mode):
                event.reject(error)
            event_row = record(event, key)
            signal_name = event_row["event"]
            is_atomic = True
            is_confirmed = False
            req_key = None
            on_result = None
            _RULE_ON_OPTS = frozenset((
                "where", "cooldown", "priority", "confirmed_only", "atomic",
                "coalesce", "key", "on_result", "min_impulse_ns", "layer_mask", "min_slip",
            ))
            _RULE_PRIORITIES = frozenset(("critical", "gameplay", "flavor", "early", "normal", "late"))
            if opts is not None:
                if opts.kind != "record":
                    opts.reject("use a literal options record for Rule.on")
                seen_opt_keys = set()
                for k, v in zip(opts.children[::2], opts.children[1::2]):
                    if k.kind != "string":
                        k.reject("use named fields in Rule.on options")
                    if k.token in seen_opt_keys:
                        k.reject(f'duplicate Rule.on option "{k.token}"')
                    seen_opt_keys.add(k.token)
                    if k.token not in _RULE_ON_OPTS:
                        k.reject(f"unknown Rule.on option '{k.token}'")
                    if signal_name in result_events and k.token in ("where", "cooldown"):
                        k.reject(f"remove {k.token} from {signal_name} and branch inside Rule.on to handle every result")
                    raw = v
                    while raw.kind in ("cast", "group"):
                        raw, = raw.children
                    if k.token == "atomic":
                        if raw.kind != "boolean":
                            v.reject("Rule.on atomic must be a boolean literal")
                        is_atomic = raw.token != "false"
                    elif k.token == "confirmed_only":
                        if raw.kind != "boolean":
                            v.reject("Rule.on confirmed_only must be a boolean literal")
                        is_confirmed = raw.token == "true"
                    elif k.token == "where":
                        if raw.kind not in ("function", "local"):
                            v.reject("expected a callback for Rule.on where")
                    elif k.token == "cooldown":
                        check_literal(v, "SAP011 pilot: cooldown", 0xffffffff, minimum=0)
                    elif k.token == "priority":
                        if raw.kind == "string":
                            if raw.token not in _RULE_PRIORITIES:
                                v.reject(f'invalid Rule.on priority "{raw.token}"')
                        else:
                            check_literal(v, "SAP011 pilot: priority", 2, minimum=0)
                    elif k.token == "coalesce":
                        if raw.kind != "string" or raw.token not in ("none", "per_tick"):
                            v.reject('Rule.on coalesce must be "none" or "per_tick"')
                    elif k.token == "key":
                        req_key = claim_key(v, signal_name)
                    elif k.token == "on_result":
                        on_result = v
            if signal_name in result_events:
                if not req_key:
                    (opts or event).reject(f'add key = "..." to the {signal_name} registration')
                if (signal_name, req_key) in listeners:
                    (opts or event).reject(f'duplicate {signal_name} listener for key "{req_key}"')
                listeners.add((signal_name, req_key))
            if cb_node.kind not in ("function", "local"):
                cb_node.reject("expected a callback for Rule.on")
            callback = callbacks.resolve(cb_node)
            if callback is None:
                cb_node.reject("use an inline Rule.on callback or a directly bound local function")
            registrations[node] = signal_name
            handlers[callback] = is_atomic or handlers.get(callback, False)
            if opts is not None:
                for k, v in zip(opts.children[::2], opts.children[1::2]):
                    if k.token != "on_result":
                        walk(v, handler)
            if cb_node.kind == "function":
                child_handler = signal_name if is_confirmed else handler
                fn_stack.append(cb_node)
                try:
                    for child in cb_node.children:
                        walk(child, child_handler)
                finally:
                    fn_stack.pop()
            if on_result is not None:
                res_cb = callbacks.resolve(on_result)
                if res_cb is None:
                    on_result.reject("use an inline on_result callback or a directly bound local function")
                handlers[res_cb] = is_atomic or handlers.get(res_cb, False)
                if not req_key:
                    opts.reject('add key = "..." when using on_result')
                handler_result_evs = {
                    result_ev for _, _, result_ev, ckey in fn_claims.get(callback, ())
                    if ckey == req_key
                }
                for result_ev in sorted(handler_result_evs):
                    if (result_ev, req_key) in listeners:
                        opts.reject(f'duplicate {result_ev} listener for key "{req_key}"')
                    listeners.add((result_ev, req_key))
                if on_result.kind == "function":
                    fn_stack.append(on_result)
                    try:
                        for child in on_result.children:
                            walk(child, handler)
                    finally:
                        fn_stack.pop()
            return None
        if name in ("Rule.when", "Stage.events.when"):
            if len(args) not in ((1, 2) if name == "Rule.when" else (2,)) or not args[0].path():
                site.reject("expected a literal event key in the registration")
            event, *args = args
            key = event.path()
            if error := m7_api.when_key_error(key, index[1], mode):
                event.reject(error)
            record(event, key)
            if name == "Rule.when":
                if args and args[0].kind != "record":
                    args[0].reject("use a literal record for event filters")
                if key in result_events:
                    register_result(event, args)
                builder = "sapphire.flow", set(), key
        elif row.get("event") and not row.get("registration", "").startswith(name + "("):
            site.reject("use this event as a key in a when registration")

        if name == "Tx.run":
            if handler in transactions:
                site.reject("SAP013 pilot: nested Tx.run, use the outer transaction context for these checks")
            if len(args) != 1 or args[0].kind != "function" or not args[0].token:
                site.reject("use a single inline transaction callback with one parameter")
            transactions[args[0].token] = handler
            for child in args[0].children:
                walk(child, args[0].token)
            return
        if row.get("event") or name == "Stage.events.when" or row.get("expansion"):
            if node.kind != "statement":
                site.reject("register events at module scope")
            registrations[node] = key if name == "Stage.events.when" else name
            if len(args) != 1 or args[0].kind not in ("function", "local"):
                site.reject("expected a callback in the registration")
            if args[0].kind == "function":
                for child in args[0].children:
                    walk(child, name)
                return
        for arg in args:
            walk(arg, handler)
        return builder

    for node in root.children:
        walk(node)
    if registrations:
        check_installation(root.body, registrations, callbacks)
    named_effects = named_iteration_effects(iterations, states)
    for callback, atomic in handlers.items():
        check_rule_transactions(callback, atomic, callbacks, states=states, named_effects=named_effects)
    # Also cover named callbacks and queries outside direct Rule handlers.
    for callback in iterations:
        check_rule_transactions(callback, False, callbacks, iteration=True, states=states)
    # One source is one issuing scope. Wait for all chains to finish in a
    # module-level :run so a listener can appear before or after its claim.
    for site, name, event, key in claims:
        if (event, key) not in listeners:
            site.reject(f'register exactly one Rule.when({event}, {{key = "{key}"}}):run(...) for {name}')
    if not sites:
        raise ValueError("no direct host calls found")
    sites.sort(key=lambda site: (site["line"], site["column"]))
    report = m7_api.estimate_grants([site["member"] for site in sites], mode, index=index)
    report.update(scope="Direct call preview only. No execution, type check or authorization", sites=sites)
    return report


class EditSession:
    """Share a verified parser and inventory for one trusted batch of files.

    Start a new session after changing the toolchain or reference documents.
    Never cache user edits, their diagnostics or the strict analyzer probe.
    """
    def __init__(self):
        # One snapshot per selected design and one reference tree per starter.
        # A failed refresh never updates either entry.
        self._designs = {}
        self._references = {}

    def published(self, name):
        """Reread the design. Share extraction across unchanged Luau fences."""
        spec = m7_api.RUNTIME_STARTERS[name]
        if not spec.select:
            return m7_api.starter(name).rstrip("\n")
        source = spec.source.read_text(encoding="utf-8")
        old = self._designs.get(spec.source)
        if old is None or old[0] != source:
            m7_api.read_design(spec.source, self._designs, text=source)
        fences = self._designs[spec.source][1]
        return m7_api.starter(name, blocks={spec.source: fences}).rstrip("\n")

    def prime(self, sources):
        """Prepare missing published references only. A miss always falls back to reference()."""
        missing = {name: src for name, src in sources.items()
                   if name not in self._references or self._references[name][0] != src}
        for name, root in _group_trees(missing, self).items():
            self._references[name] = (missing[name], root)

    def reference(self, name, source):
        """The shape check reads only the unedited, trusted reference tree."""
        entry = self._references.get(name)
        if entry is None or entry[0] != source:
            entry = source, parse(source, binary=self.binary, edit=True)
            self._references[name] = entry
        return entry[1]

    @cached_property
    def binary(self):
        return parser_binary()

    @cached_property
    def index(self):
        return m7_api.inventory()

    def report(self, root, mode):
        # Nested records such as event producers can refer into the inventory.
        return deepcopy(infer(root, mode, self.index))


CHECK_ERRORS = (OSError, RuntimeError, ValueError, subprocess.SubprocessError)


def _preview_input(path):
    source = m7_edit.read_source(path)
    mode = source.split("\n", 2)[1].removeprefix("--@")
    if mode not in ("sim", "stage") or not source.startswith(f"--!strict\n--@{mode}\n"):
        raise ValueError("2:1: expected --@sim or --@stage")
    lines = source.split("\n", 3)
    if len(lines) >= 3 and (lines[2] == "--@grants" or lines[2].startswith("--@grants ")):
        parse_grants_header(source)
    return source, mode


def _require_declared(source, report):
    """A file that has a --@grants header must name every namespace that its calls need."""
    declared = parse_grants_header(source)
    if declared is not None:
        missing = [row["namespace"] for row in report["grants"] if row["namespace"] not in declared]
        if missing:
            raise ValueError(f"3:1: --@grants is missing {', '.join(missing)}")


def _preview(source, mode, session, root=None):
    if root is None:
        root = parse(source, binary=session.binary)
    report = session.report(root, mode)
    _require_declared(source, report)
    for context in report["contexts"]:
        if "declaration" in context:
            context["declaration_is_example"] = True
    return report


def preview(path, *, session=None):
    source, mode = _preview_input(path)
    return _preview(source, mode, session or EditSession())


def edit_diagnostics(error, path):
    """Keep Luau continuations with their primary diagnostic and preserve wrapper locations."""
    locations = re.compile(rf"^(?:(?P<source>{re.escape(str(path))}|pilot wrapper \(\w+\.luau\)|pilot import guard):)?"
                           r"(?P<line>\d+):(?P<column>\d+): (?P<message>.*)")
    entries = []
    for line in str(error).split("\n"):
        location = locations.match(line)
        if location:
            entries.append(dict(source=location["source"] or str(path), line=int(location["line"]),
                                column=int(location["column"]), message=location["message"]))
        elif entries:
            entries[-1]["message"] += "\n" + line
        else:
            entries.append(dict(source=None, line=None, column=None, message=line))
    return entries


def check_pilot(root, name, prefix, *, published=None):
    """Apply the same semantic checks to starter edits and trusted project installs."""
    spec = m7_api.STARTERS[name]
    if spec.mode == "sim":
        check_predicates(root)
    check_shapes(root, root if published is None else published,
                 signed_flags=spec.wrapper in ("ward", "ward_order"))
    m7_literals.check(root, name, prefix)
    if spec.mode == "sim":
        check_commands(root, knell=spec.wrapper == "sim", ward_order=spec.wrapper == "ward_order")
    elif spec.wrapper == "receipts":
        root.callbacks.installed_helpers(root, live_reads=RECEIPT_READS,
                                         handler="a Stage.events.tick_receipts callback")


def _snapshot(name, path):
    spec = m7_api.RUNTIME_STARTERS[name]
    result = dict(ok=False, starter=name, source=str(path), mode=spec.mode)
    try:
        body = m7_edit.read_body(spec.mode, path)
        return result, body, f"{m7_edit.STRICT}--@{spec.mode}\n{body}"
    except CHECK_ERRORS as error:
        result.update(phase="input", diagnostics=edit_diagnostics(error, path))
        return result, None, None


def _group_trees(sources, session, *, preview=False):
    """Map ordered snapshots to independent trees. Bound both input bytes and reply."""
    if not 2 <= len(sources) <= m7_edit.GROUP_LIMIT:
        return {}
    parts = []
    remaining = m7_edit.LIMIT
    for source in sources.values():
        data = source.encode("utf-8")
        remaining -= len(data)
        if remaining < 0:
            return {}
        parts.extend((len(data).to_bytes(4, "big"), data))
    packet = bytes([len(sources)]) + b"".join(parts)
    mode = "--batch-preview" if preview else "--batch-edit"
    try:
        run = subprocess.run([session.binary, mode], input=packet, capture_output=True, timeout=5)
        if run.returncode or run.stderr or len(run.stdout) > m7_edit.LIMIT or not run.stdout.endswith(b"\n"):
            return {}
        lines = run.stdout.split(b"\n")
        if len(lines) != len(sources) + 1:
            return {}
        trees = {}
        for i, line in zip(sources, lines):
            row = json.loads(line)
            if not isinstance(row, list) or row[:4] != ["root", 1, 1, ""]:
                return {}
            trees[i] = Expr(*row)
        return trees
    except CHECK_ERRORS + (TypeError, KeyError, IndexError, AttributeError):
        # Never print a group diagnostic at a guessed location. Reparse each
        # original snapshot, including duplicates, with the single-file helper.
        return {}


def _prepare_check(name, path, session, snapshot, root, published):
    """Keep the preview private until strict analysis of this snapshot succeeds."""
    result, body, source = snapshot
    if source is None:
        return result, None, None
    spec = m7_api.RUNTIME_STARTERS[name]
    phase = "pilot"
    try:
        if root is None:
            root = parse(source, binary=session.binary, edit=True)
        if published is None:
            published = session.published(name)
        template = m7_api.author_template(name)
        original = root if source == published else session.reference(name, published)
        check_pilot(root, name, template[0], published=original)
        phase = "grants"
        report = session.report(root, spec.mode)
        _require_declared(source, report)
    except CHECK_ERRORS as error:
        result.update(phase=phase, diagnostics=edit_diagnostics(error, path))
        return result, None, None
    return result, report, m7_edit.StrictEdit(body, spec.wrapper, path, template)


def _strict_errors(edits, analyzer, workers):
    """Run the original one-file command for each uncleared snapshot, in isolation."""
    clean = m7_edit.clean_indices(edits, analyzer)
    todo = [(i, edit) for i, edit in enumerate(edits) if i not in clean]

    def retry(entry):
        i, edit = entry
        try:
            m7_edit.analyze(edit.body, edit.wrapper, edit.path, analyzer, edit.template)
        except CHECK_ERRORS as error:
            return i, edit_diagnostics(error, edit.path)
        return i, None

    if workers > 1 and len(todo) > 1:
        # The workers receive only immutable snapshots. Each probe and analysis
        # runs in a separate temporary directory. Publication stays on the caller.
        from concurrent.futures import ThreadPoolExecutor
        try:
            with ThreadPoolExecutor(max_workers=min(workers, len(todo))) as pool:
                return dict(pool.map(retry, todo))
        except (OSError, RuntimeError):
            # Worker creation failed. Join any launched tasks before replaying.
            pass
    return dict(map(retry, todo))


def _check_group(jobs, analyzer, session, workers=1):
    snapshots = [_snapshot(name, path) for name, path in jobs]
    sources = {i: src for i, (_, _, src) in enumerate(snapshots) if src is not None}
    trees = _group_trees(sources, session)
    # Resolve published inputs only after parsing. Keep each exact snapshot
    # even if a repeated starter changes between document reads.
    published, originals = {}, {}
    for i in trees:
        name, path = jobs[i]
        try:
            published[i] = session.published(name)
        except CHECK_ERRORS as error:
            result = snapshots[i][0]
            result.update(phase="pilot", diagnostics=edit_diagnostics(error, path))
            snapshots[i] = (result, None, None)
            continue
        if sources[i] != published[i]:
            originals[name] = published[i]
    if len(originals) > 1:
        session.prime(originals)
    prepared = [_prepare_check(name, path, session, snapshots[i], trees.pop(i, None), published.get(i))
                for i, (name, path) in enumerate(jobs)]
    pending = [row for row in prepared if row[2] is not None]
    errors = _strict_errors([edit for _, _, edit in pending], analyzer, workers)
    for i, (result, report, _) in enumerate(pending):
        if errors.get(i) is not None:
            result.update(phase="strict", diagnostics=errors[i])
            continue
        result.update(report)
        result.update(ok=True, diagnostics=[], scope="Passed strict analysis and focused pilot checks. "
                      "Direct call preview only. No execution or authorization")
    return [result for result, _, _ in prepared]


def check_example(name, path, analyzer, *, session=None):
    """Check one immutable snapshot. Only return grant data if every step succeeds."""
    return _check_group([(name, path)], analyzer, session or EditSession())[0]


def _preview_group(jobs, session):
    """Preserve per-file input errors and modes. Never reopen a changed edit on fallback."""
    sources, modes, results = {}, {}, [None] * len(jobs)
    for i, (_, path) in enumerate(jobs):
        try:
            sources[i], modes[i] = _preview_input(path)
        except CHECK_ERRORS as error:
            results[i] = dict(ok=False, source=str(path), mode=None, phase="input",
                              diagnostics=edit_diagnostics(error, path))
    trees = _group_trees(sources, session, preview=True)
    for i, source in sources.items():
        path = jobs[i][1]
        try:
            report = _preview(source, modes[i], session, trees.pop(i, None))
            report.update(ok=True, source=str(path), diagnostics=[])
            results[i] = report
        except CHECK_ERRORS as error:
            results[i] = dict(ok=False, source=str(path), mode=modes[i], phase="grants",
                              diagnostics=edit_diagnostics(error, path))
    return results

def batch(requests, analyzer=None, *, jobs=1):
    """Validate all (starter, file) pairs first. Use None for every starter in a preview."""
    if type(jobs) is not int or not 1 <= jobs <= 8:
        raise ValueError("expected 1 to 8 strict analysis workers")
    if analyzer is None and jobs != 1:
        raise ValueError("parallel diagnostics require strict checks")
    inputs = []
    if analyzer is not None and not analyzer:
        raise ValueError("expected a nonempty --analyzer path")
    for name, path in requests:
        if name is None:
            if analyzer is not None:
                raise ValueError("--preview-many does not use --analyzer")
        elif name not in m7_api.RUNTIME_STARTERS:
            raise ValueError(f"unknown runtime starter {name!r}. Choose from {', '.join(m7_api.RUNTIME_STARTERS)}")
        elif analyzer is None:
            raise ValueError("--check needs --analyzer")
        if not path:
            raise ValueError("expected a nonempty source path")
        inputs.append((name, Path(path)))
    if not inputs:
        raise ValueError("expected at least one file")
    session = EditSession()
    results = []
    for start in range(0, len(inputs), m7_edit.GROUP_LIMIT):
        group = inputs[start:start + m7_edit.GROUP_LIMIT]
        if analyzer is None:
            results.extend(_preview_group(group, session))
        else:
            results.extend(_check_group(group, analyzer, session, jobs))
    return dict(ok=all(item["ok"] for item in results), results=results)


def _print_diagnostics(report):
    for item in report["diagnostics"]:
        prefix = "{source}:{line}:{column}: ".format(**item) if item["line"] else ""
        print(prefix + item["message"], file=sys.stderr)


def _print_preview(report):
    m7_api.print_estimate(report)
    for site in report["sites"]:
        key = f' key "{site["binding_key"]}"' if "binding_key" in site else ""
        print(f"  {site['line']}:{site['column']}  {site['member']}{key}")


def _print_batch(reports):
    for i, report in enumerate(reports, 1):
        label = f"[{i}/{len(reports)}] {report['source']}"
        if "starter" in report:
            label += f"  (starter {report['starter']}, {report['mode']})"
        elif report["mode"]:
            label += f"  ({report['mode']})"
        if report["ok"]:
            print(label)
            _print_preview(report)
        else:
            sys.stdout.flush()  # Keep preceding estimates first when both streams share a log.
            print(f"{label}  failed during {report['phase']}", file=sys.stderr)
            _print_diagnostics(report)


def main(argv=None):
    parser = argparse.ArgumentParser(
        description=__doc__, allow_abbrev=False,
        epilog="Try --preview-many knell.luau hud.luau --json or --check sim knell.luau "
               "--check stage hud.luau --analyzer /path/to/luau-analyze --json.")
    inputs = parser.add_mutually_exclusive_group(required=True)
    inputs.add_argument("--source", type=Path, action="append", help="one edited UTF-8 pilot file")
    inputs.add_argument("--preview-many", metavar="FILE", action=m7_api.SingleValue, nargs="+",
                        help="preview each file in order without strict analysis")
    inputs.add_argument("--check", metavar=("STARTER", "FILE"), action="append", nargs=2,
                        help="strictly check a runtime starter edit. Repeat for more files with one --analyzer")
    parser.add_argument("--check-example", action="append", choices=m7_api.RUNTIME_STARTERS,
                        help="strictly check --source in one starter context")
    parser.add_argument("--analyzer", action="append", help="Luau 0.740 luau-analyze for --check or --check-example")
    parser.add_argument("--jobs", type=int, choices=range(1, 9), action=m7_api.SingleValue, metavar="N",
                        help="allow 1–8 simultaneous diagnostic rechecks with --check (default 1)")
    parser.add_argument("--json", action="store_true",
                        help="include grant and source details. Batches return ok and ordered results, "
                             "with exit 1 if any file fails")
    args = parser.parse_args(argv)
    if any(len(option or []) > 1 for option in (args.source, args.check_example, args.analyzer)):
        parser.error("use only one source, starter and analyzer")
    if args.jobs is not None and not args.check:
        parser.error("--jobs requires --check")
    if args.preview_many or args.check:
        if args.check_example:
            parser.error("--check-example needs --source")
        requests = args.check or [(None, path) for path in args.preview_many]
        try:
            result = batch(requests, args.analyzer[0] if args.analyzer else None, jobs=args.jobs or 1)
        except ValueError as error:
            parser.error(str(error))
        if args.json:
            json.dump(result, sys.stdout, indent=2)
            print()
        else:
            _print_batch(result["results"])
        return 0 if result["ok"] else 1
    if bool(args.check_example) != bool(args.analyzer):
        parser.error("use --check-example and --analyzer together")
    if args.check_example:
        report = check_example(args.check_example[0], args.source[0], args.analyzer[0])
        if not report["ok"]:
            if args.json:
                print(json.dumps(report, indent=2))
            else:
                _print_diagnostics(report)
            return 1
    else:
        try:
            report = preview(args.source[0])
        except CHECK_ERRORS as error:
            message = str(error)[:512]
            print(message if message.isprintable() else message.encode("unicode_escape").decode(), file=sys.stderr)
            return 1
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_preview(report)
    return 0


if __name__ == "__main__":
    sys.exit(main())
