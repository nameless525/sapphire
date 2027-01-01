#!/usr/bin/env python3
"""Look up M7 packages, early interfaces and work slices in one live design snapshot."""
import argparse
from collections import defaultdict
from functools import cached_property
from itertools import islice
import json
from pathlib import Path
import sys

if __name__ == "__main__":
    sys.dont_write_bytecode = True
    sys.path.append(str(Path(__file__).resolve().parent))

if __package__:
    from . import m7, m7_staffing
else:
    import m7
    import m7_staffing


PLAN = "m7-plan.md"
REGISTER = "m7-acceptance.md"
PACKAGE_FIELDS = ("specification", "done_when", "verification_and_fallback", "record", "phase", "baseline_days",
                  "original_days", "build_days", "verification_days", "estimate_basis")
GUIDANCE = (
    f"M6 {m7.M6_TAG} handoff unverified. See {PLAN}#m6-handoff.",
    f"Check applicable G1–G10 on every change (Exit 5). Recheck Exit 28 and final evidence. "
    f"See {REGISTER}#global-invariants. At final repeat the shared sequence, S39 and "
    f"the S47 ten-year run. Require both arms of independent S108 campaign evidence at Exit 62 and the continuous S125 trial at Exit 65. See {REGISTER}#mixed-transition.",
)


def _copy_evidence(value):
    """Detach shared JSON records, including the helpers inside an assignment."""
    if type(value) is dict:
        return {k: _copy_evidence(v) for k, v in value.items()}
    if type(value) is list:
        return [_copy_evidence(v) for v in value]
    return value


