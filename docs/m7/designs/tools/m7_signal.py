"""Run the published Signal Watch and Echo Drill walkthroughs offline.

With --check DIR, statically check trusted copies of whistle_map.luau,
whistle_input.luau, signal_quest.luau and signal_hud.luau. Edit the action,
quest, objective and HUD string keys (1–96 ASCII letters, digits or underscores)
and the literal count (1–4294967295). Keep the play route, layout and calls.
The map and quest define the keys. Diagnostics use 1-based lines and UTF-8
byte columns. Stale references include an exclusive end_line/end_column,
the original text with LF line breaks and the suggested replacement.
No edits are executed, imported or written.
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile

if __package__:
    from . import m7_api, m7_edit, m7_needs, m7_project
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api
    import m7_edit
    import m7_needs
    import m7_project


FIXTURE = m7_api.PILOT / "tests" / "signal_project.luau"
PROJECTS = {
    "signal": ("signal_watch", "answer", "watch_progress", 2),
    "echo": ("echo_drill", "respond", "echo_progress", 3),
}
STAGE = {"whistle_input": 0x02, "signal_hud": 0x21}
TRACES = {
    "signal": (
        "signal_watch.answer | whistle -> watch_progress | 0/2 -> 1/2 -> clear\n"
        "signal_watch | restored pending press, 1 completion, restart 0/2\n"
    ),
    "echo": (
        "echo_drill.respond | whistle -> echo_progress | 0/3 -> 1/3 -> 2/3 -> clear\n"
        "echo_drill | restored pending press, 1 completion, restart 0/3\n"
    ),
}
TRACE = "".join(TRACES.values())


def _renames(project):
    return [(f'"{old}"', f'"{new}"') for old, new in zip(PROJECTS["signal"][:3], PROJECTS[project][:3])
            if old != new]


def _author(name, project):
    source = m7_api.starter(name)
    if project == "echo" and name in ("signal_quest", "signal_hud"):
        edits = _renames(project)
        if name == "signal_quest":
            edits.append((f'count = {PROJECTS["signal"][3]}', f'count = {PROJECTS[project][3]}'))
        for before, after in edits:
            if source.count(before) != 1:
                raise ValueError(f"Expected one {before} in {name}")
            source = source.replace(before, after)
    return source


def _quest(quest, objective, widget, count, action):
    return {
        "Define.quest": (dict(key=quest, repeatable=True,
                              objectives=[dict(key=objective, count=count, on_action=action)]),),
        "Stage.define.ui": (widget, dict(anchor="top_left", size=[240, 18], radius=6,
                                        theme_token="accent_crimson")),
    }


def _hud(quest, objective, widget):
    return {"Stage.ui.bind_objective": (widget, dict(quest=quest, objective=objective))}


def _declarations(project):
    values = PROJECTS[project]
    return {"signal_quest": _quest(*values, "whistle"), "signal_hud": _hud(*values[:3])}


MODULES = (*m7_project.INPUT, *_declarations("signal"))


def _grants(name, report):
    if name in STAGE and (int(report["namespace_mask"], 16) != STAGE[name] or
                          int(report["stage_event_mask"], 16) or report["subscriptions"]):
        raise ValueError(f"Unexpected grants or listeners in {name}")


def _assemble(projects, analyzer):
    checks = m7_project.Preflight()
    edits = [] if analyzer is not None else None

    def install(source, name, calls, project="signal"):
        author = _author(name, project)
        _, report = checks.check(name, author, calls=calls, renames=_renames(project), strict_edits=edits)
        _grants(name, report)
        marker = f"-- <{name}>"
        if source.count(marker) != 1:
            raise ValueError(f"Expected one {marker} in {FIXTURE.name}")
        return source.replace(marker, author.split("\n", 2)[2])

    # The two walkthroughs share the same verified map and binding snapshot.
    shared = FIXTURE.read_text(encoding="utf-8")
    for name, calls in m7_project.INPUT.items():
        shared = install(shared, name, calls)
    linked = {}
    for project in projects:
        source = shared
        for name, calls in _declarations(project).items():
            source = install(source, name, calls, project)
        linked[project] = source
    m7_project.analyze_installs(edits, analyzer)
    return linked


def assemble(project="signal", *, analyzer=None):
    if project not in TRACES:
        raise ValueError("Unknown practice project")
    return _assemble([project], analyzer)[project]


def run(*, runner=None, analyzer=None):
    linked = _assemble(TRACES, analyzer)
    with tempfile.TemporaryDirectory(prefix="sapphire-signal-") as work:
        paths, expected = [], []
        for name, trace in TRACES.items():
            path = Path(work) / f"{name}.luau"
            path.write_text(linked[name], encoding="utf-8")
            paths.append(path)
            expected.append(f"{trace}OK pilot {path}\n")
        result = m7_project.launch(paths, runner)
    if result.returncode:
        raise ValueError(result.stderr.strip() or "Practice quest failed")
    if result.stdout != "".join(expected):
        raise ValueError("Missing or incomplete practice quest trace")
    return TRACE


def check(directory, *, analyzer=None, _batch=None):
    """Link the five references in one snapshot before doing any strict analysis."""
    result = dict(ok=False, analyzed=False, diagnostics=[])
    project, declarations, references = {}, {}, []

    def key(symbol, *, define=False):
        def capture(node, label):
            if node.kind != "string" or not m7_needs._IDENT_KEY.fullmatch(node.token):
                node.reject(f"{label} needs a literal {symbol} key (1–96 ASCII letters, digits or underscores)")
            site = dict(file=str(path), line=node.line, column=node.column)
            if _batch is not None:
                _batch.literal("signal", symbol, node.token, path, node, source)
            if define:
                project[symbol] = node.token
                declarations[symbol] = site
            else:
                references.append((symbol, node, site, source))
        return capture

    def count(node, label):
        if node.kind != "number":
            node.reject(f"{label} needs a literal whole number in 1..4294967295")
        m7_needs.check_literal(node, label, 0xffffffff)
        project["count"] = int(float(node.token))

    calls = {
        **m7_project.input_calls(key("action", define=True), key("action")),
        "signal_quest": _quest(key("quest", define=True), key("objective", define=True),
                               key("hud", define=True), count, key("action")),
        "signal_hud": _hud(key("quest"), key("objective"), key("hud")),
    }
    edits = [] if analyzer is not None or _batch is not None else None
    grants = {}
    path = directory
    try:
        checks = _batch if _batch is not None else m7_project.Preflight()
        for name, schema in calls.items():
            path = directory / (name + ".luau")
            mode = m7_api.STARTERS[name].mode
            body = m7_edit.read_body(mode, path)
            source = f"{m7_edit.STRICT}--@{mode}\n{body}"
            _, report = checks.check(name, source, calls=schema, path=path, strict_edits=edits)
            _grants(name, report)
            if name in STAGE:
                grants[name] = {field: report[field] for field in ("namespace_mask", "stage_event_mask")}

        for symbol, node, site, snapshot in references:
            actual = node.token
            expected = project[symbol]
            if actual != expected:
                result["diagnostics"].append(dict(
                    **site, symbol=symbol, actual=actual, expected=expected, declaration=declarations[symbol],
                    **m7_project.repair_span(node, snapshot, expected),
                    message=f'{symbol} key "{actual}" does not match "{expected}"',
                    repair=f'Replace this literal with "{expected}".'))
        if _batch is not None or (analyzer is not None and not result["diagnostics"]):
            names = zip(("whistle", *PROJECTS["signal"][:3]), ("action", "quest", "objective", "hud"))
            renames = [(f'"{old}"', f'"{project[symbol]}"') for old, symbol in names]
            if _batch is not None:
                _batch.collect("signal", edits, renames, project)
            else:
                for edit in m7_project.replay(edits, analyzer, renames):
                    path = edit.path
                    m7_edit.analyze(edit.body, edit.wrapper, path, analyzer, edit.template)
        if result["diagnostics"]:
            return result
    except (ValueError, OSError, RuntimeError, subprocess.SubprocessError) as error:
        for diagnostic in m7_needs.edit_diagnostics(error, path):
            diagnostic["file"] = diagnostic.pop("source") or str(path)
            result["diagnostics"].append(diagnostic)
        return result
    result.update(ok=True, analyzed=analyzer is not None, project=project, grants=grants)
    return result


def _print_check(result):
    if result["ok"]:
        strict = "strict analysis passed" if result["analyzed"] else "strict analysis skipped"
        print("OK {quest}.{objective} | {action} -> {hud} | count {count}".format(**result["project"]))
        print(f"5 references checked, {strict}. No execution or authorization.")
        return
    for item in result["diagnostics"]:
        prefix = "{file}:{line}:{column}: ".format(**item) if item["line"] else ""
        print(prefix + item["message"], file=sys.stderr)
        if "declaration" in item:
            where = "{file}:{line}:{column}".format(**item["declaration"])
            print(f'  Declared at {where}. {item["repair"]}', file=sys.stderr)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--check", action=m7_api.SingleValue, metavar="DIR", type=Path,
                        help="check the four local files without execution")
    parser.add_argument("--analyzer", action=m7_api.SingleValue, metavar="PATH",
                        help="also run trusted Luau 0.740 luau-analyze")
    parser.add_argument("--json", action="store_true", help="print --check results and diagnostics as JSON")
    args = parser.parse_args(argv)
    if args.check is not None:
        result = check(args.check, analyzer=args.analyzer)
        if args.json:
            print(json.dumps(result, indent=2))
        else:
            _print_check(result)
        return int(not result["ok"])
    if args.json:
        parser.error("--json requires --check DIR")
    try:
        print(run(analyzer=args.analyzer), end="")
    except (ValueError, OSError, RuntimeError, subprocess.SubprocessError) as error:
        parser.error(str(error))
    return 0


if __name__ == "__main__":
    sys.exit(main())
