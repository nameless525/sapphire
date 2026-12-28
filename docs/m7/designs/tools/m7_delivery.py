"""Publish one audited M7 assignment. Keep half-day ticks inside the solver."""
from collections import defaultdict

if __package__:
    from . import m7_acceleration as model, m7_production, m7_qualification
else:
    import m7_acceleration as model
    import m7_production
    import m7_qualification


def _timing(net, work):
    """Pick one continuous longest chain. Retain every tied job separately."""
    finish, tail = net.timing(work)
    limit = max(finish.values())
    # Prefer the content branch when it ties animation at S.
    key = min((k for k in finish if finish[k] == limit), key=lambda k: (k != "LC9", k))
    chain = [key]
    while True:
        tight = {p for p in net.before[key] if finish[p] + work[key][0] == finish[key]}
        for p, lag in net.lags(key, work):
            if finish[p] + lag == finish[key]:
                if key == "LC8" and not tight:
                    chain.append("Signed content")
                tight.add(p)
        if not tight:
            break
        key = min(tight)
        chain.append(key)
    return chain[::-1], {k: (limit - finish[k] - tail[k]) / 2 for k in finish}


def _bookings(roster, jobs):
    runs = defaultdict(list)
    for key, job in jobs.items():
        stage = job["stage"]
        runs[stage, job["lead"]].append((job["start"], job["end"], key))
        for h in job["helpers"]:
            runs[stage, h["slot"]].append((h["start"], h["end"], key + "/" + h["role"]))
    rows = []
    for stage, skills in roster.items():
        for slot, domains in enumerate(skills, 1):
            events = sorted(runs[stage, slot])
            if not events:
                raise ValueError(f"Unused M7 booking {stage}{slot}")
            first, last = events[0][0], events[-1][1]
            active = sum(b - a for a, b, _ in events)
            rows.append(dict(stage=stage, slot=slot, skills=domains, first=first, last=last,
                             booked_days=last - first, active_days=active, gap_days=last - first - active,
                             assignments=[k for _, _, k in events]))
    return rows


def _production():
    result = m7_production.production(model.CONTENT_DAYS, full=True)
    result["fallbacks"] = [
        dict(m7_production.production(days), middle_counts=list(pairs), middle_slots=sum(pairs),
             replan_required=True)
        for days, pairs in model.FALLBACK_PAIRS.items()
    ]
    return result


def build(index=None):
    """Compute from the same live inputs as the exploratory tool, never its report."""
    study = model.Study(model.CONTENT_DAYS, index)
    index = study.index
    splits = model.approved(study)
    roster = model.paired(model.ACTIVE_PAIRS)
    # solve independently replays every booking, prerequisite and budget.
    plan = study.solve(roster, "active", charge=1, custom=splits)
    work = model.tasks(index, True, splits, 1)
    raw = plan.pop("jobs")
    for field in ("tick_unit", "charge", "splits", "job_columns", "split_columns"):
        del plan[field]
    text = {}
    for line in model.DATA.read_text(encoding="utf-8").splitlines()[1:]:
        key, *fields = line.split("\t")
        if key in splits:
            if tuple(float(v) * 2 for v in fields[:5]) != splits[key]:
                raise ValueError("Split price changed while reading " + key)
            text[key] = dict(zip(model.HEADER[6:], fields[5:]))
    jobs, chains, engineering = {}, {}, {}
    for stage, net in study.net.items():
        chains[stage], floats = _timing(net, work)
        pure = model.Network(index, stage)
        engineering[stage] = max(pure.timing(work)[0].values()) / 2
        for k in net.keys:
            lead, a, b, side, extra = raw[k]
            duration, head, second, third = work[k]
            helpers, split = [], None
            if k in splits:
                split = dict(zip(model.HEADER[1:6], [v / 2 for v in splits[k]]), **text[k])
                for role, slot, ticks in (("side", side, second), ("extra", extra, third)):
                    if ticks:
                        helpers.append(dict(role=role, slot=slot, start=(a + head) / 2,
                                            end=(a + head + ticks) / 2, work=split[role + "_work"]))
            coord = len(helpers) / 2
            parent = k.partition(".")[0]
            effort = (duration + second + third) / 2
            planned = index.packages[k]["baseline_days"] + coord if k == parent else effort
            jobs[k] = dict(stage=stage, phase=index.phase[k], pillar=net.domain[k], parent=parent,
                           lead=lead, start=a / 2, end=b / 2, effort=effort, planned_days=planned,
                           coordination_days=coord, total_float=floats[k], critical=floats[k] == 0,
                           helpers=helpers, split=split)

    rows = _bookings(roster, jobs)
    total = plan["effort"]
    if not (sum(r["active_days"] for r in rows) == total ==
            sum(jobs[k]["planned_days"] for k in index.packages) ==
            sum(j["effort"] for j in jobs.values())):
        raise ValueError("M7 package, job and booking totals disagree")
    stage_chain = chains["A"] + ["A.receipt"] + chains["B"] + ["H.ready"] + chains["H"]
    plan.update(strategy="/".join(str(len(roster[s])) for s in model.STAGES),
                production=_production(), units="working days after verified M6 handoff",
                roster={s: list(group) for s, group in roster.items()}, jobs=jobs,
                chains=chains, chain=stage_chain, engineering_path=sum(engineering.values()),
                engineering_intervals=engineering, helper_charge_days=0.5,
                coordination_days=sum(j["coordination_days"] for j in jobs.values()),
                bookings=rows, booked_days=sum(r["booked_days"] for r in rows),
                reserve_days=round(total * .2, 2), envelope_days=round(total * 1.2, 2))
    return plan


