"""Check an edited pair or replay the two trusted Ward Order modules in separate hosts.

Stale references include one-based lines and UTF-8 byte columns, an exclusive
end_line/end_column, the original text with LF line breaks and the suggested
replacement. No edits are executed or written.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile

if __package__:
    from . import m7_api as api, m7_needs as needs, m7_edit as edit, m7_project as project
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api as api
    import m7_needs as needs
    import m7_edit as edit
    import m7_project as project


MODULES = ("ward_order", "ward_panel")
TRACE = "Ward Order: 15 beats, 1 accepted order, first released panel at tick 420.\n"
ERRORS = (ValueError, OSError, RuntimeError, subprocess.SubprocessError)

# The reference and the replay must not follow an accidental in-place edit.
# Review these alongside changes to either published lesson.
PUBLISHED = {
    "ward_order": "1e9987a7ead367f6823e178183685d62467e20d1a578ffbd834e2bef1eed180c",
    "ward_panel": "cd42a3d1a6c8c50ce63d2d92ac5925d2ca97020bbe0d98d998e43b9e58221192",
}


def _published(name):
    source = api.starter(name)
    if sha256(source.encode("utf-8")).hexdigest() != PUBLISHED[name]:
        raise ValueError(f"Restore the published {name}.luau before checking the lesson. "
                         "Keep edits in a separate directory and use --check DIR.")
    return source


def _calls(root, path):
    if root.kind in ("call", "statement") and root.children and root.children[0].path() == path:
        yield root
    for child in root.children:
        yield from _calls(child, path)


def _signed(node, label):
    result = needs.check_literal(node, label, 2147483647, -2147483648)
    if result is None:
        node.reject(f"{label} requires a literal signed 32-bit value")
    return result


def _lesson(root, expected):
    """Check only the named lesson. Other valid rule forms can use --check in m7_needs."""
    writes = list(_calls(root, "World.set_flag"))
    if not writes:
        move = next(_calls(root, "Combat.force_move"), root)
        move.reject('follow Combat.force_move with World.set_flag("ward_answered", 1) in the atomic handler')
    if len(writes) != 1:
        writes[1].reject("keep only one atomic answer write after Combat.force_move")
    if len(writes[0].children) != 3:
        writes[0].reject("pass exactly the answer flag key and signed value to World.set_flag")
    _, key, value = writes[0].children
    if (key.kind != "string" or not re.fullmatch("[A-Za-z0-9_]{1,96}", key.token)
            or key.token == "ward_lit"):
        key.reject("use a distinct literal answer key (1–96 ASCII letters, digits or underscores)")
    answer = _signed(value, "answer")
    if not answer:
        value.reject("zero means unanswered. Use the same nonzero signed integer in the write and the panel")
    # Compare ordered call/condition/control shapes against a *trusted* template.
    # Keep declaration identity, allow a renamed local and reject extra effects.
    # This is an offline lesson guard, not semantic equivalence for arbitrary code.
    standard, = _calls(expected, "World.set_flag")
    _, read = _calls(expected, "World.flag")
    read_key = None
    locals_by_binding = {}

    def match(n, ref, predicate=False):
        nonlocal read_key
        if ref is standard.children[2]:
            return  # already checked by _signed
        if n.kind == "group" and len(n.children) == 1:
            match(n.children[0], ref, predicate)
            return
        if ref is standard.children[1]:
            return  # the write declares the answer key
        if ref is read.children[1] and n.kind == "string" and n.token:
            read_key = n  # link both consumers to the write in the same pass
            return
        if ref.kind == "function" and any(_calls(ref, "World.flag")):
            predicate = True
        left, right = getattr(n, "body", n.children), getattr(ref, "body", ref.children)
        if ref.binding is not None:
            locals_by_binding[ref.binding] = n.binding
        wanted = locals_by_binding.get(ref.token) if ref.kind == "local" else ref.token
        # A one-parameter callback carries a source-dependent binding ID.
        # These two trusted callbacks never read their event. Compare every
        # expression in the body and all actual local references as before.
        if ref.kind == "function" and not ref.token:
            wanted = n.token
        if ((n.kind, n.condition, len(left), n.token) != (ref.kind, ref.condition, len(right), wanted)
                or (n.binding is None) != (ref.binding is None)):
            if predicate:
                n.reject('keep the Ward predicate. Use return World.flag("ward_lit") >= 1 and '
                         f'World.flag("{key.token}") == 0')
            if ref.kind == "string":
                n.reject(f'expected the literal "{wanted}" in the linked lesson')
            if ref.kind == "local":
                n.reject("use the same local returned by Actor.by_role throughout the guard and move")
            if ref.kind in ("method", "field", "global"):
                n.reject(f"the linked lesson expects {wanted!r} here")
            n.reject("keep one Rule.when(Events.beat):where(...):atomic():run(...) with the live-role guard, "
                     "Combat.force_move and World.set_flag in that order")
        for x, y in zip(left, right):
            match(x, y, predicate)

    match(root, expected)
    return dict(role="ward_guard", move="overhead", trigger="ward_lit", answer=key.token,
                value=answer, panel="ward_reply"), (key, value), read_key


def check(directory, *, analyzer=None, _batch=None):
    """Read each file once. Never run user edits or advertise grants after a failed link."""
    path = Path(directory)
    result = dict(ok=False, analyzed=False, diagnostics=[])
    edits, grants = [], {}
    try:
        checks = _batch if _batch is not None else project.Preflight()
        name = MODULES[0]
        path = Path(directory) / (name + ".luau")
        source = edit.STRICT + "--@sim\n" + edit.read_body("sim", path)
        expected = needs.parse(_published(name), binary=checks.binary, edit=True)
        root, report = checks.check(name, source, path=path,
                                    strict_edits=edits, published=expected)
        values, sites, read_key = _lesson(root, expected)
        if (report["namespace_mask"] != "0x08008045"
                or [item["event"] for item in report["subscriptions"]] != ["Events.beat"]):
            root.reject("expected exactly the Ward beat and its five domains")
        grants[name] = dict(namespace_mask=report["namespace_mask"], event="Events.beat")
        sim_path = path
        if _batch is not None:
            for symbol, site in zip(("answer", "value"), sites):
                _batch.literal("ward", symbol, values[symbol], path, site, source)

        def field(symbol, site, consumer):
            expected = values[symbol]

            def capture(node, label):
                actual = _signed(node, label) if symbol == "value" else node.token
                if symbol == "answer" and (node.kind != "string" or not actual):
                    node.reject(f'expected the literal answer flag "{expected}"')
                if _batch is not None:
                    _batch.literal("ward", symbol, actual, path, node, source)
                if actual != expected:
                    result["diagnostics"].append(dict(file=str(path), line=node.line, column=node.column,
                        symbol=symbol, expected=expected, actual=actual, consumer=consumer,
                        **project.repair_span(node, source, expected),
                        declaration=dict(file=str(sim_path), line=site.line, column=site.column),
                        message=f"{consumer} {symbol} must match the atomic answer write",
                        repair=f"Use {json.dumps(expected)} here."))
            return capture

        field("answer", sites[0], "predicate")(read_key, "World.flag")
        name = MODULES[1]
        path = Path(directory) / (name + ".luau")
        source = edit.STRICT + "--@stage\n" + edit.read_body("stage", path)
        clause = dict(flag=field("answer", sites[0], "panel"),
                      equals=field("value", sites[1], "panel"))
        calls = {"Stage.ui.bind_panel": (values["panel"], dict(visible_when=clause))}
        root, report = checks.check(name, source, calls=calls, path=path,
                                    strict_edits=edits)
        if report["namespace_mask"] != "0x00000021" or int(report["stage_event_mask"], 16) or report["subscriptions"]:
            root.reject("expected one static panel without subscriptions")
        grants[name] = {key: report[key] for key in ("namespace_mask", "stage_event_mask")}
        if _batch is not None or (analyzer is not None and not result["diagnostics"]):
            change = (('"ward_answered"', json.dumps(values["answer"])),)
            if _batch is not None:
                _batch.literal("ward", "panel", values["panel"], path, root.children[0].children[1], source)
                _batch.collect("ward", edits, change, values)
            else:
                for snapshot in project.replay(edits, analyzer, change):
                    path = snapshot.path
                    edit.analyze(snapshot.body, snapshot.wrapper, path, analyzer, snapshot.template)
        if result["diagnostics"]:
            return result
    except ERRORS as error:
        for issue in needs.edit_diagnostics(error, path):
            issue["file"] = issue.pop("source") or str(path)
            if issue["message"].startswith("SAP013 pilot: discarded"):
                issue["message"] = ("Ward Order requires :atomic() between :where(...) and :run(...). "
                                    "Keep both commands inside that handler.")
            if issue["line"] is None and issue["message"].startswith(f"{path}: "):
                issue["message"] = issue["message"][len(str(path)) + 2:]
            result["diagnostics"].append(issue)
        return result
    result.update(ok=True, analyzed=analyzer is not None, project=values, grants=grants)
    return result

# Only the fixed trusted sources reach either VM. The driver validates an
# ordered, typed host projection between them. No actor identity crosses.
_EMIT = """
local originalBeat = beat
local function observedBeat(tick: number, space: number, beforeCommit: (() -> ())?)
    originalBeat(tick, space, beforeCommit)
    print("ward-answer", tick, answered)
