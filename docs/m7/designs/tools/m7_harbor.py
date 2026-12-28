"""Link five trusted pilot exports for one offline Harbor Watch playthrough.

The setup describes this example only. No SDK manifest, edits or imports.
Add --analyzer to check each linked source in its strict pilot wrapper.
"""
import argparse
import json
import math
from pathlib import Path
import re
import subprocess
import sys
import tempfile

if __package__:
    from . import m7_api, m7_needs, m7_project
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api
    import m7_needs
    import m7_project


PROJECT = m7_api.PILOT / "harbor.json"
FIXTURE = m7_api.PILOT / "tests" / "harbor.luau"
MODULES = ("whistle_map", "whistle_input", "whistle", "quest", "beacon")
LISTENERS = {
    "whistle_input": [],
    "whistle": ["Events.action_pressed"],
    "quest": ["Events.quest_started", "Events.quest_failed", "Events.quest_completed"],
    "beacon": ["Events.objective_changed", "Events.quest_completed"],
}


def load():
    def unique(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError(f"Duplicate harbor.json key {key}")
            result[key] = value
        return result

    return json.loads(PROJECT.read_text(encoding="utf-8"), object_pairs_hook=unique)


def _expect(value, expected, path="harbor"):
    if isinstance(expected, dict) and isinstance(value, dict):
        for key, field in expected.items():
            _expect(value.get(key), field, f"{path}.{key}")
        for extra in value.keys() - expected.keys():
            raise ValueError(f"Unexpected {path}.{extra}")
    elif isinstance(expected, list) and isinstance(value, list) and sorted(value, key=str) == sorted(expected):
        return
    elif type(value) is not type(expected) or value != expected:
        raise ValueError(f"{path} requires {expected!r}")


def check_setup(project, grants=None):
    """Check fixed story ownership. Bind runtime grants once sources have passed."""
    if not isinstance(project, dict):
        raise ValueError("expected an object in harbor.json")
    # These are the literal symbols and graph supported by the five exports
    # and the walkthrough. Reject mismatches before launching the VM.
    submitted = project.get("grants")
    if not isinstance(submitted, dict) or any(
            not isinstance(row, list) or any(not isinstance(value, str) for value in row)
            for row in submitted.values()):
        raise ValueError("harbor.grants requires a list of names per module")
    if grants is not None:
        _expect(submitted, grants, "harbor.grants")
    _expect({key: value for key, value in project.items() if key != "grants"}, {
        "action": dict(key="whistle", context="play", route="project_action",
                       owner="whistle_input", listener="whistle"),
        "quest": dict(key="harbor_watch", repeatable=True, start_on_first_rise="signal_heard",
                      initial="recover_lens", on_fail="light_beacon", lights=2, reward_per_completion=1),
        "public_flags": ["signal_heard", "used_diagram", "harbor_veteran"],
        "diagram": "beacon_diagram",
    })


def _preflight(project, authors, analyzer=None, *, _batch=None):
    # Recompute the grants from the very sources we link, including producers
    # and the named Stage route. Cook owns a declaration, never a runtime mask.
    checks = _batch if _batch is not None else m7_project.Preflight()
    edits = [] if analyzer is not None or _batch is not None else None
    grants = {}
    simulations = {}
    for name, source in authors.items():
        root, report = checks.check(name, source, strict_edits=edits)
        if report is None:
            continue
        grants[name] = [row["namespace"] for row in report["grants"]]
        events = [row["event"] for row in report["subscriptions"]]
        _expect(events, LISTENERS[name], f"{name}.listeners")
        if report["mode"] == "sim":
            simulations[name] = root

    check_setup(project, grants)
    for name, root in simulations.items():
        try:
            _rules(name, root, project["action"]["key"])
        except ValueError as error:
            raise ValueError(f"{name}.luau:{error}") from error
    if _batch is not None:
        _batch.collect("harbor", edits, (), {})
    else:
        m7_project.analyze_installs(edits, analyzer)


def _action_predicate(callback, action_key):
    # The standalone whistle fixture also delivers "wave". Harbor admits
    # only its own action, matched against this callback's parameter.
    label = "Events.action_pressed :where"
    message = f'{label} requires an inline predicate returning event.key == "{action_key}"'
    # A local initializer can have the same expression as a predicate
    # without returning it. Require the comparison as the sole return value.
    if (callback.kind != "function" or not callback.token or len(callback.body) != 2 or
            callback.body[1].kind != "return" or callback.body[1].token != "single"):
        callback.reject(message)
    comparison = callback.body[0]
    if comparison.kind != "equal":
        comparison.reject(message)
    field, value = comparison.children
    if field.kind != "field" or field.token != "key":
        field.reject(message)
    event, = field.children
    if event.kind != "local" or event.token != callback.token:
        event.reject(message)
    m7_project.literal(value, action_key, f"{label} event.key")


def _rules(name, root, action_key):
    # A namespace mask alone cannot distinguish a failed quest from a
    # completed one, a duplicate listener or a different quest's filter.
    events = []
    # The expression-only view omits control flow. A module-level early
    # return or loop could skip later registrations despite a matching mask.
    for node in root.body:
        if node.kind in ("return", "loop") and len(events) < len(LISTENERS[name]):
            node.reject("keep all Harbor rule registrations ahead of module-level returns and loops")
        if node.kind != "statement":
            continue
        member, methods = m7_needs.chain(node)
        if (member != "Rule.when" or ("atomic" in methods) != (name != "whistle") or
                ("confirmed_only" in methods) != (name == "beacon")):
            node.reject("unexpected rule or delivery mode")
        if name == "whistle" and methods != ["run", "where"]:
            node.reject(f'Events.action_pressed requires one :where for "{action_key}" followed by :run')
        for method in methods:
            if name == "whistle" and method == "where":
                _action_predicate(node.children[1], action_key)
            node = node.children[0].children[0]
        _, event, *filters = node.children
        events.append(event.path())
        if len(filters) != int(name != "whistle"):
            node.reject("unexpected Rule.when filter count")
        if filters:
            m7_project.literal(filters[0], {"key": "harbor_watch"}, f"{name}.Rule.when")
    _expect(events, LISTENERS[name], f"{name}.registrations")


_LUAU_KEYWORDS = frozenset({
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function",
    "if", "in", "local", "nil", "not", "or", "repeat", "return", "then",
    "true", "until", "while",
})
_LUAU_IDENT = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")


def luau_literal(value):
    """Serialize a Python JSON-compatible value into valid Luau 0.740 literal syntax."""
    if value is None:
        return "nil"
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int):
        return str(value)
    if isinstance(value, float):
        if not math.isfinite(value):
            raise ValueError(f"Non-finite float {value!r} cannot be serialized to Luau")
        return repr(value)
    if isinstance(value, str):
        out = ['"']
        for ch in value:
            code = ord(ch)
            if ch == "\\":
                out.append("\\\\")
            elif ch == '"':
                out.append('\\"')
            elif ch == "\n":
                out.append("\\n")
            elif ch == "\r":
                out.append("\\r")
            elif ch == "\t":
                out.append("\\t")
            elif code < 0x20 or code == 0x7F:
                out.append(f"\\u{{{code:x}}}")
            else:
                out.append(ch)
        out.append('"')
        return "".join(out)
    if isinstance(value, (list, tuple)):
        return "{" + ", ".join(luau_literal(item) for item in value) + "}"
    if isinstance(value, dict):
        parts = []
        for k, v in value.items():
            if not isinstance(k, str):
                raise ValueError(f"Luau table key must be string, got {type(k).__name__}")
            if _LUAU_IDENT.match(k) and k not in _LUAU_KEYWORDS:
                parts.append(f"{k} = {luau_literal(v)}")
            else:
                parts.append(f"[{luau_literal(k)}] = {luau_literal(v)}")
        return "{" + ", ".join(parts) + "}"
    raise ValueError(f"Unsupported value for Luau literal: {type(value).__name__}")