def validate(packages, delivery):
    jobs = delivery["jobs"]
    start = max(jobs[k]["end"] for k in model.m7.CAMPAIGN_RECEIPT["requires"])
    if (delivery.get("production") != _production() or start != delivery["production_start"]
            or any(jobs[k]["start"] < start for k in model.m7.CAMPAIGN_RECEIPT["consumers"])
            or delivery["content_days"] != model.CONTENT_DAYS
            or start + model.CONTENT_DAYS != delivery["production_ready"]
            or delivery["production_ready"] > jobs["LC8"]["start"]):
        raise ValueError("Review production bookings and S107.Q to LC8 handoffs")
    ready = max(j["end"] for j in jobs.values() if j["stage"] != "H")
    if (delivery["receipts"]["S"]["receipt_ready_day"] != ready or
            any(j["start"] < ready for j in jobs.values() if j["stage"] == "H")):
        raise ValueError("H precedes S readiness")
    for key, row in packages.items():
        job = delivery["jobs"][key]
        label = f"[Active {job['planned_days']:.1f} owner-days](m7-delivery.md#job-{key.lower()})"
        if (label not in row["specification"] or row["specification"].count("m7-delivery.md#job-") != 1
                or job["planned_days"] != row["baseline_days"] + job["coordination_days"]):
            raise ValueError(f"Update active work link and price for {key}: {label}")


def slot(stage, n):
    return f"{stage}{n:02d}"


def link(key):
    return f"[{key}](#job-{key.lower()})"