end
beat = observedBeat
"""

_CONSUME = """
cut += 1
shown, last = false, 0
assert(viewer == 1 and grants == REQUIRED)
local first = 0
for _, row in ipairs({ROWS}) do
    local tick, value = row[1], row[2]
    local previous = shown
    check(snapshot(tick, false, value), previous)
    local released = snapshot(tick, true, value)
    release(released)
    assert(last == tick and shown == (tick >= 420))
    if shown and first == 0 then first = tick end
    check(snapshot(tick, true, 0), shown)
end
assert(first == 420)
local oldRelease = snapshot(480, true, 1)
access(2, REQUIRED)
assert(not shown)
access(1, REQUIRED)
check(oldRelease, false)
check(snapshot(480, true, 1), true)
cut += 1
shown, last = false, 0
check(oldRelease, false)
check(snapshot(30, true, 0), false)
print("ward-first", first)
"""


def _host(name, work, runner, analyzer, marker, injection):
    source = api.assemble(name, author=_published(name))
    if source.count(marker) != 1:
        raise ValueError(f"Missing or ambiguous {name} host hook")
    path = Path(work) / (name+".luau")
    path.write_text(source.replace(marker, injection), encoding="utf-8")
    if analyzer is not None:
        api.typecheck(analyzer, path)
    result = project.launch([path], runner)
    if result.returncode or result.stderr:
        raise ValueError(result.stderr.strip() or f"{name} failed")
    lines = result.stdout.splitlines()
    if not lines or lines[-1] != f"OK pilot {path}":
        raise ValueError(f"{name} incomplete")
    return lines[:-1]


def _projection(lines):
    if len(lines) != 16 or lines[-1] != "pilot ward_order\t10\t7\t1":
        raise ValueError("incomplete order trace")
    rows = []
    for i, line in enumerate(lines[:-1], 1):
        tick = 30*i
        expected = -2 if i == 3 else int(i >= 14)
        if line != f"ward-answer\t{tick}\t{expected}":
            raise ValueError(f"wrong confirmed answer at tick {tick}")
        # Insert only canonical decimal integers after exact trace matching.
        _, time, value = line.split("\t")
        rows.append("{"+str(int(time))+","+str(int(value))+"}")
    return ", ".join(rows)


def run(*, runner=None, analyzer=None):
    linked = check(api.PILOT)
    if not linked["ok"] or linked["project"]["value"] != 1 or linked["project"]["answer"] != "ward_answered":
        raise ValueError(f"unexpected published Ward inputs {linked!r}")
    with tempfile.TemporaryDirectory(prefix="sapphire-ward-") as work:
        lines = _host(MODULES[0], work, runner, analyzer, "-- <ward-release>", _EMIT)
        sink = _CONSUME.replace("ROWS", _projection(lines))
        outcome = _host(MODULES[1], work, runner, analyzer, "-- <ward-sink>", sink)
        if outcome != ["pilot ward_panel\t1", "ward-first\t420"]:
            raise ValueError("wrong released panel timeline")
    return TRACE


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--check", type=Path, action=api.SingleValue, metavar="DIR",
                        help="link ward_order.luau and ward_panel.luau without running them")
    parser.add_argument("--analyzer", action=api.SingleValue, metavar="PATH",
                        help="also run trusted Luau 0.740 luau-analyze")
    parser.add_argument("--json", action="store_true", help="print --check results as JSON")
    args = parser.parse_args(argv)
    if args.check is not None:
        result = check(args.check, analyzer=args.analyzer)
        if args.json:
            print(json.dumps(result, indent=2))
        elif result["ok"]:
            status = "strict analysis passed" if result["analyzed"] else "strict analysis omitted"
            print("Linked {role} to {panel} through {answer} == {value}.".format(**result["project"]))
            print(f"Two modules checked, {status}. No execution or authorization.")
        else:
            for item in result["diagnostics"]:
                where = "{file}:{line}:{column}".format(**item) if item["line"] else item["file"]
                print(f'{where}: {item["message"]}', file=sys.stderr)
                if "declaration" in item:
                    target = "{file}:{line}:{column}".format(**item["declaration"])
                    print(f'  Written at {target}. {item["repair"]}', file=sys.stderr)
        return int(not result["ok"])
    if args.json:
        parser.error("--json requires --check DIR")
    try:
        print(run(analyzer=args.analyzer), end="")
    except ERRORS as exc:
        parser.error(str(exc))
    return 0


if __name__ == "__main__":
    sys.exit(main())