class WorkIndex:
    """One validated snapshot. All file references are relative to designs/."""

    def __init__(self):
        sources = {}
        self.packages, self.gates, scenarios, _, exits = m7.parse(sources=sources)
        edges, self.phase, typed, _ = m7.graph(self.packages, self.gates, scenarios)
        self.children = m7_staffing.successors(edges)
        self.support = defaultdict(list)
        for name, info in m7.supporting_inputs().items():
            for key in info["consumers"]:
                self.support[key].append(name)
        self._edges = edges
        joined = m7.release_barriers(edges, self.phase)
        self.release = {k: sorted(joined[k] - refs) for k, refs in edges.items()}
        self.barriers = defaultdict(lambda: defaultdict(list))
        for kind, links in typed.items():
            for producer, consumer in links:
                self.barriers[consumer][kind].append(producer)

        self.lines = {}
        self._scenario_checks = {}
        for number, row in sources.pop(m7.D / REGISTER):
            key = m7.unbold(row[0])
            self.lines[key] = number
            if key in scenarios:
                # Early scenarios have separate fixture and required-result cells.
                self._scenario_checks[key] = " | ".join(row)
        self.plan_lines = {m7.unbold(row[0]): n for n, row in sources.pop(m7.D / PLAN)
                           if m7.unbold(row[0]) in self.packages}
        self.designs = {}
        # Only the verified package-map table links count. D numbers in file
        # names and unlinked labels elsewhere in the same document can collide.
        for path, rows in sources.items():
            expected = None
            for n, row in rows:
                if row[0] == "ID" and row[-1].lower() == "scope & key mechanisms":
                    expected = n + 2
                elif n == expected:
                    key = row[0].split("[", 1)[1].split("]", 1)[0]
                    self.designs[key] = dict(path=path.relative_to(m7.D).as_posix(), line=n, scope=row[-1])
                    expected += 1
        m7.require(self.plan_lines.keys() == self.packages.keys() == self.designs.keys(), "Missing M7 work source")
        self.receipts = defaultdict(dict)
        self.exits = defaultdict(dict)
        self._index_evidence(scenarios, exits)
        self.integration = m7.m7_integration.build(m7, self.packages, scenarios, exits,
                                                    verify=False, designs=self.designs)
        self._receipt_modules = {}
        self.progress = m7.load_progress(self.phase)

    @cached_property
    def schedule(self):
        """Historical five-owner comparison only."""
        return m7_staffing.compare(self.packages, self._edges, self.phase)[1]

    @cached_property
    def delivery(self):
        # The delivery solver itself constructs a WorkIndex for its inputs.
        # Build only on demand and reuse this validated snapshot.
        if __package__:
            from . import m7_delivery
        else:
            import m7_delivery
        return m7_delivery.build(index=self)

    def qualification(self, node):
        return m7.m7_qualification.brief(self.delivery, node, self.packages.get(node, {"scenarios":[] }))

    def release_hold(self, node):
        """The dates assume gates pass immediately. Keep the actual holds visible."""
        if self.phase[node] == "A":
            return f"Verify the M6 {m7.M6_TAG} handoff at D0 before M7-A implementation."
        if self.phase[node] == "H":
            return m7.BEFORE_H
        holds = ["Require A.receipt before integration."]
        if node in m7.CAMPAIGN_RECEIPT["consumers"]:
            holds.append(m7.campaign_receipt_text(m7.CAMPAIGN_RECEIPT, "starting work"))
            if node == "LC8":
                holds.append(f"Allow {self.delivery['content_days']:g} working days after that receipt. "
                             f"Require all four signed content deliveries before LC8, earliest day "
                             f"{self.delivery['production_ready']:g}.")
        if self.phase[node] == "S":
            holds.append("Hold H for signed S108 evidence from both arms, Exits 63 and 64 and the signed S125 rehearsal.")
        return " ".join(holds)

    @cached_property
    def delivery_note(self):
        plan = self.delivery
        return (f"The {plan['strategy']} engineering path takes {plan['engineering_path']:g} days. "
                f"With overlapping production the plan takes {plan['days']:g} {plan['units']}, "
                "excluding extra waits. Shift H until the S evidence is signed.")

    def _index_evidence(self, scenarios, exits):
        by_scenario = m7.scenario_receipts(self.packages, scenarios, exits)
        for sid, participants in by_scenario.items():
            for key, receipt in participants.items():
                self.receipts[key][sid] = dict(line=self.lines[sid], **receipt)
        for eid, row in exits.items():
            for p, sid, q in m7.checkpoint_links(row):
                for key, receipt in by_scenario[sid].items():
                    if q not in receipt["roles"]:
                        continue
                    result = self.exits[key].setdefault(eid, dict(line=self.lines[eid], checkpoints={}, reviews={}))
                    m7.append_evidence(result, p, sid, q)

    def _handoff(self, key):
        # Every interface feeds at least its parent. A direct consumer can
        # itself be an interface. Use its own paid slot and finish.
        jobs = self.delivery["jobs"]
        job = jobs[key]
        consumers = self.children[key]
        first = min(jobs[k]["start"] for k in consumers)
        return dict(phase=self.phase[key], parent=key.split(".")[0],
                    stage=job["stage"], lead=job["lead"], start_day=job["start"], ready_day=job["end"],
                    planned_days=job["planned_days"], first_consumer_start_day=first,
                    first_consumers=sorted(k for k in consumers if jobs[k]["start"] == first))

    def _resolve(self, name):
        node = m7.SLICES.get(name, name) if isinstance(name, str) else None
        if node not in self.phase:
            if isinstance(name, str) and name.startswith("D") and name[1:].isascii() and name[1:].isdecimal():
                # Only suggest IDs in the verified inventory. D3, for example,
                # is a valid package and must never reach this branch.
                examples = [k for k, row in self.designs.items()
                            if Path(row["path"]).name.startswith("m7-" + name.lower() + "-")]
                if examples:
                    raise ValueError(f"Unknown M7 work ID {name!r}. {name} is a design. Try a package "
                                     f"such as {examples[0]} or list checks for the design with "
                                     f"python3 -ISB designs/tools/m7_focus.py --design {name}.")
            raise ValueError(f"Unknown M7 work ID {name!r}. Use a package, interface or slice "
                             "such as D0, R3.mobile or UX5a.")
        return node

    def receipt_checks(self, node, *, registered=()):
        """Return visible tests in the work ID's own rows, retaining missing registered links."""
        node = self._resolve(node)
        if __package__:
            from . import check_links
        else:
            import check_links
        selected = {}
        for sid, data in self.receipts.get(node, {}).items():
            if sid not in self._receipt_modules:
                names = {}
                line, = check_links.prose_lines(self._scenario_checks[sid])
                for _, dest in check_links.located_links(data["line"], line):
                    path = dest.partition("#")[0]
                    if path.startswith("tools/test_m7") and path.endswith(".py"):
                        module = path[len("tools/"):-3]
                        if module.isidentifier():
                            names[module] = (m7.D / path).is_file()
                # Cache the links independently of the caller's test inventory.
                self._receipt_modules[sid] = tuple(names.items())
            modules = [name for name, present in self._receipt_modules[sid] if present or name in registered]
            if modules:
                selected[sid] = dict(line=data["line"], modules=modules)
        return selected

    def source(self, name):
        """Resolve a work ID without building a schedule or copying the full brief."""
        node = self._resolve(name)
        package = node.split(".")[0]
        return dict(id=name, node=node, package=package, design=self.designs[package]["path"])

    def lookup(self, name):
        """Give callers their own copy of evidence shared across packages and slices."""
        return self._brief(name, self._resolve(name), detached=True)

    def _brief(self, name, node, *, detached=False):
        # Only these snapshot records are shared between briefs. The other
        # containers (including the projection and handoffs) are local.
        def view(value):
            return _copy_evidence(value) if detached else value

        part = node in m7.PARTS
        parent = node.split(".")[0]
        refs = m7.expand(m7.PARTS[node][1]) if part else self.packages[node]["requires"]
        requires = dict(packages=[r for r in refs if r in self.packages],
                        interfaces=[r for r in refs if r in m7.PARTS],
                        slices={r: m7.SLICES[r] for r in refs if r in m7.SLICES},
                        external_m6=[r for r in refs if r in m7.M6_IDS],
                        barriers=view(dict(self.barriers.get(node, {}))), release=view(self.release[node]))
        job = self.delivery["jobs"][node]
        historical = self.schedule[parent]
        hold = self.release_hold(node)
        guidance = GUIDANCE + (self.delivery_note, hold)
        if self.phase[node] == "A":
            guidance += (
                f"First integration · {PLAN}#first-shipping-build. D1 standalone probes permit private D2 and D3 only. "
                f"Keep dependent work private until the joined build passes. {m7.finish_join_text('D3')}",
            )
        handoffs = {k: self._handoff(k) for k in (node, *requires["interfaces"]) if k in m7.PARTS}
        scope = None
        if part:
            scope = ("Interface only. Parent criteria and effort are context. No separate scenario or "
                     "exit credit. Check consumers for integration evidence.")
        elif name != node:
            scope = f"Scheduled and checked with {node}. All details cover that package."
        return dict(
            id=name, kind="interface" if part else "slice" if name != node else "package",
            node=node, phase=self.phase[node],
            package=dict(id=parent, line=self.plan_lines[parent],
                         **{k: self.packages[parent][k] for k in PACKAGE_FIELDS}, design=view(self.designs[parent])),
            integration=view(self.integration.get(node)), progress=view(self.progress.get(node)),
            scope=scope, provides=m7.PARTS[node][2] if part else None,
            requires=requires, consumers=sorted(self.children[node]),
            m6_support=view(self.support.get(node, [])),
            finish_joins={target: view(join) for target, join in m7.FINISH_JOINS.items()
                          if node in (target, join["rerun"], *join["requires"])},
            spike=dict(line=self.lines[node], disposition_exit="11", **view(self.gates[node])) if node in self.gates else None,
            register=REGISTER, receipts=view(self.receipts.get(node, {})), exits=view(self.exits.get(node, {})),
            delivery=view(job), planned_days=job["planned_days"], release_hold=hold,
            qualification=self.qualification(node),
            delivery_record=f"m7-delivery.md#job-{node.lower()}",
            interface_handoffs=handoffs, handoff_model="Paid within the parent budget" if handoffs else None,
            five_owner_projection=dict(historical=True, package=parent, owner=historical.owner,
                                       start_day=historical.start / 2, end_day=historical.end / 2),
            guidance=guidance, focus=f"python3 -ISB designs/tools/m7_focus.py {name}",
            impact=f"python3 -ISB designs/tools/m7.py --impact {name}",
        )


