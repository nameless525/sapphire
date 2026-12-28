"""Check direct string filters and comparisons against a starter's closed event fields."""
import re


# Signal -> fixture payload and fields. Values come from the trusted wrapper,
# never from an edited file or from the one branch the example happens to take.
PAYLOADS = {
    "saddle": {"Events.mount_result": ("MountResult", ("operation", "outcome", "key"))},
    "whistle": {"Events.action_pressed": ("ActionPressed", ("key",))},
    "quest": {"Events.objective_changed": ("Change", ("objective", "outcome"))},
    "beacon": {"Events.objective_changed": ("Change", ("objective", "outcome"))},
    "surge": {"Events.field_reaction": ("Field", ("reaction",))},
    "scene": {
        "Stage.events.sequence_ready": ("StageSequenceReady", ("binding",)),
        "Stage.events.scene_ack": ("StageSceneAck", ("command", "error")),
    },
}

# These registrations share a Filter type, even when their payloads differ.
QUEST_FILTERS = {
    "quest": ("Events.quest_started", "Events.quest_failed", "Events.quest_completed", "Events.objective_changed"),
    "beacon": ("Events.objective_changed", "Events.quest_completed"),
}


def _extract_brace_body(prefix, name):
    """Extract the balanced `{ ... }` body of `type <name> = { ... }` (multiline-safe)."""
    match = re.search(rf"^type\s+{re.escape(name)}\s*=\s*\{{", prefix, re.MULTILINE)
    if not match:
        return None
    depth, i, n = 1, match.end(), len(prefix)
    in_str = None
    while i < n and depth > 0:
        ch = prefix[i]
        if in_str:
            if ch == "\\" and i + 1 < n:
                i += 2
                continue
            if ch == in_str:
                in_str = None
        else:
            if ch in ('"', "'"):
                in_str = ch
            elif ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
                if depth == 0:
                    return prefix[match.end():i]
        i += 1
    return None


def _extract_alias_rhs(prefix, name):
    """Extract single-line or multiline `type <name> = ...` literal union."""
    match = re.search(rf"^type\s+{re.escape(name)}\s*=\s*(.+)", prefix, re.MULTILINE)
    if not match:
        return ""
    lines = [match[1].strip()]
    pos = match.end()
    for line in prefix[pos:].splitlines():
        stripped = line.strip()
        if not stripped:
            continue
        if stripped.startswith("|") or lines[-1].endswith("|"):
            lines.append(stripped)
        else:
            break
    return " ".join(lines)


def choices(prefix, payload, fields):
    """Read the pilot's closed record fields and single/multiline literal unions."""
    body = _extract_brace_body(prefix, payload)
    qualifier = "" if payload == "Filter" else "read "
    values = {}
    for field in fields:
        match = (
            body is not None
            and re.search(rf"\b{qualifier}{re.escape(field)}\s*:\s*([^,\n;}}]+)", body)
        )
        spec = match[1].strip().removesuffix("?").strip() if match else ""
        if spec.isidentifier():
            spec = _extract_alias_rhs(prefix, spec).strip()
        if not re.fullmatch(r'"[^"\n\\]+"(?:\s*\|\s*"[^"\n\\]+")*', spec):
            raise ValueError(f"expected literal choices for pilot field {payload}.{field}")
        values[field] = tuple(re.findall(r'"([^"\n\\]+)"', spec))
    return values


def _match_registration(node):
    if node.kind not in ("statement", "call") or not node.children:
        return None
    callee, *args = node.children
    if callee.path() == "Stage.events.when" and len(args) == 2:
        return args[0].path(), None, (args[1],)
    if callee.path() == "Rule.on" and len(args) in (2, 3):
        opts = args[1] if len(args) == 3 and args[1].kind == "record" else None
        handlers = [args[-1]]
        if opts is not None:
            for k, v in zip(opts.children[::2], opts.children[1::2]):
                if k.kind == "string" and k.token == "where":
                    handlers.append(v)
        return args[0].path(), opts, handlers
    if callee.kind == "method" and callee.token == "run":
        handlers = []
        while callee.kind == "method":
            if callee.token in ("where", "run") and len(args) == 1:
                handlers.append(args[0])
            base, = callee.children
            if base.kind != "call":
                break
            callee, *args = base.children
        if callee.path() == "Rule.when" and args:
            return args[0].path(), args[1] if len(args) == 2 else None, handlers
    return None


def registrations(root):
    """Yield the signal, filter and handlers of every direct or nested registration."""
    def walk(node):
        reg = _match_registration(node)
        if reg is not None:
            yield reg
            return
        for child in node.children:
            yield from walk(child)

    yield from walk(root)


def uncast(node):
    while node.kind == "cast":
        node, = node.children
    return node


def check_choice(literal, label, allowed):
    if literal.kind == "string" and literal.token not in allowed:
        actual = f'"{literal.token}"' if literal.token else "string literal"
        options = ", ".join(f'"{value}"' for value in allowed)
        literal.reject(f"unknown {label} {actual}, expected {options}")


def check(root, name, prefix):
    schemas = {signal: choices(prefix, *record) for signal, record in PAYLOADS.get(name, {}).items()}
    filters = QUEST_FILTERS.get(name, ())
    keys = choices(prefix, "Filter", ("key",))["key"] if filters else ()
    # Parameter identity is its declaration site. This follows captures through
    # nested functions while ignoring unrelated locals with the same spelling.
    bindings = {}
    for signal, record, handlers in registrations(root):
        if signal in filters and record and record.kind == "record":
            for key, value in zip(record.children[::2], record.children[1::2]):
                if key.token == "key":
                    check_choice(uncast(value), f"{signal} Rule.when.key", keys)
        if signal in schemas:
            for fn in handlers:
                if fn.kind == "function" and fn.token:
                    bindings[fn.token] = signal
    if not bindings:
        return

    def check_comparison(comparison, active):
        field, literal = map(uncast, comparison.children)
        if field.kind == "string":
            literal, field = field, literal
        if literal.kind != "string":
            return
        if field.kind == "field":
            key = field.token
        elif field.kind == "index" and uncast(field.children[1]).kind == "string":
            # A literal record index is equivalent here, but it is still
            # a computed selector for host call and grant inference.
            key = uncast(field.children[1]).token
        else:
            return
        target = uncast(field.children[0])
        if target.kind != "local" or target.token not in active:
            return
        signal = active[target.token]
        allowed = schemas[signal].get(key)
        if allowed:
            check_choice(literal, f"{signal} {key}", allowed)

    # Walk in lexical statement/expression order so a later reassignment cannot
    # hide an earlier typo on the original handler parameter.
    active = dict(bindings)

    def walk(node):
        if node.kind in ("equal", "unequal"):
            check_comparison(node, active)
        for child in node.children:
            walk(child)
        if node.kind in ("write", "local_write"):
            # Reassigning the parameter after its RHS evaluates can change what
            # subsequent field reads refer to.
            active.pop(node.token, None)

    walk(root)