def _render_production(plan):
    p = plan["production"]
    staff = p["staff"]
    start = plan["production_start"]
    lines = [
        "## Production bookings",
        "",
        f"Reserve {staff['writing']} writers, {staff['art']} art and sound specialists, "
        f"{staff['translation']} translators ({p['translators_per_locale']} per target), one English studio "
        f"and {staff['review']} independent text reviewers. Peak staffing reaches {p['daily_peak_people']} "
        "people plus the studio. Keep these slots separate from engineering and qualification. "
        "Budget 1,129 person-days and 16 English studio days.",
        "",
        "Offsets count working days from the last joint S107.Q signature. The M6 column assumes timely "
        f"approval on day {start:g}. Each batch budgets {p['words_per_batch']:,} source words per target "
        f"and {p['accepted_english_lines_per_batch']} accepted English lines.",
        "",
        "| Batch | Offset | Day from M6 | Writer-days | 8-day assets | 4-day assets | Art and sound days | Last downstream offset |",
        "|---|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for i, day in enumerate(p["handoffs"]):
        end = max(b[4] for b in p["bookings"] if b[2] == i + 1)
        lines.append(f"| {i + 1} | +{day} | {start + day:g} | {p['writer_days'][i]} | "
                     f"{p['asset_units_8d'][i]} | {p['asset_units_4d'][i]} | {p['asset_days'][i]} | +{end} |")
    lines += [
        "",
        f"Review all four batches together from +{p['review_start']} to +{p['days']}. "
        "The [manifest](m7-manifest.json) lists every shift in `delivery.production.bookings`. "
        "Slots start at one within each role. Review slots follow `review_locales`. Translator groups "
        "follow `translation_locales`. Each translation day covers 1,500 words, each studio day 100 lines.",
        "",
    ]
    for gate, requirements in p["evidence_required"].items():
        label = "Each batch" if gate == "batch" else gate
        lines.append(f"- **{label}** " + " ".join(requirements))
    lines += [
        "",
        "**If the pilot or a handoff misses**, stop dependent work and replan from actual receipts. "
        "Replay the proposed alternative with `python3 -ISB designs/tools/m7_acceleration.py` and the "
        "arguments below. Reconfirm every booking, review and signature before adopting a new schedule.",
        "",
    ]
    for case in p["fallbacks"]:
        counts = " ".join(map(str, case["middle_counts"]))
        lines.append(f"- {case['days']} production days with {case['middle_slots']} middle engineers "
                     f"and up to {case['daily_peak_people']} production staff plus the studio. "
                     f"Use `--content-days {case['days']} --counts {counts}`.")
    return lines


def render(plan):
    jobs = plan["jobs"]
    lines = [
        f"# M7 assignments · {plan['strategy']}",
        "",
        "[Master plan](m7-plan.md) · [Phase schedule](m7-schedule.md) · [Estimates](m7-estimates.md) · "
        "[Evidence](m7-integration.md) · [Alternatives](m7-acceleration.md) · [Manifest](m7-manifest.json)",
        "",
        f"**{plan['days']:g} engineering working days from verified M6 handoff**, conditional on staffing, production and approvals. "
        f"Budget {plan['effort']:,.1f} engineering owner-days including {plan['coordination_days']:g} for coordination. "
        f"Hold {plan['reserve_days']:,.1f} separately. Production staff, human qualification and external waits require separate bookings.",
        "",
        "Use the [bookings](#bookings) to assign people and reserve equipment. Open an [assignment](#assignments) "
        "for dates, then its package for dependencies, acceptance and recovery. Each [parallel package](#parallel-packages) "
        "also has a handoff checklist. Generated by `python3 -ISB designs/tools/m7.py --write`.",
        "",
        "## Critical path",
        "",
        f"Engineering precedence takes {plan['engineering_path']:g} days. With production overlapping engineering, "
        f"the binding path takes {plan['path']:g} days. Each row gives one continuous chain and every other job "
        "with zero precedence float.",
        "",
        "| Block | Days | One binding chain | Other tied work |",
        "|---|---:|---|---|",
    ]
    for s, chain in plan["chains"].items():
        ties = [link(k) for k in plan["critical"][s] if k not in chain]
        path = " → ".join(link(k) if k in jobs else f"**{plan['content_days']} d signed content**" for k in chain)
        lines.append(f"| {s if s != 'B' else 'B1–S'} | {plan['intervals'][s]['path']:g} | {path} | {', '.join(ties) or '—'} |")

    if jobs["LC9"]["end"] == jobs["AK20"]["end"] == plan["receipts"]["S"]["receipt_ready_day"]:
        lines += ["", f"{link('LC9')} and {link('AK20')} both finish on day {jobs['LC9']['end']:g}. "
                  "Earlier content delivery alone cannot advance S. A delay to either branch moves S and H."]
    lines += [
        "",
        m7_qualification.summary(plan),
        "",
        *m7_qualification.critical(plan),
        "",
        "All release columns use elapsed weeks. The last adds 24 simultaneous real-time references at each seal. "
        "Use the [signed S offsets](m7-qualification.md#shift-h) to move the H assignments below. "
        "Keep the full 25.5 working days and both human waves.",
        "",
        "### Entry and release controls",
        "",
        "1. **Before A**, verify the [M6 handoff](m7-plan.md#m6-handoff), name leads and independent reviewers, "
        "and confirm devices, studios and subskills. Obtain I11 and desktop, physical iOS and Android evidence before A.receipt. "
        "Keep D3’s last half-day for the joint ED12–14 merge and D1 replay checks.",
        "2. **During B1–S**, preserve the [spike gates](m7-acceptance.md#spike-gates), ordered phase receipts, "
        "shared-file order, [V1–V4](m7-acceptance.md#mixed-transition) and fixture reruns. "
        f"At day {plan['production_start']:g} at earliest, require LC0, ED7 and GK0 to sign S107.Q together before "
        "LC1–LC17 and production. This grants local entry only. Keep full Q approval in order.",
        f"3. **Before LC8**, sign all four [campaign deliveries](m7-acceleration.md#deliver-content-in-parallel) "
        f"and locale reviews. Hold assembly until at least day {plan['production_ready']:g}. "
        "Reopen dependent lines, captures and checks on any changed input. Preserve the LC9 live runs.",
        f"4. **Before H**, day {plan['receipts']['S']['receipt_ready_day']:g} is an engineering projection. "
        "Wait for all non-H receipts, both signed S108 rehearsals, Exits 63–64 and S125. Move the entire H block "
        "with actual sign-off. Repeat the transition, six-hour S39 and ten-year S47. Seal the same candidate for "
        "fresh H qualification, both S108 arms and S125 including S117–124. Require Exits 62 and 65.",
        "5. **On a miss**, hold the handoff and affected successors. Keep the reference, record the failure, "
        "repeat the original and added checks on the corrected revision and rebook affected slots. Recompute from "
        "actual inputs before promising dates. No time saving permits a test waiver.",
        "",
        *_render_production(plan),
        "",
        "## Bookings",
        "",
        "Slot numbers restart at each stage. B means B1–S. Each digit is one qualification. "
        "1 covers characters and physics, 2 rendering, 3 living world, 4 gameplay and 5 Studio and operations. "
        "Check the exact specialization before assigning a person.",
        "",
        f"Full-stage reservation costs {plan['slot_days']:,.1f} person-days. First through last bookings use "
        f"{plan['booked_days']:,.1f} including internal gaps. Keep defect owners reachable. All times use half-open "
        "working-day intervals. H dates move together after signed S.",
        "",
        "| Slot | Skills | First | Last | Booked | Assigned | Gap |",
        "|---|---|---:|---:|---:|---:|---:|",
    ]
    for b in plan["bookings"]:
        lines.append(f"| {slot(b['stage'], b['slot'])} | {' + '.join(b['skills'])} | {b['first']:g} | "
                     f"{b['last']:g} | {b['booked_days']:g} | {b['active_days']:g} | {b['gap_days']:g} |")

    order = sorted(jobs, key=lambda k: (jobs[k]["start"], jobs[k]["lead"], k))
    lines += [
        "",
        "## Assignments",
        "",
        "Sum **job** effort once across this table. **Family** includes the parent, its separately scheduled "
        "interfaces and coordination. Dotted IDs are paid interfaces within that family. "
        "Float measures precedence alone. Before moving any job, recheck the lead, helpers, equipment and receipts.",
        "",
        "| Work | Phase | Lead | Start | End | Job | Family | Float | Handoff |",
        "|---|---|---|---:|---:|---:|---:|---:|---|",
    ]
    for key in order:
        j = jobs[key]
        parent = j["parent"]
        family = f"{j['planned_days']:g}" if key == parent else link(parent)
        handoff = f"[Split](#split-{key.lower()})" if j["split"] else ("Interface" if key != parent else "Lead")
        ref = f'<a id="job-{key.lower()}"></a>[{key}](m7-plan.md#pkg-{parent.lower()})'
        slack = "**0**" if j["critical"] else f"{j['total_float']:g}"
        lines.append(f"| {ref} | {j['phase']} | {slot(j['stage'], j['lead'])} | {j['start']:g} | {j['end']:g} | "
                     f"{j['effort']:g} | {family} | {slack} | {handoff} |")
    lines += [
        "",
        "## Parallel packages",
        "",
        "Freeze the contract on one revision before delegating. Integrate after every branch returns. "
        "The lead owns the full window, including coordination and serial verification. Keep all original "
        "completion, regression, recovery and independence requirements. Record branch results with the "
        "parent evidence. A helper cannot approve their own work.",
    ]
    for key in order:
        j = jobs[key]
        spec = j["split"]
        if not spec:
            continue
        stage = j["stage"]
        a = j["start"]
        b = a + spec["head"]
        c = b + spec["main"]
        d = c + j["coordination_days"]
        lines += [
            "",
            f'### <a id="split-{key.lower()}"></a>{key} · {slot(stage, j["lead"])}',
            "",
            f"[Assignment](#job-{key.lower()}) · [Full requirements](m7-plan.md#pkg-{key.lower()}) · "
            f"[Effort](m7-estimates.md#estimate-{key.lower()})",
            "",
            f"- **Lead** · prepare {a:g}–{b:g}, implement {b:g}–{c:g}. {spec['lead_work']}",
        ]
        for h in j["helpers"]:
            lines.append(f"- **{slot(stage, h['slot'])}** · {h['start']:g}–{h['end']:g}. {h['work']}")
        lines.append(f"- **Lead** · integrate {c:g}–{d:g}, verify {d:g}–{j['end']:g}. {spec['merge_check']}")
    return "\n".join(lines) + "\n"