def assignment(report):
    """Show task effort separately from the package total including its interfaces."""
    job = report["delivery"]
    def days(n):
        return f"{n:g} day" + ("" if n == 1 else "s")

    def slot(n):
        return f"{job['stage']}{n:02d}"

    status = "Critical path" if job["critical"] else f"Total float {days(job['total_float'])}"
    lines = [f"Active 8/30/4 · lead slot {slot(job['lead'])} · days [{job['start']:g}, {job['end']:g}) · "
             f"{status} · {report['delivery_record']}"]
    if report["kind"] == "interface":
        lines.append(f"Paid interface · {job['planned_days']:g} owner-days included in {report['package']['id']}")
    else:
        lines.append(f"Package effort · {report['package']['baseline_days']:g} direct + "
                     f"{job['coordination_days']:g} coordination = {job['planned_days']:g} owner-days")
        begun = report["progress"]
        if begun:
            left = f"at most {days(begun['days_left'])} left" if begun["days_left"] else "built"
            lines.append(f"Progress · {left} · {begun['basis']}")
        if job["planned_days"] != job["effort"]:
            lines.append(f"  Includes {job['planned_days'] - job['effort']:g} for early interfaces and "
                         f"{job['effort']:g} for this assignment including coordination.")
    split = job["split"]
    if split:
        lines.append(f"  Lead · {days(split['head'])} preparation + {days(split['main'])} implementation · "
                     f"{split['lead_work']}")
        for helper in job["helpers"]:
            lines.append(f"  Helper slot {slot(helper['slot'])} · days [{helper['start']:g}, {helper['end']:g}) · {helper['work']}")
        lines.append(f"  Merge check · {days(job['coordination_days'])} coordination + "
                     f"{days(split['tail'])} verification · {split['merge_check']}")
    lines.append("Release hold · " + report["release_hold"])
    q = report.get("qualification")
    if q:
        lines.append("Qualification · " + q["record"] + " · " + q["instruction"])
        if q["gates"]:
            lines.append("  Checkpoints · " + " · ".join(q["gates"]))
        for sid, keys in q["supplies"].items():
            lines.append(f"  Evidence · {sid} → " + " and ".join(keys))
        if "weeks_after_signed_S" in q:
            a,b = q["weeks_after_signed_S"]
            lines.append(f"  Weeks after actual H start · [{a:g}, {b:g})")
    return lines


