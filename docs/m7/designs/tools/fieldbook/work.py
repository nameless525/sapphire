"""Project the checked M7 work graph for the offline fieldbook.

Step prerequisites, finish joins, inherited M6 inputs and release receipts have
different roles. Only the first two form forward edges in a change trace.
"""
from collections import defaultdict
from graphlib import TopologicalSorter
import re


def headline(text):
    """The leading bold title may itself be an internal Markdown link."""
    title = re.fullmatch(r"\*\*(.+?)\*\*.*", text)
    if title is None:
        raise ValueError("expected a bold heading in the work register")
    return re.sub(r"\[([^]]+)\]\([^)]+\)", r"\1", title[1]).replace("`", "").rstrip(".")


def forward(index, m7):
    """Return dependency labels, completion inputs and the inverse of both."""
    kinds = defaultdict(list)
    prior = {node: set() for node in index.phase}
    inherited = defaultdict(list)
    for node, refs in m7.declared_requirements(index.packages).items():
        for ref in refs:
            if ref in m7.M6_IDS:
                inherited[node].append(ref)
                continue
            key = m7.SLICES.get(ref, ref)
            prior[node].add(key)
            label = ("interface" if key in m7.PARTS else
                     f"via {ref}" if key != ref else "requires")
            kinds[key, node].append(label)
    for node, dependencies in index.barriers.items():
        for kind, sources in sorted(dependencies.items()):
            for key in sources:
                prior[node].add(key)
                kinds[key, node].append(kind)
    before = {}
    for node, sources in prior.items():
        before[node] = []
        for key in sorted(sources):
            labels = kinds[key, node]
            if len(labels) > 1 and "requires" in labels:
                labels.remove("requires")
            before[node].append([key, " · ".join(labels)])
    # Include completion joins exactly once. They do not prevent an earlier start.
    starts = {k: set() for k in prior}
    for node, inputs in prior.items():
        for dep in inputs:
            starts[dep].add(node)
    if starts != index.children:
        raise ValueError("missing or spurious M7 work edges")
    completed = m7.completion_dependencies(prior)
    for node, inputs in completed.items():
        for dep in inputs - prior[node]:
            starts[dep].add(node)
    return before, inherited, completed, starts


def summary(index, completed, parts):
    """Compute downstream scopes once, with all consumers complete before a producer.

    An explicit package edit can invalidate its own early interfaces. A
    dependent that merely needs a retest does not restart that expansion.
    In particular, adding a permanent package → own-interface edge would
    incorrectly feed every later integration back into earlier handoffs.
    """
    closure = {node: {node} for node in index.phase}
    for node in reversed(tuple(TopologicalSorter(completed).static_order())):
        for parent in completed[node]:
            closure[parent].update(closure[node])

    result = {}
    for node, reachable in closure.items():
        affected = reachable.union(*(closure[p] for p in parts[node]))
        scenarios = set()
        exits = set()
        for item in affected:
            scenarios.update(index.receipts.get(item, ()))
            exits.update(index.exits.get(item, ()))
        result[node] = dict(nodes=len(affected), packages=len(affected & index.packages.keys()),
                            scenarios=len(scenarios), exits=len(exits))
    return result


def calendar(index, m7):
    """Project the same checked release cases once for all work cards."""
    delivery = index.delivery
    plan = m7.m7_qualification.build(delivery, index.packages)
    fields = ("default_hours", "before_S_days", "after_signed_S_days", "staff", "window_reader_hours",
              "review_hours", "reserved_reader_hours", "standby_reader_hours", "exclusions")
    result = {key: plan[key] for key in fields}
    for key in ("strategy", "days", "effort", "content_days"):
        result[key] = delivery[key]
    result["cases"] = [
        dict(pace=c["continuity_hours"], play=c["play_weeks"], conditional=c["conditional"],
             signed=c["milestone_weeks"]["S.SIGN"], release=c["release_weeks"])
        for c in plan["cases"].values()
    ]
    standard = plan["cases"][str(plan["default_hours"])]
    result["relief"] = {}
    for stage, choice in (("S", "relief_primary"), ("H", "primary_relief")):
        allocation = plan["assignments"][stage]["relief"]
        changed = standard["relief_paths"][choice]
        result["relief"][stage] = dict(
            scripts=len(allocation["script_readers"]), readers=2 * len(allocation["human_pairs"]),
            weeks=round(changed["release_weeks"][0] - standard["release_weeks"][0], 1))
    return result


def catalog(index, m7, design_ids):
    """Keep the published order of packages. Collect early interfaces by owner."""
    parts = defaultdict(list)
    slices = defaultdict(list)
    for key in m7.PARTS:
        parts[key.split(".", 1)[0]].append(key)
    for key, target in m7.SLICES.items():
        slices[target].append(key)
    before, inherited, completed, children = forward(index, m7)
    counts = summary(index, completed, parts)
    rows = []
    for owner, package in index.packages.items():
        design = design_ids[index.designs[owner]["path"]]
        for key in (owner, *parts[owner]):
            job = index.delivery["jobs"][key]
            gates = sorted(g for g in index.release[key] if g not in completed)
            if key in m7.CAMPAIGN_RECEIPT["consumers"]:
                gates.append(m7.CAMPAIGN_RECEIPT["checkpoint"])
            title = (headline(package["specification"]) if key == owner
                     else m7.PARTS[key][2].replace("`", ""))
            rows.append(dict(id=key, title=title, design=design, owner=owner,
                             phase=index.phase[key], days=package["baseline_days"] if key == owner else None,
                             planned_days=job["planned_days"], delivery=job, release_hold=index.release_hold(key),
                             delivery_record=f"m7-delivery.md#job-{key.lower()}",
                             href=package["record"], slices=sorted(slices[key]),
                             before=before[key], finish=m7.FINISH_JOINS.get(key, {}).get("requires", []),
                             gates=gates, external=sorted(inherited[key]), after=sorted(children[key]),
                             impact=counts[key]))
            if qualification := index.qualification(key):
                rows[-1]["qualification"] = qualification
            if key in index.integration:
                item = index.integration[key]
                tasks, _ = m7.m7_integration.clauses(package, key)
                rows[-1]["implementation"] = dict(
                    prior=package["original_days"], build=package["build_days"],
                    verify=package["verification_days"], basis=package["estimate_basis"],
                    tasks={name: text.replace("`", "") for name, text in tasks.items()},
                    scenarios=item["scenarios"], tests=item["modules"], timings=item["timings"],
                    groups=item["groups"], passages=item["passages"], design=item["design"])
    return rows
