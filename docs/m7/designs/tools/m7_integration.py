"""Join the research inventory to live package clauses and owned checkpoints."""
from collections import defaultdict
import json
from pathlib import Path, PurePosixPath
import re

if __package__:
    from . import m7_line78, m7_qualification
else:
    import m7_line78
    import m7_qualification

TOOLS = Path(__file__).resolve().parent
ROOT = TOOLS.parents[1]
DATA = TOOLS / "integration"
FIELDS = (("specification", "Integration"), ("done_when", "Regression"),
          ("verification_and_fallback", "Recovery"))
LINK = re.compile(r" \[(S\d+(?:, S\d+)*)\]\(m7-integration\.md#work-([a-z0-9]+)\)$")


def _require(ok, message):
    if not ok:
        raise ValueError("M7 integration · " + message)


def _table(path, header):
    lines = path.read_text(encoding="utf-8").splitlines()
    _require(lines and lines[0].split("\t") == header.split(), f"wrong columns in {path.name}")
    for n, line in enumerate(lines[1:], 2):
        row = line.split("\t")
        _require(len(row) == len(header.split()) and all(row), f"{path.name}:{n} incomplete row")
        yield row


def _owners(cell, allowed, source):
    ids = [] if cell == "-" else cell.split(" ")
    _require(len(set(ids)) == len(ids) and all(k in allowed for k in ids),
             f"{source} has unknown or duplicate owners in {cell}")
    return ids


def clauses(package, key):
    """Extract the actual obligations, leaving all pre-existing criteria in place."""
    parts = {}
    for field, label in FIELDS:
        halves = package[field].split("**" + label + "** ")
        _require(len(halves) == 2 and halves[0].strip(), f"{key} missing or repeated {label}")
        parts[label] = halves[1]
    match = LINK.search(parts["Recovery"])
    _require(match and match[2] == key.lower(), f"{key} missing or misdirected register link")
    parts["Recovery"] = parts["Recovery"][:match.start()]
    _require(all(text.strip() for text in parts.values()), f"{key} empty instruction")
    return parts, match[1].split(", ")


def _inventory(packages, data, verify):
    assigned = defaultdict(lambda: dict(design="", sources=[], support=[], modules=[],
                                        timings=[], groups=[], passages=[], scenarios={}))
    seen = set()
    for typ, path, briefs, support in _table(data / "sources.tsv", "type path briefs support"):
        name = PurePosixPath(path)
        _require(typ in ("research", "control") and path not in seen and
                 path == str(name) and ".." not in name.parts and "\\" not in path and
                 (path == "README.md" or path.startswith("designs/")), f"invalid or repeated source {path}")
        seen.add(path)
        # Derived outputs can be missing on a clean rebuild.
        if verify and path not in ("designs/m7-manifest.json", "designs/m7-schedule.md", "designs/m7-fieldbook.html"):
            _require((ROOT / path).is_file(), f"missing source {path}")
        direct = _owners(briefs, packages, path)
        extra = _owners(support, packages, path)
        _require((direct or extra) and not set(direct).intersection(extra), f"ambiguous or unowned {path}")
        rel = "../README.md" if path == "README.md" else path[len("designs/"):]
        for key in direct:
            row = assigned[key]
            if rel.startswith("subsystems/"):
                _require(not row["design"], f"{key} assigned to two designs")
                row["design"] = rel
            elif name.parent == PurePosixPath("designs/tools") and name.match("test_m7*.py"):
                row["modules"].append(name.stem)
            else:
                row["sources"].append(rel)
        for key in extra:
            assigned[key]["support"].append(rel)
    return assigned


