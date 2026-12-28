"""Check selected Luau lessons together without executing edits.

Signal and Ward come from --check DIR. Harbor supplies its published story.
With Signal, Harbor uses the same edited map and input binding exactly once.
--m6-ward compares the Ward response with the unchanged M6 flag convention.
Fixed keys take priority over local rename suggestions. Apply any
related_repairs with the reported replacement in the same source snapshot.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import sys
from typing import NamedTuple

if __package__:
    from . import m7, m7_api, m7_edit, m7_harbor, m7_needs, m7_project, m7_signal, m7_ward
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7
    import m7_api
    import m7_edit
    import m7_harbor
    import m7_needs
    import m7_project
    import m7_signal
    import m7_ward


LESSONS = ("signal", "ward", "harbor")
# Ownership below applies only to these fixed stories. Review any changes
# before claiming that all public writes have been accounted for.
HARBOR_STORY = {
    "whistle": "ce28fdbc99b4fd171ea9f8c76e1d7d622b8e33dea771c7b5ed00fefb2f97ca1d",
    "quest": "82a72310fa349c75a61335821cabd8809365868d5978447f672edf74b64ba9eb",
    "beacon": "1d74e4660c99c4bd175131653474b72cfa01cd31b47b4003cfb211994e46e201",
}
WARD_REFERENCE = "4aee1aaee375e10e34b6fc1e17b08b90ef66b5fb"


class _Literal(NamedTuple):
    actual: object
    path: Path
    node: m7_needs.Expr
    source: str

    def site(self):
        return dict(file=str(self.path), line=self.node.line, column=self.node.column)

    def repair(self, expected):
        return dict(**self.site(), actual=self.actual, expected=expected,
                    **m7_project.repair_span(self.node, self.source, expected))


class _Batch(m7_project.Preflight):
    """Own a single link operation. No cross-request cache."""

    def __init__(self):
        super().__init__()
        self.sources = {}
        self.checked = {}
        self.projects = {}
        self.literals = {}
        self.edits = []

    def _reference(self, name, source, root):
        # Only the fixed, hash-verified Harbor modules can use their own
        # first parse as a reference. Never reread a mutable pilot file.
        if name in HARBOR_STORY:
            return root
        return super()._reference(name, source, root)

    def check(self, name, source, **options):
        if name in self.checked:
            # Only Harbor may reuse Signal's already checked input pair.
            if name not in m7_project.INPUT or source != self.sources[name] or options.get("calls"):
                raise ValueError(f"conflicting declarations of {name}")
            root, report = self.checked[name]
            self._declarations(root, m7_api.STARTERS[name].mode, m7_project.INPUT[name])
            return root, report
        if name in HARBOR_STORY and sha256(source.encode()).hexdigest() != HARBOR_STORY[name]:
            raise ValueError(f"restore the published {name}.luau before checking Harbor")
        pair = super().check(name, source, **options)
        self.sources[name] = source
        self.checked[name] = pair
        return pair

    def literal(self, lesson, symbol, actual, path, node, source):
        # Both lessons register the declaration before its readers, including
        # readers that agree with a declaration the selected registry forbids.
        self.literals.setdefault((lesson, symbol), []).append(_Literal(actual, path, node, source))

    def collect(self, lesson, edits, renames, project):
        self.projects.setdefault(lesson, project)
        # Specialize within this lesson. Replacing the same spelling across
        # other lessons would also rename unrelated flags or objectives.
        for edit in edits:
            if renames:
                edit = edit._replace(template=m7_project.specialize(edit.template, renames))
            self.edits.append(edit)

    def modules(self):
        if len(self.edits) != len(self.sources):
            raise ValueError("missing source snapshot for strict analysis")
        rows = {}
        for name, source in self.sources.items():
            row = dict(mode=m7_api.STARTERS[name].mode,
                       sha256=sha256(source.rstrip("\n").encode()).hexdigest())
            report = self.checked[name][1]
            if report is not None:
                row["estimate"] = {key: report[key] for key in ("namespace_mask", "stage_event_mask")
                                   if key in report}
                row["estimate"]["events"] = [s["event"] for s in report["subscriptions"]]
            rows[name] = row
        return rows


def _conflicts(batch, legacy, references):
    """Compare decoded literals within the same registry and owning scope."""
    errors = []
    blocked = set()
    projects = batch.projects

    def flag(owner, symbol, other, message, repair, expected=None):
        blocked.add((owner, symbol))
        declaration, *readers = batch.literals[owner, symbol]
        issue = dict(**declaration.site(), symbol=symbol, actual=declaration.actual,
                     declaration=other, message=message, repair=repair)
        if expected is not None:
            issue.update(declaration.repair(expected))
            related = [r.repair(expected) for r in readers if r.actual != expected]
            if related:
                issue["related_repairs"] = related
        errors.append(issue)

    def harbor(pointer):
        return dict(file=str(m7_harbor.PROJECT), pointer=pointer)

    signal = projects.get("signal")
    ward = projects.get("ward")
    story = projects.get("harbor")
    if signal and ward and signal["hud"] == ward["panel"]:
        flag("signal", "hud", batch.literals["ward", "panel"][0].site(), "Ward already owns this panel key.",
             "Rename the HUD in signal_quest and signal_hud together.")
    if signal and story:
        if signal["action"] != story["action"]["key"]:
            flag("signal", "action", harbor("/action/key"), "Harbor needs the shared whistle action.",
                 'Replace this literal with "whistle" or leave Harbor out.', story["action"]["key"])
        if signal["quest"] == story["quest"]["key"]:
            flag("signal", "quest", harbor("/quest/key"), "Harbor already owns this quest.",
                 "Rename the quest in signal_quest and signal_hud together.")
    if ward and story and ward["answer"] in story["public_flags"]:
        index = story["public_flags"].index(ward["answer"])
        flag("ward", "answer", harbor(f"/public_flags/{index}"), "Harbor also owns this saved flag.",
             "Choose a separate flag for both Ward reads and the atomic write.")
    if legacy:
        if WARD_REFERENCE != m7.M6_LINE47:
            raise ValueError("review M6 Ward flag ownership against the new line 47 reference")
        script = "crates/sapphire_script/test_content/dialogue-flag.luau"

        def old(file, line):
            return dict(revision=WARD_REFERENCE, file=file, line=line)

        if ward["answer"] == "met_guide":
            flag("ward", "answer", old("content/dialogue/ward_guide.dialogue.ron", 17),
                 "Guide dialogue already writes met_guide and can suppress the Ward response.",
                 'Use "ward_answered" here.', "ward_answered")
        elif ward["answer"] != "ward_answered":
            flag("ward", "answer", old(script, 13), "This answer key needs a save migration.",
                 'Use "ward_answered" here or design and test the migration separately.', "ward_answered")
        if ward["value"] != 1:
            flag("ward", "value", old(script, 19), "The M6 response writes signed +1.",
                 "Use 1 here or design and test the migration separately.", 1)
    # A stale reference can follow its local declaration only if that declaration
    # is available in the combined registry. Leave independent repairs intact.
    errors.extend(issue for lesson, issue in references if (lesson, issue["symbol"]) not in blocked)
    return errors


def _issues(error, path):
    for row in m7_needs.edit_diagnostics(error, path):
        row["file"] = row.pop("source") or str(path)
        yield row


def check(directory, projects, *, analyzer=None, m6_ward=False):
    """Report all ownership conflicts before starting the optional strict analyzer."""
    problems = []
    failed = dict(ok=False, analyzed=False, diagnostics=problems)
    directory = Path(directory)
    path = directory
    selected = tuple(projects)
    batch = _Batch()
    resolved = batch.projects
    references = []
    try:
        if not selected or any(n not in LESSONS for n in selected) or len(set(selected)) != len(selected):
            raise ValueError("select signal, ward or harbor at most once each")
        if m6_ward and "ward" not in selected:
            raise ValueError("--m6-ward requires the ward project")
        for label, lesson in (("signal", m7_signal), ("ward", m7_ward)):
            if label in selected:
                row = lesson.check(directory, _batch=batch)
                for issue in row["diagnostics"]:
                    if "symbol" in issue:
                        references.append((label, issue))
                    else:
                        problems.append(issue)
        if problems:
            return failed
        if "harbor" in selected:
            path = m7_harbor.PROJECT
            story = m7_harbor.load()
            m7_harbor.check_setup(story)
            resolved["harbor"] = {k: story[k] for k in ("action", "quest", "public_flags", "diagram")}
        problems.extend(_conflicts(batch, m6_ward, references))
        if problems:
            return failed
        if "harbor" in selected:
            authors = {n: batch.sources[n] if n in batch.sources else m7_api.starter(n)
                       for n in m7_harbor.MODULES}
            m7_harbor._preflight(story, authors, _batch=batch)
        modules = batch.modules()
        if analyzer is not None:
            for edit in m7_project.replay(batch.edits, analyzer):
                try:
                    m7_edit.analyze(edit.body, edit.wrapper, edit.path, analyzer, edit.template)
                except m7_needs.CHECK_ERRORS as error:
                    problems.extend(_issues(error, edit.path))
            if problems:
                return failed
    except m7_needs.CHECK_ERRORS as error:
        problems.extend(_issues(error, path))
        return failed
    requirements = ["Check the signed project grants and run the required replay separately."]
    if "signal" in resolved and "harbor" in resolved:
        requirements.append("One action binding feeds native objective progress before the Sim listener. "
                            "Sign and budget both recipients. Settlement is independent.")
    if "signal" in resolved and "ward" in resolved:
        requirements.append("Verify panel placement, slots and simultaneous visibility in the target layout.")
    if m6_ward:
        requirements.append("Verify ward_guard identity and migrate once. Keep the legacy handler out of this route.")
    return dict(ok=True, analyzed=analyzer is not None, diagnostics=[], projects=resolved,
                m6_ward_reference=WARD_REFERENCE if m6_ward else None, modules=modules, requirements=requirements)


def _location(row):
    site = row["file"]
    if "pointer" in row:
        return site + "#" + row["pointer"]
    if row.get("line") is not None:
        site += f":{row['line']}"
        if "column" in row:
            site += f":{row['column']}"
    if "revision" in row:
        site += f" at {row['revision']}"
    return site


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--check", type=Path, action=m7_api.SingleValue, required=True, metavar="DIR")
    parser.add_argument("--projects", nargs="+", choices=LESSONS, required=True, action=m7_api.SingleValue)
    parser.add_argument("--m6-ward", action="store_true")
    parser.add_argument("--analyzer", action=m7_api.SingleValue, metavar="PATH")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    result = check(args.check, args.projects, analyzer=args.analyzer, m6_ward=args.m6_ward)
    if args.json:
        print(json.dumps(result, indent=2))
    elif result["ok"]:
        strict = "strict analysis passed" if result["analyzed"] else "strict analysis omitted"
        print(f"Linked {len(result['modules'])} modules, {strict}. No execution or authorization.")
        for note in result["requirements"]:
            print(note)
    else:
        for issue in result["diagnostics"]:
            print(f"{_location(issue)}: {issue['message']}", file=sys.stderr)
            if "declaration" in issue:
                print(f"  See {_location(issue['declaration'])}.", file=sys.stderr)
            if "repair" in issue:
                print(issue["repair"], file=sys.stderr)
            for change in issue.get("related_repairs", ()):
                print(f"  {_location(change)}: Also use {change['replacement']}.", file=sys.stderr)
    return 0 if result["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