def assemble(project=None, *, analyzer=None):
    project = load() if project is None else project
    authors = {name: m7_api.starter(name) for name in MODULES}
    _preflight(project, authors, analyzer)

    setup = [f"local {key} = {luau_literal(project[key])}" for key in ("action", "quest")]
    setup.append(f'local diagram = {luau_literal(project["diagram"])}')
    source = FIXTURE.read_text(encoding="utf-8")
    for name, body in [("setup", "\n".join(setup)), *authors.items()]:
        marker = f"-- <{name}>"
        if source.count(marker) != 1:
            raise ValueError(f"Expected one {marker} in {FIXTURE.name}")
        source = source.replace(marker, body if name == "setup" else body.split("\n", 2)[2])
    return source


TRACE = (
    "Harbor Watch | whistle -> signal_heard -> harbor_watch\n"
    "Watch 1 | missed lens, 2 manual lights, 1 reward, learned beacon_diagram\n"
    "Watch 2 | missed lens, 1 diagram light + 1 manual light, 1 reward, harbor_veteran\n"
    "Reloaded 2 watches, 2 rewards, patrol released\n"
)


def run(project=None, *, runner=None, analyzer=None):
    source = assemble(project, analyzer=analyzer)
    with tempfile.TemporaryDirectory(prefix="sapphire-harbor-") as work:
        path = Path(work) / FIXTURE.name
        path.write_text(source, encoding="utf-8")
        result = m7_project.launch([path], runner)
    if result.returncode:
        raise ValueError(result.stderr.strip() or "Harbor Watch failed")
    trace, _, status = result.stdout.rpartition("OK pilot ")
    if status.strip() != str(path) or trace != TRACE:
        raise ValueError("Missing or incomplete Harbor Watch trace")
    return trace


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--analyzer", help="trusted Luau 0.740 luau-analyze executable")
    args = parser.parse_args()
    try:
        print(run(analyzer=args.analyzer), end="")
    except (ValueError, OSError, RuntimeError, subprocess.SubprocessError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