def _passages(assigned, data, design_text):
    """Locate each design passage by unique text, so inserting lines cannot redirect a link."""
    pending = defaultdict(list)
    for label, cell, first, last in _table(data / "passages.tsv", "design packages first last"):
        owners = _owners(cell, assigned, label)
        _require(owners, f"missing owners for {label} passage")
        path = assigned[owners[0]]["design"]
        _require(Path(path).name.startswith(f"m7-{label.lower()}-") and
                 all(assigned[k]["design"] == path for k in owners), f"wrong design for {label} · {cell}")
        pending[path].append((owners, first, last))

    for path, blocks in pending.items():
        if path not in design_text:
            design_text[path] = (TOOLS.parent / path).read_text(encoding="utf-8")
        starts = defaultdict(list)
        for number, raw in enumerate(design_text[path].splitlines(), 1):
            line = " ".join(raw.split())
            starts[line[:8]].append((number, line))

        def locate(prefix):
            candidates = [n for n, line in starts[prefix[:8]] if line.startswith(prefix)]
            _require(len(prefix) >= 8 and len(candidates) == 1, f"missing or ambiguous passage in {path} · {prefix}")
            return candidates[0]

        intervals = defaultdict(list)
        for owners, first, last in blocks:
            lo = locate(first)
            hi = lo if last == "-" else locate(last)
            _require(lo <= hi, f"reversed passage in {path} · {first}")
            for key in owners:
                _require((lo, hi) not in intervals[key], f"duplicate passage in {path} for {key}")
                intervals[key].append((lo, hi))
        for key, spans in intervals.items():
            merged = []
            for lo, hi in sorted(spans):
                if merged and lo <= merged[-1][1] + 1:
                    merged[-1] = (merged[-1][0], max(merged[-1][1], hi))
                else:
                    merged.append((lo, hi))
            assigned[key]["passages"] = [f"L{a}-L{b}" if a != b else f"L{a}" for a, b in merged]


def _timings(assigned, data):
    suites = json.loads((TOOLS / "kernel_evidence/arm64.json").read_text())["suites"]
    remaining = {(name, trial["id"]) for name, suite in suites.items() for trial in suite["rows"]}
    _require(len(remaining) == sum(len(s["rows"]) for s in suites.values()), "duplicate recorded timing")
    for suite, trial, cell in _table(data / "timings.tsv", "suite row packages"):
        name = suite + "/" + trial
        _require((suite, trial) in remaining and cell != "-", f"unknown, duplicate or unowned timing {name}")
        remaining.remove((suite, trial))
        for key in _owners(cell, assigned, name):
            assigned[key]["timings"].append(name)
    _require(not remaining, f"missing timing owners for {sorted(remaining)}")


def build(api, packages, scenarios, exits, *, data=DATA, verify=True, designs=None):
    """Use the same receipt rules as the work index, including cross-phase reviews."""
    if __package__:
        from . import m7_check
    else:
        import m7_check
    inventory = _inventory(packages, data, verify)
    _timings(inventory, data)
    receipts = api.scenario_receipts(packages, scenarios, exits)
    checkpoints = defaultdict(list)
    for eid, row in exits.items():
        for phase, sid, origin in api.checkpoint_links(row):
            checkpoints[sid].append((origin, phase, eid))

    result = {}
    reverse = defaultdict(list)
    design_text = {}
    _passages(inventory, data, design_text)
    for key, package in packages.items():
        if key not in inventory:
            _require(all("**" + label + "**" not in package[field] for field, label in FIELDS)
                     and "m7-integration.md#work-" not in package["verification_and_fallback"],
                     f"{key} absent from sources")
            continue
        item = result[key] = inventory[key]
        _require(item["design"] and (designs is None or designs[key]["path"] == item["design"]),
                 f"{key} missing or mismatched design")
        if verify and designs is None:
            path = item["design"]
            if path not in design_text:
                design_text[path] = (TOOLS.parent / path).read_text(encoding="utf-8")
            _require(f"[Checks](../../m7-integration.md#work-{key.lower()})" in design_text[path],
                     f"{key} assigned to the wrong design")
        _require(item["modules"] and set(item["modules"]) <= m7_check.CORE_TEST_MODULES,
                 f"{key} requires registered tests")
        _, ids = clauses(package, key)
        for sid in ids:
            _require(sid in scenarios and sid not in item["scenarios"], f"{key} unknown or repeated {sid}")
            roles = receipts[sid].get(key, {}).get("roles", {})
            visits = [f"{origin} → {p} review · {eid}" if origin != p else f"{p} · {eid}"
                      for origin, p, eid in checkpoints[sid] if roles.get(origin) == "owner"]
            _require(visits, f"{key} has no owned {sid} checkpoint")
            item["scenarios"][sid] = visits
            reverse[sid].append(key)
    for sid, row in scenarios.items():
        checks = row["checks"]
        if sid in reverse:
            suffix = f'<a id="checks-{sid.lower()}"></a>**Package checks** ' + " · ".join(
                f"[{key}](m7-integration.md#work-{key.lower()})" for key in reverse[sid])
            _require(checks.endswith(suffix) and checks.count("**Package checks**") == 1 and
                     checks.count("m7-integration.md#work-") == len(reverse[sid]), f"{sid} inconsistent package checks")
        else:
            _require("m7-integration.md#work-" not in checks and "**Package checks**" not in checks,
                     f"{sid} unexpected package checks")
    for group in m7_line78.groups():
        key = group["owner"]
        _require(key in result and group["scenario"] in result[key]["scenarios"],
                 f"{key} missing line 78 check for {group['group']}")
        result[key]["groups"].append(group["group"])
    return result



