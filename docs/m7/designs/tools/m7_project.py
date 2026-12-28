"""Preflight the trusted installers shared by the offline Luau walkthroughs."""
import json
from pathlib import Path
import re
import subprocess
import sys

if __package__:
    from . import m7_api, m7_edit, m7_needs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api
    import m7_edit
    import m7_needs


# Both hosts install exactly one map and one binding. Cook declarations
# have no runtime grant mask. The Stage route is inferred from the binding.
def input_calls(action, binding):
    return {
        "whistle_map": {"Stage.define.input_map": (dict(key=action, context="play", route="project_action"),)},
        "whistle_input": {"Stage.input.bind_action": (binding, dict(op="project_action"))},
    }


INPUT = input_calls("whistle", "whistle")


def repair_span(node, source, expected):
    """Describe a literal replacement in the checked snapshot. Never reread the file."""
    data = source.encode("utf-8")
    lines = data.split(b"\n")

    def offset(line, column):
        return sum(len(row) + 1 for row in lines[:line - 1]) + column - 1

    start = offset(node.line, node.column)
    end = offset(node.end_line, node.end_column)
    original = data[start:end]
    replacement = json.dumps(expected)
    if type(expected) is int and (b"::" in original or b"--" in original):
        # Keep type assertions and comments around a checked signed literal.
        # A negative replacement beside a unary minus must not start a comment.
        leaf, value = node, expected
        while leaf.kind in ("group", "cast", "minus"):
            if leaf.kind == "minus":
                value = -value
            leaf, = leaf.children
        before = data[start:offset(leaf.line, leaf.column)].decode("utf-8")
        after = data[offset(leaf.end_line, leaf.end_column):end].decode("utf-8")
        number = f"({value})" if value < 0 and before.endswith("-") else str(value)
        replacement = before + number + after
    return dict(end_line=node.end_line, end_column=node.end_column,
                original=original.decode("utf-8"), replacement=replacement)


def literal(node, expected, label):
    """Match closed project data, allowing a checker at selected leaves."""
    if callable(expected):
        expected(node, label)
        return
    if isinstance(expected, dict):
        if node.kind != "record":
            node.reject(f"{label} requires a record with fields {', '.join(sorted(expected))}")
        remaining = set(expected)
        items = iter(node.children)
        for key, value in zip(items, items):
            if key.token not in remaining:
                key.reject(f"unexpected or duplicate {label} field {key.token!r}")
            remaining.remove(key.token)
            literal(value, expected[key.token], f"{label}.{key.token}")
        if remaining:
            node.reject(f"missing {label} fields: {', '.join(sorted(remaining))}")
        return
    if isinstance(expected, list):
        if node.kind != "array" or len(node.children) != len(expected):
            count = "one item" if len(expected) == 1 else f"{len(expected)} items"
            node.reject(f"{label} requires a list with exactly {count}")
        for i, (value, item) in enumerate(zip(node.children, expected), 1):
            literal(value, item, f"{label}[{i}]")
        return
    if isinstance(expected, str) and node.kind == "string" and node.token == expected:
        return
    if type(expected) is bool and node.kind == "boolean" and node.token == str(expected).lower():
        return
    if type(expected) is int and node.kind == "number" and float(node.token) == expected:
        return
    node.reject(f"{label} requires {expected!r}")


def specialize(template, renames):
    """Rename quoted keys in the trusted wrapper simultaneously, never in the edit."""
    replacements = dict(renames)
    return tuple(re.sub(r'"[a-zA-Z0-9_]+"', lambda match: replacements.get(match[0], match[0]), part)
                 for part in template)


def replay(edits, analyzer, renames=()):
    """Only silent strict groups may skip individual, source-mapped diagnostics."""
    if renames:
        renames = dict(renames)
        edits = [edit._replace(template=specialize(edit.template, renames)) for edit in edits]
    clean = m7_edit.clean_indices(edits, analyzer)
    for i, edit in enumerate(edits):
        if i not in clean:
            yield edit


def analyze_installs(edits, analyzer):
    """Check every trusted installer before it can reach the walkthrough VM."""
    if analyzer is not None:
        for edit in replay(edits, analyzer):
            m7_edit.analyze(edit.body, edit.wrapper, edit.path, analyzer, edit.template)


class Preflight(m7_needs.EditSession):
    """Share one verified parser and D35 inventory across a whole run."""

    def __init__(self, analyzer=None):
        self.analyzer = analyzer

    def _reference(self, name, source, root):
        original = m7_api.starter(name).rstrip("\n")
        return root if source.rstrip("\n") == original else m7_needs.parse(
            original, binary=self.binary, edit=True)

    def _declarations(self, root, mode, calls):
        for node, (member, values) in zip(root.children, calls.items()):
            if (node.kind != "statement" or node.children[0].path() != member or
                    len(node.children) != 1 + len(values)):
                node.reject(f"expected a direct {member} declaration with {len(values)} argument(s)")
            if mode == "cook":
                m7_api.grant_member(member, self.index[1], mode)
            for arg, expected in zip(node.children[1:], values):
                literal(arg, expected, member)
        if len(root.children) != len(calls):
            site = root.children[len(calls)] if len(root.children) > len(calls) else root
            site.reject(f"expected only {', '.join(calls)}")

    def check(self, name, source, *, calls=None, renames=(), path=None, strict_edits=None, published=None):
        """Use a linked lesson's verified reference AST when it is already available."""
        spec = m7_api.STARTERS[name]
        header = f"--!strict\n--@{spec.mode}\n"
        path = path or Path(name + ".luau")
        try:
            if not source.startswith(header):
                raise ValueError(f"1:1: expected a strict {spec.mode} starter")
            if self.analyzer is not None and strict_edits is not None:
                raise ValueError("select either immediate or linked strict analysis")
            declarations_only = spec.mode in ("cook", "stage")
            root = m7_needs.parse(source, binary=self.binary, edit=True, declarations_only=declarations_only)
            if declarations_only:
                if calls is None:
                    if name not in INPUT:
                        raise ValueError(f"missing project declarations for {name}")
                    calls = INPUT[name]
                self._declarations(root, spec.mode, calls)
            template = m7_api.author_template(name)
            if spec.mode == "sim":
                # An edit cannot define its own closed Rule or Query options.
                if published is None:
                    published = self._reference(name, source, root)
                m7_needs.check_pilot(root, name, template[0], published=published)
            report = None
            if spec.mode != "cook":
                report = self.report(root, spec.mode)
                for context in report["contexts"]:
                    if "required_capability" in context:
                        member = context["member"]
                        site = next(site for site in report["sites"] if site["member"] == member)
                        raise ValueError(f"{site['line']}:{site['column']}: {member} requires "
                                         f"{context['required_capability']}, which this project does not grant")
        except ValueError as error:
            raise ValueError(f"{path}:{error}") from error
        if self.analyzer is not None:
            m7_edit.analyze(source[len(header):].rstrip("\n"), spec.wrapper, path, self.analyzer,
                            specialize(template, renames))
        elif strict_edits is not None:
            # Defer the exact body and wrapper until all project keys are linked.
            strict_edits.append(m7_edit.StrictEdit(source[len(header):].rstrip("\n"), spec.wrapper, path,
                                                   specialize(template, renames) if renames else tuple(template)))
        return root, report


def launch(paths, runner):
    if runner is None:
        runner = [sys.executable, "-ISB", str(Path(__file__).with_name("luau_check.py")), "--pilot"]
    return subprocess.run([*runner, *paths], capture_output=True, text=True, timeout=120)