def render(report):
    plan = report["package"]
    design = plan["design"]
    req = report["requires"]
    lines = [f"{report['id']} · {report['kind']} · M7-{report['phase']}"]
    if report["provides"]:
        lines.append(report["provides"])
    if report["scope"]:
        lines.append(report["scope"])
    lines.extend(assignment(report))
    lines.append("Prerequisites" if any(req.values()) else "Prerequisites · Baseline")
    for label, ids in (("packages", req["packages"]), ("interfaces", req["interfaces"]),
                       ("slices", [f"{k}→{v}" for k, v in req["slices"].items()]),
                       ("external M6", req["external_m6"]), *req["barriers"].items(),
                       ("release barriers", req["release"])):
        if ids:
            lines.append(f"  {label} · {' '.join(ids)}")
    if report["m6_support"]:
        lines.append("Additional M6 evidence to review · " + " ".join(report["m6_support"]))
    if report["consumers"]:
        lines.append(f"Direct consumers · {' '.join(report['consumers'])}")
    if report["interface_handoffs"]:
        lines.append(f"8/30/4 handoffs · {report['handoff_model']}.")
        for key, row in report["interface_handoffs"].items():
            label = "First direct consumer starts" if len(row["first_consumers"]) == 1 else "First direct consumers start"
            lines.append(f"  {key} · M7-{row['phase']} · slot {row['stage']}{row['lead']:02d} · start day {row['start_day']} · "
                         f"ready day {row['ready_day']} · "
                         f"{label} on day {row['first_consumer_start_day']} · {' '.join(row['first_consumers'])}")
    lines.extend([
        f"\n{plan['id']} · M7-{plan['phase']} · {plan['baseline_days']} direct owner-days · {plan['record']} (line {plan['line']})",
        plan["specification"], f"Done when · {plan['done_when']}", f"Verify / fallback · {plan['verification_and_fallback']}",
        f"Design · {design['path']}:{design['line']}", design["scope"],
    ])
    if report["integration"]:
        lines.append(f"Price · {plan['original_days']:g} prior + {plan['build_days']:g} build + "
                     f"{plan['verification_days']:g} verification · m7-estimates.md#estimate-{plan['id'].lower()}")
        lines.append(plan["estimate_basis"])
        extra = report["integration"]
        lines.append("Implementation checks · m7-integration.md#work-" + plan["id"].lower())
        if extra["passages"]:
            lines.append("  Design lines · " + ", ".join(extra["passages"]))
        for sid, checks in extra["scenarios"].items():
            lines.append(f"  {sid} · phase and exit · " + ", ".join(checks))
        lines.append("  Tests · " + " ".join(extra["modules"]))
        for field, label in (("sources", "Sources"), ("timings", "Host rows"), ("groups", "M6 line 78")):
            if extra[field]:
                lines.append(f"  {label} · " + " ".join(extra[field]))
    if report["spike"]:
        gate = report["spike"]
        lines.extend([f"Spike · {REGISTER}:{gate['line']} · disposition for Exit {gate['disposition_exit']}",
                      gate["limits"], f"Recovery · {gate['recovery']}"])
    if report["receipts"]:
        lines.append(f"\nRequired evidence · {REGISTER} (line numbers in parentheses)")
        for sid, receipt in report["receipts"].items():
            detail = []
            for p in receipt["phases"]:
                role = receipt["roles"][p]
                if role == "owner" and receipt["owner_source"] == "extension":
                    role = "extension owner"
                via = " via " + " ".join(receipt["via"][p]) if p in receipt["via"] else ""
                group = " ".join(receipt["fixtures"].get(p, []))
                context = f" (repeat {group})" if group else ""
                detail.append(f"{p} {role}{via}{context}")
            lines.append(f"{sid} ({receipt['line']}) · " + " · ".join(detail))
        lines.append("Linked exit checkpoints · See the register for scope and human evidence.")
        for eid, row in report["exits"].items():
            detail = []
            for p in m7.PHASES + ["final"]:
                if p in row["checkpoints"]:
                    detail.append(f"{p} {' '.join(row['checkpoints'][p])}")
                for sid, earlier in row["reviews"].get(p, {}).items():
                    detail.append(f"{p} review {sid} ({', '.join(earlier)})")
            lines.append(f"Exit {eid} ({row['line']}) · " + " · ".join(detail))
    lines.extend(["", *(note for note in report["guidance"] if note != report["release_hold"]),
                  report["focus"], report["impact"]])
    return "\n".join(lines)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("ids", metavar="ID", nargs="+",
                        help="Case-sensitive work IDs in output order, e.g. D0 R3.mobile UX5a WS5")
    parser.add_argument("--json", action="store_true",
                        help="Emit one object for one ID or an array for multiple IDs. Paths are relative to designs/.")
    args = parser.parse_intermixed_args(argv)
    try:
        index = WorkIndex()
        # Reject the entire list before dispatch. The CLI only serializes
        # these views, so it need not copy the shared fixture trees.
        resolved = {name: index._resolve(name) for name in dict.fromkeys(args.ids)}
        if len(resolved) != len(args.ids):
            def encode(names):
                for name in names:
                    brief = index._brief(name, resolved[name])
                    if args.json:
                        # A one-element array supplies the exact indentation.
                        # Strip only the outer "[\n" and "\n]" delimiters.
                        yield json.dumps([brief], indent=2, ensure_ascii=False)[2:-2]
                    else:
                        yield render(brief)

            for i, row in enumerate(m7.batch_text(args.ids, encode)):
                if args.json:
                    sys.stdout.write(",\n" if i else "[\n")
                elif i:
                    sys.stdout.write("\n\n")
                sys.stdout.write(row)
            print("\n]" if args.json else "")
            return
        reports = [index._brief(name, node) for name, node in resolved.items()]
    except (OSError, ValueError) as error:
        parser.error(str(error))
    if args.json:
        # Full-register dumps can contain hundreds of thousands of fragments.
        # Keep the exact pretty-printed format without buffering the entire
        # document or issuing one write per punctuation mark.
        encoder = json.JSONEncoder(indent=2, ensure_ascii=False)
        chunks = encoder.iterencode(reports[0] if len(reports) == 1 else reports)
        while block := "".join(islice(chunks, 4096)):
            sys.stdout.write(block)
        print()
    else:
        print("\n\n".join(map(render, reports)))


if __name__ == "__main__":
    main()