def render(manifest):
    if __package__:
        from . import m7_delivery
    else:
        import m7_delivery
    delivery = manifest.get("delivery") or m7_delivery.build()
    jobs = delivery["jobs"]
    roster = delivery["intervals"]
    rows = manifest["integration"]
    designs = defaultdict(list)
    scenarios = set()
    timings = set()
    for key, row in rows.items():
        designs[row["design"]].append(key)
        scenarios.update(row["scenarios"])
        timings.update(row["timings"])
    lines = [
        "# Sapphire M7 · Implementation register", "",
        "[Master plan](m7-plan.md) · [Staffing and assignments](m7-delivery.md) · "
        "[Acceptance](m7-acceptance.md#implementation-evidence) · "
        "[Offline fieldbook](m7-fieldbook.html) · [Research](m7-research.md) · [Checks](m7-checks.md)", "",
        f"**{len(rows)} of {len(manifest['packages'])} packages** carry additional checks across "
        f"{len(designs)} subsystem designs. Their {sum(len(r['scenarios']) for r in rows.values())} assignments "
        f"use {len(scenarios)} scenarios. All original package and exit requirements still apply.", "",
        m7_qualification.summary(delivery), "",
        "Track [checkpoint dependencies](m7-qualification.md#checkpoints) separately from engineering completion. "
        "The [owner index](m7-qualification.md#package-responsibilities) includes upstream producers outside "
        "this register. Record real evidence for every handoff. The [primary and relief dispatch](m7-qualification.md#reader-dispatch) "
        "covers both complete waves.", "",
        "## How to use this register", "",
        f"The active plan assigns {roster['A']['slots']} engineers to A, {roster['B']['slots']} to B1–S "
        f"and {roster['H']['slots']} to H. Each row shows the lead slot followed by any helpers. "
        "Open the planned effort for work windows and merge checks. "
        "Planned owner-days include paid interfaces and half a day of lead coordination per helper. "
        "Keep the full verification window after the branches join.", "",
        "Require the [production pilot, four deliveries and final locale reviews](m7-acceleration.md#deliver-content-in-parallel) "
        "before LC8. LC9 and AK20 both gate rehearsal. Hold L32 until all non-H receipts and signed S, "
        "then seal after L36 and repeat qualification on the final candidate with fresh participants.", "",
        "1. Open the package to read its implementation, regression and recovery clauses. Check the original "
        "dependencies and [engineering estimates](m7-estimates.md) before scheduling. "
        "Line links beside a package go straight to the relevant [design passages](tools/integration/passages.tsv).",
        "2. Open the design and run the linked controls. `python3 -ISB designs/tools/m7_focus.py LC9 --run` "
        "includes the design and scenario tests as well. Replace `LC9` with the ID in the first column.",
        "3. Read `S108 · S · 62` as scenario S108 at phase S for Exit 62. An arrow carries an earlier receipt "
        "to a later review. Run each fresh checkpoint on the required builds and keep missing inputs open.",
        "4. Record the observed result, cost, first difference, enabled branch and recovery result in the "
        "[qualification record](m7-acceptance.md#qualification-protocol). Host results alone cannot approve a release.", "",
        "For a first [Valley visit](m7-campaign.md#research-visits), follow [WS4](#work-ws4) through "
        "[LC7](#work-lc7), [LC8](#work-lc8), [LC9](#work-lc9) and [NW2](#work-nw2). "
        "Use [LC17](#work-lc17) for the separate life studies.", "",
        f"The [source inventory](tools/integration/sources.tsv) distinguishes direct evidence from supporting files. "
        f"The [timing map](tools/integration/timings.tsv) assigns {len(timings)} host rows by suite and ID. "
        "Keep rejected controls such as `physics_core_v2/P4` disabled. The "
        f"[{sum(len(r['groups']) for r in rows.values())} M6 line 78 groups](tools/m7_line78.py) "
        "require a fresh comparison at handoff. Use `m7_work.py ID --json` for every source and supporting file.", "",
        "Generated from the plan, acceptance register and assignment tables by `python3 -ISB designs/tools/m7.py --write`.", "",
    ]
    pillars = ("Character and physics", "Rendering and world", "Living world",
               "Gameplay and scripting", "UX, Studio and operations")
    lines.extend([" · ".join(f"[{name}](#pillar-{i})" for i, name in enumerate(pillars, 1)), ""])
    for i, name in enumerate(pillars, 1):
        lines.extend([f'<a id="pillar-{i}"></a>', f"## {i} · {name}", ""])
        paths = [p for p in designs if p.startswith(f"subsystems/{i:02}-")]
        for path in sorted(paths, key=lambda p: int(Path(p).name.split("-")[1][1:])):
            _, label, title = Path(path).stem.split("-", 2)
            lines.extend([f"### [{label.upper()} · {title.replace('-', ' ')}]({path})", "",
                          "| Package · phase · base effort · design lines | Planned effort · assignment | Scenario · phase · exit | Direct tests | Host rows and handoff groups |",
                          "|---|---|---|---|---|"])
            for key in designs[path]:
                row = rows[key]
                pkg = manifest["packages"][key]
                ref = f'<a id="work-{key.lower()}"></a>[{key}](m7-plan.md#pkg-{key.lower()}) · {pkg["phase"]}'
                ref += f" · [{pkg['baseline_days']:g} d](m7-estimates.md#estimate-{key.lower()})"
                if row["passages"]:
                    ref += " · " + ", ".join(f"[{span}]({path}#{span})" for span in row["passages"])
                job = jobs[key]
                slots = [job["lead"], *(h["slot"] for h in job["helpers"])]
                crew = " + ".join(m7_delivery.slot(job["stage"], n) for n in slots)
                assignment = f"[{job['planned_days']:g} d](m7-delivery.md#job-{key.lower()}) · {crew}"
                if job["helpers"]:
                    assignment += f" · {job['coordination_days']:g} d coordination"
                binding = m7_qualification.bindings(key,pkg)
                if binding:
                    assignment += " · " + m7_qualification.owner_links(binding)
                visits = " / ".join(f"[{sid}](m7-acceptance.md#checks-{sid.lower()}) · {', '.join(uses)}"
                                    for sid, uses in row["scenarios"].items())
                modules = " · ".join(f"[{mod.removeprefix('test_m7_')}](tools/{mod}.py)" for mod in row["modules"])
                evidence = " · ".join(f"`{v}`" for v in row["timings"] + row["groups"]) or "—"
                lines.append(f"| {ref} | {assignment} | {visits} | {modules} | {evidence} |")
            lines.append("")
    return "\n".join(lines)


def render_estimates(manifest):
    """Publish direct prices and staffed costs without charging interfaces twice."""
    if __package__:
        from . import m7_delivery
    else:
        import m7_delivery
    delivery = manifest.get("delivery") or m7_delivery.build()
    jobs = delivery["jobs"]
    roster = delivery["intervals"]
    packages = manifest["packages"]
    interfaces = manifest["parts"]
    revision = manifest["estimate_revision"]
    active = manifest["integration"]
    phases = manifest["five_owner_parent_schedule"]["phase_receipts"]
    fields = ("original_days", "build_days", "verification_days", "baseline_days")

    def cells(keys):
        return " | ".join(f"{sum(packages[k][field] for k in keys):,.1f}" for field in fields)

    def names(keys):
        return ", ".join(f"[{k}](#estimate-{k.lower()})" for k in keys)

    def assignment(key):
        job = jobs[key]
        slots = [job["lead"], *(h["slot"] for h in job["helpers"])]
        crew = " + ".join(m7_delivery.slot(job["stage"], n) for n in slots)
        return f"[{job['planned_days']:.1f}](m7-delivery.md#job-{key.lower()}) | {crew}"

    # Family totals already include interfaces. Charge only the individual job
    # in each execution phase, including early cross-phase assignments.
    phase_effort = defaultdict(float)
    for job in jobs.values():
        phase_effort[job["phase"]] += job["effort"]
    limited = [k for k in packages if jobs[k]["total_float"] == 0]
    near = [k for k in packages if 0 < jobs[k]["total_float"] <= 2]
    days = revision["revised_owner_days"]
    change = days - revision["original_owner_days"]
    coordination = delivery["coordination_days"]
    planned = delivery["effort"]
    qualification = manifest["qualification"]
    staff = qualification["staff"]
    service = sum(r["reader_hours_reserved"] for r in staff.values())
    reads = sum(r["script_hours"] + r["human_hours"] for r in staff.values())
    reserved = qualification["reserved_reader_hours"]
    splits = sum(bool(jobs[k]["helpers"]) for k in packages)
    helpers = sum(len(jobs[k]["helpers"]) for k in packages)
    lines = [
        "# Sapphire M7 · Engineering estimates", "",
        "[Plan](m7-plan.md) · [Staffing and assignments](m7-delivery.md) · [Schedule](m7-schedule.md#workload-and-timing) · "
        "[Implementation register](m7-integration.md) · [Estimate inputs](tools/integration/estimates.tsv)", "",
        f"**{planned:,.1f} owner-days** cover {days:,.1f} of direct work and {coordination:,.1f} of lead coordination. "
        f"With a separate 20% reserve of {delivery['reserve_days']:,.1f}, budget **{delivery['envelope_days']:,.1f} owner-days**. "
        "The reserve covers engineering risk. It does not guarantee a release date.", "",
        f"Staff {roster['A']['slots']} engineers for {roster['A']['days']:g} working days in A, "
        f"{roster['B']['slots']} for {roster['B']['days']:g} days in B1–S and "
        f"{roster['H']['slots']} for {roster['H']['days']:g} days in H. "
        f"The engineering critical path is {delivery['engineering_path']:g} days. "
        f"The [active schedule](m7-delivery.md) takes **{delivery['days']:g} working days** "
        f"from verified M6 handoff. Retaining everyone for each full stage reserves {delivery['slot_days']:,g} person-days. "
        f"Booking each slot from first to last assignment takes {delivery['booked_days']:,g} person-days including internal gaps.", "",
        f"Allow {delivery['content_days']:g} working days after LC0, ED7 and GK0 jointly sign local S107.Q "
        f"(earliest day {delivery['production_start']:g}). Require the [pilot, four deliveries and final locale reviews]"
        f"(m7-acceleration.md#deliver-content-in-parallel) before LC8 on day {delivery['production_ready']:g} at earliest. "
        "Budget 1,129 production person-days and 16 English studio days separately. If capacity fails, replan "
        "with 40 days and 29 middle engineers or 59 days and 24. Recheck each affected assignment.", "",
        f"LC9 and AK20 both finish on day {delivery['receipts']['S']['receipt_ready_day']:g}. Hold H for every non-H receipt, "
        "both signed S108 rehearsal decisions and S125 after Exits 63 and 64. Shift the entire "
        "[H block](m7-qualification.md#shift-h) to actual sign-off. Repeat qualification after L36.", "",
        m7_qualification.summary(delivery), "",
        "### Independent qualification budget", "",
        "Keep the following hours outside the engineering estimate. LC9 coordinates both S108 arms with LC17. "
        "AK15, AK18 and AK20 retain their independent panel and capture budgets. No engineering day is converted into a reader shift.", "",
        "| Wave | Script readers × days | Human readers × days | Script work | Paired reads | Total work | Scheduled capacity |",
        "|---|---:|---:|---:|---:|---:|---:|",
        *(f"| {s} | {r['script_readers']} × {r['script_days']} | {r['human_readers']} × {r['human_days']} | "
          f"{r['script_hours']} h | {r['human_hours']} h | {r['script_hours']+r['human_hours']} h | "
          f"{r['reader_hours_reserved']} h |" for s, r in staff.items()),
        "",
        "Limit reading to four hours per working day and twenty per week. Start script checks after all references. "
        "Start paired reads after all recalls and joint admission. The [weekly relief plan](m7-qualification.md#reader-dispatch) "
        "with 10 S or 18 H human readers adds 0.8 or 1.6 weeks respectively. Choose separately before dispatch.", "",
        f"Book {service:,} scheduled hours plus {qualification['standby_reader_hours']:,} on standby for {reserved:,} reader-hours. "
        f"The {qualification['person_hours']:,g} person-hours already include {reads:,} for reading. Add only {reserved-reads:,} "
        f"for excess reader capacity and {qualification['turnaround_hours']:,.2f} for observer turnaround. "
        "The totals below also cover minimum observer breaks and any protected backup interview slots in the "
        "[appointment calendars](m7-qualification.md#staff-and-equipment). Price longer gaps, equipment, training, "
        "consent, validation, late evidence and repeats separately.", "",
        "| Continuity h/week | Play weeks per wave | Starts × days per week | Observer breaks, h | Backup interviews, h | Both waves, person-hours |",
        "|---:|---:|---:|---:|---:|---:|",
        *(f"| {pace} | {c['play_weeks']} | {c['daily_starts']} × {c['play_days_per_week']} | "
          f"{c['observer_break_hours']:,.2f} | {c['backup_interviewer_hours']:g} | "
          f"{c['reserved_hours_with_review_and_breaks']:,.2f} |" for pace, c in qualification["cases"].items()),
        "",
        "Validate 15 hours first. Keep buffered device bookings at 10 and 15. At 20, 24 and 25 reserve dedicated "
        "devices and backup recall slots. At 24, Monday–Saturday play leaves three spare days in week 13. "
        "At 25, weekday play finishes in twelve weeks. Offer week 13 as voluntary contingency. "
        "Require [separate approval](m7-life-trials.md#continuity-pace) for each faster calendar before recruitment and lock.", "",
        "## What each estimate covers", "",
        "Assume an engineer familiar with the subsystem, access to existing prototypes and a verified M6 handoff. "
        "Estimate in half owner-days. These are planning judgments. Benchmark speedups do not imply shorter development time.", "",
        "- **Prior** covers original scope. **Build** adds production changes, adapters, authoring, instrumentation and fallback work.",
        "- **Verify** adds parity checks, adverse cases, reruns with real producers and evidence review. Charge a shared "
        "implementation to its producer. Consumers pay for their own integration and checks. Reuse a matching capture across exits.",
        f"- **Base** sums those three columns. The {len(active)} revised packages add {change:,.1f} owner-days "
        f"({100 * change / revision['original_owner_days']:.1f}%) to prior scope. The other {len(packages) - len(active)} "
        f"retain their direct prices. The historical five-owner budget of {days * 1.2:,.1f} owner-days "
        f"included a 20% reserve of {days * .2:,.1f}.",
        f"- **Planned** adds coordination to base effort. Across {splits} packages the lead spends half a day for each "
        f"of {helpers} helper assignments after the branches join. Keep the full verification allowance in the serial work "
        f"that follows. The {len(interfaces)} [paid interfaces](#paid-interfaces) draw from their own package budgets. "
        "Work slices add no separate effort.",
        "- Review risks at D0 and each spike decision. Book devices, content production, recruitment, player hours, elapsed "
        "soaks and external review waits on the [trial calendar](m7-integrated-review.md#book-the-human-trials).", "",
        "## Critical and near-critical packages", "",
        "Float is the delay a job can absorb without extending the dependency path. It includes the production window, "
        "paid interfaces, serial joins and barriers. Several branches can tie. A particular engineer’s next assignment "
        "can leave less room. The package lists cover work remaining after interfaces. Each interface has its own float below.", "",
        f"**Zero float** · {names(limited)}", "",
        f"**Up to two days of positive float** · {names(near) or 'None'}", "",
        "## Work by phase", "",
        "The base columns group work by parent phase. The transfer column moves paid interfaces into the phases where "
        "they run. Planned effort includes these transfers and coordination. Receipt days show the earliest ordered "
        "review under each assignment, assuming no extra waits. The five-owner column preserves the earlier comparison.", "",
        "| Phase | Repriced / total | Prior | Build | Verify | Base | Transfer | Coordination | Planned | Receipt day | Five-owner day |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for phase, timing in phases.items():
        keys = [k for k, row in packages.items() if row["phase"] == phase]
        ready = delivery["receipts"][phase]["receipt_ready_day"]
        cost = phase_effort[phase]
        transfer = cost - sum(jobs[k]["planned_days"] for k in keys)
        overhead = sum(jobs[k]["coordination_days"] for k in keys)
        lines.append(f"| M7-{phase} | {sum(k in active for k in keys)} / {len(keys)} | {cells(keys)} | "
                     f"{transfer:.1f} | {overhead:.1f} | {cost:,.1f} | {ready:g} | {timing['receipt_ready_day']:g} |")
    lines.extend([f"| **All** | {len(active)} / {len(packages)} | {cells(packages)} | {sum(phase_effort.values()) - planned:.1f} | "
                  f"{coordination:.1f} | {planned:,.1f} | — | — |", "",
                  "## Package estimates", "",
                  "Open the ID for the plan, the base price for added checks and the planned price for assignments. "
                  "Slots show the lead followed by any helpers. Stage B covers B1–S. Prices include interfaces. "
                  "Float is in working days. A dash in the reason column means the direct scope is unchanged. "
                  "Regenerate with `python3 -ISB designs/tools/m7.py --write`.", ""])

    tracks = defaultdict(list)
    for key, row in packages.items():
        tracks[row["track"]].append(key)
    for track, keys in tracks.items():
        lines.extend([f"### [Track {track}](m7-plan.md#track-{track.lower()})", "",
                      "| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |",
                      "|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|"])
        for key in keys:
            row = packages[key]
            price = f"{row['baseline_days']:.1f}"
            if key in active:
                price = f"[{price}](m7-integration.md#work-{key.lower()})"
            lines.append(f'| <a id="estimate-{key.lower()}"></a>[{key}](m7-plan.md#pkg-{key.lower()}) | '
                         f"{row['phase']} | {row['original_days']:.1f} | {row['build_days']:.1f} | "
                         f"{row['verification_days']:.1f} | {price} | {jobs[key]['coordination_days']:.1f} | "
                         f"{assignment(key)} | {jobs[key]['total_float']:.1f} | {row['estimate_basis'] or '—'} |")
        lines.extend([f"| **Track {track}** | — | {cells(keys)} | "
                      f"{sum(jobs[k]['coordination_days'] for k in keys):.1f} | "
                      f"{sum(jobs[k]['planned_days'] for k in keys):,.1f} | — | — | — |", ""])

    lines.extend(["## Paid interfaces", "",
                  "These assignments draw from the parent totals above. Each has its own lead and prerequisites.", "",
                  "| Interface | Parent | Phase | Included effort | Slot | Float |",
                  "|---|---|---|---:|---|---:|"])
    for key in interfaces:
        parent = key.split(".")[0]
        job = jobs[key]
        lines.append(f"| {key} | [{parent}](#estimate-{parent.lower()}) | {job['phase']} | "
                     f"{assignment(key)} | {job['total_float']:.1f} |")
    lines.append("")
    return "\n".join(lines)
