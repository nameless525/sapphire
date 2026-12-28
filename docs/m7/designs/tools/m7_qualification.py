#!/usr/bin/env python3
"""M7 release calendars and whole-history assignments. No release credit."""
import argparse
from itertools import product
import json
from pathlib import Path
import sys

if __name__ == "__main__" and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))

PACES = {10: "Standard", 15: "First validation", 20: "Accelerated",
         24: "Four starts over six days", 25: "Five starts over five days"}
DEFAULT = 10
PAIRS = {"S": 6, "H": 14}
SCRIPT_DAYS = {"S": 2, "H": 1}
HUMAN_DAYS = {"S": 4, "H": 6}
FUNDED = 1280
PRODUCTION = ("D0", "LC0", "ED7", "GK0", "LC8", "LC9")
CAP = 20
SCRIPT_READERS = {"S": 12, "H": 24}
PLAYERS = {"S": 14, "H": 44}
ACTIVE = {"S": 879, "H": 3358}
HUMAN_WEEKS = {"S": 1, "H": 2}
HUMAN_HOURS = {"S": 156, "H": 664}
SCRIPT_HOURS = 96
SOURCES = {"S108": "ADMIT", "S116": "ADMIT", "S120": "ANIM", "S123": "ANIM", "S125": "ANIM"}
POLICY = (
    "Only the three 300-hour Continuity histories may exceed ten active hours per week. "
    "Test feasibility at 15 first. Before recruitment, independently validate and sign the specific higher pace, "
    "rest, access and reserves for both S and H. "
    "Without evidence for a higher pace, use ten and recheck capacity. "
    "After lock, stop on a breach and follow impact and rerun rules. Never change pace in flight."
)
EXCLUSIONS = (
    "Weeks from verified M6 handoff include engineering with production, script reading, play, "
    "7–14 day recall and human reading. Add uncovered validation, controls, enrollment, excluded "
    "time, admission, animation, other exits, disputes, sign-off, fixes and repeats."
)


def require(ok, message):
    if not ok:
        raise ValueError(message)


def gates():
    """Completion dependencies. Independent tasks may prepare earlier than their join."""
    result = {}

    def add(key, after, owners, lead, evidence):
        require(key not in result and set(after.split()) <= result.keys(), key + " dependencies")
        result[key] = dict(requires=after.split(), packages=owners.split(), lead=lead,
                           evidence=evidence, status="open")

    add("PREP", "", "D0 LC0 ED7 GK0 LC8", "Release lead",
        "Verify M6, production pilot and staffing. Reserve readers, monitors, interpreters, devices, labs and relief.")
    add("PACE", "PREP", "LC0 LC7 ST8 LC17", "Independent study lead",
        "Record the signed common pace, eligibility, comparison evidence, calendars and slower fallback before recruitment.")
    for s in "SH":
        if s == "S":
            add("S.SEAL", "PACE", "LC0 ED7 GK0 LC8 LC9 AK20", "Build lead",
                "Verify signed S107.Q, all four deliveries and final locale receipts before LC8. Verify LC9, AK20 "
                "and all non-H engineering. Seal the rehearsal and common lock.")
        else:
            add("H.START", "S.SIGN", "L32", "H lead",
                "Verify all non-H approvals and actual signed rehearsal time before L32. Shift every H assignment together.")
            add("H.BUILD", "H.START", "L32 L33 L34 L35 L36", "H lead",
                "Record L36 completion after both branches rejoin. Preserve the L33 interface and full verification.")
            add("H.SEAL", "H.BUILD", "L36 LC9 AK20", "Build lead",
                "Seal the final candidate after L36. Bind signed S evidence and the unchanged common lock.")
        add(s+".SCRIPT", s+".SEAL", "LC9 LC17", "Control lead",
            f"Verify all 24 references, controls and life calendars. Record {SCRIPT_READERS[s]} primary script readers or signed relief, "
            "completed checks and sealed S123 draws before enrollment.")
        add(s+".PLAY", s+".SCRIPT", "LC9 LC17", "Study operations",
            f"Verify paired controls, consent and {PLAYERS[s]} fresh histories. Retain every checkpoint, cold return, "
            f"exclusion and capture across {ACTIVE[s]:,} active hours.")
        add(s+".RECALL", s+".PLAY", "LC9 LC17", "Interview lead",
            "Collect every private, uncued follow-up 168–336 hours after its own final active second. Retain the first answer.")
        add(s+".ADMIT", s+".RECALL", "LC9 LC17", "Evidence custodian",
            "Admit both complete packets jointly. Verify original records, assignment conflicts, separation and all follow-ups.")
        add(s+".READ", s+".ADMIT", "LC9 LC17", "Review lead",
            "Two independent reads of every whole history. Mask ratings for recall, reconcile after separate decisions. "
            "Resolve all holds and sign each S108 arm.")
        add(s+".ANIM", s+".PLAY", "AK15 AK18 AK20", "Animation panel",
            "Complete independent S117–S124 and route review, including natural motion, blind panels, "
            "branches, worst cases and both presentation modes.")
        add(s+".SIGN", s+".READ "+s+".ANIM", "LC9 AK20", "Release chair",
            ("Require Exits 63–64, both S108 decisions and independent animation approval before S125. "
             "Verify every non-H receipt and the required transition before H." if s == "S" else
             "Require both final S108 decisions, all eight animation fixtures and independent review before S125. "
             "Verify Exits 62 and 65 and all remaining exits, repeats, soaks and G1–G10 before release."))
    return result


GATES = gates()


def bindings(key, package):
    direct = [k for k,row in GATES.items() if key in row["packages"]]
    feeds = {sid:[s+"."+target for s in "SH"] for sid,target in SOURCES.items()
             if sid in package["scenarios"]}
    if not direct and not feeds:
        return None
    return dict(gates=direct, supplies=feeds, record="m7-qualification.md#owner-"+key.lower())


def offsets(delivery):
    jobs = delivery["jobs"]
    ready = delivery["receipts"]["S"]["receipt_ready_day"]
    after = delivery["intervals"]["H"]["days"]
    require(ready == jobs["L32"]["start"] and max(jobs[k]["end"] for k in ("AK20","LC9")) <= ready
            and delivery["days"] == ready + after == jobs["L36"]["end"],
            "S/H boundary moved. Recheck readiness and shifted dates.")
    return ready, after


def h_window(delivery, key):
    job = delivery["jobs"][key]
    ready, _ = offsets(delivery)
    return [round((job[k]-ready)/5, 1) for k in ("start","end")]


def path(delivery, pace, s_roster="primary", h_roster="primary"):
    rosters = dict(S=s_roster, H=h_roster)
    require(all(v in ("primary", "relief") for v in rosters.values()), "unrecognized reader roster")
    require(type(pace) is int and pace in PACES, "use one registered common pace")
    before, after = offsets(delivery)
    play = max(10, (300+pace-1)//pace)
    result = {}
    # Half-days are tenths of a week.
    for lag in (1,2):
        tick = int(2*before)
        for s in "SH":
            if s == "H":
                tick += int(2*after)
            seal = tick
            primary = rosters[s] == "primary"
            script = tick + (2*SCRIPT_DAYS[s] if primary else 10)
            played = script + 10*play
            recalled = played + 10*lag
            tick = recalled + (2*HUMAN_DAYS[s] if primary else 10*HUMAN_WEEKS[s])
            for name,point in (("SEAL",seal), ("SCRIPT",script), ("PLAY",played),
                               ("RECALL",recalled), ("ADMIT",recalled), ("READ",tick), ("SIGN",tick)):
                result.setdefault(s+"."+name, []).append(point/10)
    result["H.START"] = result["S.SIGN"][:]
    result["H.BUILD"] = result["H.SEAL"][:]
    windows = {k:{name:[round(t+delta,1) for t in result["H.START"]]
                  for name,delta in zip(("start","end"),h_window(delivery,k))}
               for k,j in delivery["jobs"].items() if j["phase"] == "H"}
    return dict(continuity_hours=pace, other_hours=10, play_weeks=play, label=PACES[pace],
                reader_rosters=rosters, daily_starts=4 if pace==24 else pace//5,
                play_days_per_week=6 if pace==24 else 5,
                spare_hours_per_continuity_player=play*pace-300,
                conditional=pace!=DEFAULT, milestone_weeks=result, h_jobs=windows,
                release_weeks=result["H.SIGN"][:],
                with_reference_execution=[round(n+200/168,2) for n in result["H.SIGN"]])


def brief(delivery, key, package):
    row = bindings(key,package)
    if delivery["jobs"][key]["phase"] == "H":
        if not row:
            row = dict(gates=[], supplies={}, record="m7-qualification.md#shift-h")
        row["weeks_after_signed_S"] = h_window(delivery,key)
    if row:
        row["instruction"] = ("Hold for actual signed S. " if "weeks_after_signed_S" in row else "") + (
            "Scripts use 12 S and 24 H readers for 2 and 1 days, then 12 S and 28 H human readers for 4 and 6 days after admission. Use ten hours per player per week. "
            "Only Continuity may use 15, 20, 24 or 25 with independent pre-lock approval.")
        if key in PRODUCTION:
            row["production"] = "m7-delivery.md#production-bookings"
            row["instruction"] += (" Verify pilot, signed local S107.Q and the four batches at +6/+10/+15/+19 days. "
                                   "Hold LC8 for downstream checks and all nine locale approvals at +34 days.")
    return row


def modules():
    if __package__:
        from . import m7_qualification_bookings as calendars, m7_qualification_readers as readers
        from . import m7_qualification_dispatch as dispatch
    else:
        import m7_qualification_bookings as calendars
        import m7_qualification_readers as readers
        import m7_qualification_dispatch as dispatch
    return calendars, readers, dispatch


def assignments():
    _, _, dispatch = modules()
    pools = dispatch.active()
    for s,n in PAIRS.items():
        primary = pools[s]["primary"]
        require((len(primary["script_readers"]), len(primary["human_pairs"]),
                 primary["script_days"], primary["human_days"]) ==
                (SCRIPT_READERS[s], n, SCRIPT_DAYS[s], HUMAN_DAYS[s]), "dispatch drift")
        for choice, roster in pools[s].items():
            dispatch.verify(s,choice,roster)
            if choice == "relief":
                require(roster["script_days"]==5 and roster["human_days"]==5*HUMAN_WEEKS[s],
                        "relief reservations")
    return dict(kind="assignments", planning_only=True, weekly_cap=CAP, daily_cap=4, waves=pools)


def appointments(pace, *, details=True):
    require(type(pace) is int and pace in PACES, "unsupported pace")
    calendars, _, _ = modules()
    rows = calendars.appointments(pace, details=details)
    require([(r["stage"],r["recall_days"]) for r in rows] ==
            [(s,d) for s in "SH" for d in (7,14)], "wave order")
    for row in rows:
        s = row["stage"]
        require(row["histories"]==PLAYERS[s] and row["play_hours"]==ACTIVE[s]
                and row["through_recall"]==(300+pace-1)//pace+row["recall_days"]//7, "calendar disagreement")
    return dict(kind="appointments", planning_only=True, continuity_hours=pace,
                conditional=pace!=DEFAULT, policy=POLICY,
                format="Choose one recall variant per stage. Sessions [week,weekday,UTC minute,observer]. "
                       "Interviews [week,weekday,UTC minute,interviewer,minutes,checkpoint hour], 0 for recall. "
                       "Weeks from play start, Monday=1. Separate staff pools. Real clocks govern eligibility. "
                       "Where present protected_recalls replace the interviews. Choose one alternative. "
                       "Bookings [UTC minute from Monday midnight, interviewer, minutes, history, purpose]. "
                       "Reserve only before contact. Lost days count Monday through Saturday from one.",
                waves=rows)


def build(delivery, packages):
    _, readers, _ = modules()
    before, after = offsets(delivery)
    roles = assignments()
    resources = {}
    for s,n in PAIRS.items():
        wave = readers.cal.wave(s,DEFAULT,1)
        resources[s] = dict(histories=PLAYERS[s], active_hours=ACTIVE[s], scripts=24,
            interview_hours_per_side=wave["interview_hours_per_side"], script_readers=SCRIPT_READERS[s],
            human_readers=2*n, script_hours=SCRIPT_HOURS, human_hours=HUMAN_HOURS[s],
            script_days=SCRIPT_DAYS[s], human_days=HUMAN_DAYS[s], person_hours=wave["person_hours"],
            reader_hours_reserved=roles["waves"][s]["primary"]["reserved_hours"])
    active = sum(r["person_hours"] for r in resources.values())
    booked = sum(r["reader_hours_reserved"] for r in resources.values())
    review = sum(r["script_hours"]+r["human_hours"] for r in resources.values())
    require((active, booked, review) == (9650,1056,1012), "reprice qualification")
    owners = {k:b for k,p in packages.items() if (b:=bindings(k,p))}
    require(all(set(g["packages"])<=owners.keys() for g in GATES.values()),"unknown gate owner")
    cases = {}
    for pace in PACES:
        plan = path(delivery,pace)
        rows = appointments(pace,details=False)["waves"]
        plan["bookings"] = rows
        pauses = sum(r["minimum_observer_break_hours_between_starts"] for r in rows if r["recall_days"]==7)
        plan["observer_break_hours"] = pauses
        plan["reserved_hours_with_review_and_breaks"] = active + sum(ACTIVE.values())/4 + pauses + FUNDED-review
        plan["backup_interviewer_hours"] = sum(r["backup_hours"] for r in rows if r["recall_days"]==7)
        plan["reserved_hours_with_review_and_breaks"] += plan["backup_interviewer_hours"]
        plan["relief_paths"] = {}
        for s,h in product(("primary","relief"),repeat=2):
            if s==h=="primary":
                continue
            alt = path(delivery,pace,s,h)
            alt["standby_reader_hours"] = FUNDED-sum(roles["waves"][k][v]["reserved_hours"]
                                                     for k,v in alt["reader_rosters"].items())
            require(alt["standby_reader_hours"]>=0, "relief exceeds funding")
            plan["relief_paths"][s+"_"+h] = alt
        cases[str(pace)] = plan
    return dict(kind="qualification", planning_only=True, default_hours=DEFAULT, policy=POLICY,
                exclusions=EXCLUSIONS, before_S_days=before, after_signed_S_days=after,
                gates=gates(), owners=owners, staff=resources, weekly_reader_cap=CAP, review_hours=review,
                daily_reader_cap=4, window_reader_hours=booked, standby_reader_hours=FUNDED-booked,
                reserved_reader_hours=FUNDED, person_hours=active, turnaround_hours=sum(ACTIVE.values())/4,
                cases=cases, assignments=roles["waves"])


def span(values):
    a,b = values
    return f"{a:g}" if a==b else f"{a:g}–{b:g}"


def summary(delivery):
    paths = [path(delivery, p) for p in PACES]
    return ("**[Release path](m7-qualification.md)** · " + " · ".join(
        f"{p['continuity_hours']} h → {span(p['release_weeks'])} weeks" for p in paths) +
        ". Script review takes 12 S readers for two days and 24 H readers for one. After joint admission, reserve 12 S readers for four days and 28 H readers for six at four hours per day. "
        "Ten hours is the weekly player default. Only the three Continuity players may use the higher paces "
        "with independent approval before the common lock. Add uncovered controls, admission, approval and repeat time.")


def critical(delivery):
    return ["| Continuity h/week | S seal | Signed S / H start | L36 | Final decision | With main runs |",
            "|---|---:|---:|---:|---:|---:|"] + [
        f"| {p} · {PACES[p]}{' only if approved' if p!=DEFAULT else ''} | "
        + " | ".join(span(c["milestone_weeks"][k]) for k in ("S.SEAL","S.SIGN","H.BUILD","H.SIGN"))
        + f" | {span(c['with_reference_execution'])} |"
        for p in PACES for c in (path(delivery,p),)]


def gate_links(keys):
    return " · ".join(f"[{k}](#gate-{k.lower().replace('.','-')})" for k in keys) or "—"


def owner_links(info):
    codes = info["gates"] + list(info["supplies"])
    return f"[{' · '.join(codes)}]({info['record']})"


def render(delivery, plan):
    cases = plan["cases"]
    out = [
        "# M7 qualification and release",
        "",
        "[Plan](m7-plan.md) · [Engineering assignments](m7-delivery.md) · [Implementation register](m7-integration.md) · "
        "[Release order](m7-schedule.md#release-sequence) · [Calculator](release-study/calculator.html) · "
        "[Capacity analysis](release-study/README.md)",
        "",
        "**Plan on "+span(cases["10"]["release_weeks"])+" weeks plus uncovered waits.** All 20 checkpoints are open. "
        "M6 is unverified. Ten hours remains the default. The other four calendars are conditional. "
        "A projected date never signs a decision. "+POLICY,
        "",
        "## Release critical path", "", EXCLUSIONS, "",
        *critical(delivery), "",
        "The last column adds 24 continuous 100-hour references per seal at real time on 24 independent machines. "
        "The other columns use the original comparison basis. The endpoints differ only in recall lag. "
        "Keep the [controls and both outcomes](m7-campaign.md#prove-the-alternatives), additional seeds, branches and witnesses. "
        "A full ten-hour control group for pace validation alone takes at least 31–32 weeks through recall. "
        "Charge any uncovered time before taking credit for acceleration.",
        "",
        f"The [engineering chain](m7-delivery.md#critical-path) reaches S readiness on day {plan['before_S_days']:g}. "
        "LC9 and AK20 supply the build and harness. Each seal starts independent control and animation work. "
        "Script review → play → last recall → joint admission → independent decisions on both arms controls the reference dates. "
        "Wait for the latest of that chain, independent animation evidence and every other applicable hold, then add sign-off. "
        "Resolve shared staff and hardware conflicts before overlapping lanes. A later finish moves all successors.",
        "",
        "| Earliest milestone, week | 10 h | 15 h | 20 h | 24 h | 25 h |", "|---|---:|---:|---:|---:|---:|",
    ]
    for k in GATES:
        if k in cases["10"]["milestone_weeks"]:
            out.append(f"| {gate_links([k])} | " + " | ".join(
                span(c["milestone_weeks"][k]) for c in cases.values()) + " |")
    out += ["", "Equal planning weeks reserve no extra delay. Record distinct actual timestamps in the required "
            "[strict order](m7-campaign.md#study-start). Rebook late evidence. Keep the original observations.", "",
            '<a id="shift-h"></a>', "### Shift the H assignments", "",
            f"Add each offset to the actual H start after signed S. L36 follows {plan['after_signed_S_days']:g} working days "
            "later if no further delay occurs. The finish columns show projected elapsed weeks from handoff.", "",
            "| Work | Start offset | End offset | 10 h finish | 15 h finish | 20 h finish | 24 h finish | 25 h finish |", "|---|---:|---:|---:|---:|---:|---:|---:|"]
    for key in sorted(cases["10"]["h_jobs"], key=lambda k:delivery["jobs"][k]["start"]):
        a,b = h_window(delivery,key)
        out.append(f"| [{key}](m7-delivery.md#job-{key.lower()}) | +{a:g} | +{b:g} | " +
                   " | ".join(span(c["h_jobs"][key]["end"]) for c in cases.values())+" |")
    out += ["", "## Checkpoints", "",
            "Rows describe completion dependencies. Play and interviews proceed individually. The last recall closes the wave. "
            "Animation work starts as its inputs become available and joins after the final captures. Keep signed evidence "
            "in the protected archive. Enter only receipt references in the tracker. See the "
            "[pace decision](m7-life-trials.md#continuity-pace) and [animation joins](m7-animation.md#ak20).", "",
            "| Open checkpoint | After | Lead | Packages | Required evidence |", "|---|---|---|---|---|"]
    for key,g in GATES.items():
        refs = " · ".join(f"[{p}](#owner-{p.lower()})" for p in g['packages'])
        out.append(f'| <a id="gate-{key.lower().replace(".","-")}"></a>{key} | {gate_links(g["requires"])} | '
                   f'{g["lead"]} | {refs} | {g["evidence"]} |')
    out += ["", "## Staff and equipment", "",
            "The [review protocol](m7-campaign.md#assign-independent-readers) keeps one four-hour check per script and "
            "two independent readers per complete human history. Use one complete script per reader per service day. "
            "They return for human review after joint admission. Verify actual qualifications, language, conflicts, "
            "training and availability. Keep 20 hours per week per reader. Staff animation and adjudication separately.",
            "", "| Wave | Histories | Active h | Script readers × days | Human readers × days | Script h | Human review h | Reserved reader h |",
            "|---|---:|---:|---:|---:|---:|---:|---:|"]
    for s,r in plan["staff"].items():
        out.append(f"| {s} | {r['histories']} | {r['active_hours']:,} | {r['script_readers']} × {r['script_days']} | "
                   f"{r['human_readers']} × {r['human_days']} | {r['script_hours']} | {r['human_hours']} | {r['reader_hours_reserved']} |")
    out += ["", "Total 58 histories, 4,237 active hours and 1,012 review hours. The 1,280 reserved reader-hours include "
            "1,056 in the four windows and 224 separately funded standby hours. Add only 268 hours beyond the core to the 9,650 person-hours already including "
            "review, then add 1,059.25 observer turnaround hours, minimum breaks and 29 backup interviewer-hours for the dedicated calendars. Budget actual waiting, "
            "training, cover and setup separately.", "",
            "| Pace | Wave | Peak starts/wk | Observers | Interviewers incl. reserves | Units | ML Android | Shortest staffed reset, min |",
            "|---:|---|---:|---:|---:|---:|---:|---:|"]
    for pace,c in cases.items():
        for s in "SH":
            a,b = [r for r in c["bookings"] if r["stage"]==s]
            out.append(f"| {pace} | {s} | {a['peak_starts_week']} | {a['observers']} | "
                       f"{max(a['standby_interviewers'],b['standby_interviewers'])} | {a['devices']} | {a['inventory']['ML/Android']} | "
                       f"{a['shortest_reset_staffed_minutes_09_17'] or 'Dedicated'} |")
    out += ["", "Reserve separate observers and interviewers. Each observer has up to 24 starts per week with 60 active "
            "minutes, 15 minutes of turnover and at least 90 minutes between starts. Verify archive, isolation and reinstall "
            "in the staffed reset window or add devices. Allow excluded time. At 15 h the seven H observers have only two "
            "spare starts over the wave. Book relief. The 10 and 15 h examples use weekday resets. At 20, 24 and 25 h, "
            "hold a dedicated device per history with separate spares. Reserve 30 minutes of rest after each session or "
            "intervening interview. Keep non-Continuity players at two weekday starts and ten hours per week or less.", "",
            "### Continuity calendars", "",
            "Use the [pace protocol](m7-life-trials.md#continuity-pace) for all three 300-hour histories. "
            "A fresh full-duration ten-hour comparison would have to start by week 4.3–5.3 even for a lock as late "
            "as S readiness, earlier by all setup and analysis. Prove representativeness and allow actual time. "
            "No approval is recorded here.", "",
            "| Weekly cap | Starts per day | Days available | Play weeks | In-window spare hours per long history |",
            "|---:|---:|---|---:|---:|",
            *(f"| {p} | {c['daily_starts']} | Monday–{'Saturday' if p=='24' else 'Friday'} | "
              f"{c['play_weeks']} | {c['spare_hours_per_continuity_player']} |" for p,c in cases.items()), "",
            "At 24 h, protect the last Thursday through Saturday with dedicated Saturday relief. Rebook up to three "
            "lost days and extend for further losses. At 25 h the fifth daily start needs separate approval. "
            "Reserve a thirteenth week outside the 12-week projection. Never exceed the locked pace or skip rest.", "",
            "Check each actual final second plus 168–336 hours. Dedicated alternatives reserve first contact at "
            "+168.5 hours and one backup two days later, rolling a weekend backup to Monday. Recheck custody, "
            "access and conflicts. Use only one slot and retain the first answer. Protect a backup on the two slower "
            "calendars separately. No example includes holidays or excluded time.", "",
            "| Pace | Minimum observer breaks, h | Total reserved with reader capacity and minimum breaks, h |",
            "|---:|---:|---:|"]
    for pace,c in cases.items():
        out.append(f"| {pace} | {c['observer_break_hours']:,.2f} | {c['reserved_hours_with_review_and_breaks']:,.2f} |")
    return "\n".join(out + details(plan)) + "\n"


def details(plan):
    out = ["", "## Reader dispatch", "",
           "Use the primary roster with four reading hours per working day. If unavailable before dispatch, approve "
           "the weekly relief allocation independently per wave and rebook the longer path. Keep 1,280 hours funded. "
           "With S relief, allow five days each for scripts and human reading, adding 0.8 weeks before H. "
           "With H relief, allow five and ten days, adding 1.6 weeks to final review and play scheduling. Recheck conflicts after any "
           "change. A mid-read replacement restarts the independent read. Keep both readers for the entire history, "
           "including when a read spans weeks. Do not pool judgments or start early.", ""]
    out += ["| Pace | Both primary | S relief | H relief | Both relief |",
            "|---:|---:|---:|---:|---:|"]
    for p,c in plan["cases"].items():
        out.append(f"| {p} | {span(c['release_weeks'])} | " + " | ".join(
            span(c["relief_paths"][k]["release_weeks"]) for k in
            ("relief_primary","primary_relief","relief_relief")) + " |")
    out += ["", "All results are weeks from verified handoff before uncovered waits. "
            "The two relief rosters together reserve 1,160 hours and leave 120 for additional coverage.", ""]
    for name in ("primary","relief"):
        out += [f"### {name.title()} allocation", "", "| Wave | Script reader | Route and policy checks in day order |","|---|---|---|"]
        for s,pool in plan["assignments"].items():
            for person,keys in pool[name]["script_readers"].items():
                out.append(f"| {s} | {person} | " + ", ".join(k.split("/script/")[1] for k in keys)+" |")
        out += ["", "| Wave | Independent readers | Whole histories | Hours per person by day |", "|---|---|---|---:|"]
        for s,pool in plan["assignments"].items():
            for p in pool[name]["human_pairs"]:
                who = " and ".join(p["reviewers"])
                work = ", ".join(k.split("/",2)[-1] for k in p["reading_hours_per_person_by_history_and_week"])
                loads = " / ".join(map(str,p["hours_each_by_day"]))
                out.append(f"| {s} | {who} | {work} | {loads} |")
        out.append("")
    out += ["## Package responsibilities", "",
            "Keep each package’s original scenarios and due stages. Direct responsibilities are separate from "
            "supporting evidence. Feed S108 and S116 evidence into joint admission, and S120, S123 and S125 "
            "material into independent animation review. Repeat on the required builds, including every upstream "
            "check reopened by the [impact report](m7-schedule.md#impact--scope-change-closure).", "",
            "| Owner | Direct checkpoints | Evidence supplied |", "|---|---|---|"]
    for k,b in plan["owners"].items():
        feeds = " · ".join(f"[{sid}](m7-acceptance.md#checks-{sid.lower()})" for sid in b["supplies"]) or "—"
        out.append(f'| <a id="owner-{k.lower()}"></a>[{k}](m7-plan.md#pkg-{k.lower()}) | '
                   f'{gate_links(b["gates"])} | {feeds} |')
    return out + ["", "## Hold and repeat", "",
        "A failed or incomplete packet stays open. Preserve the original evidence, diagnose and fix the cause, "
        "then apply the [same-lock sample and rerun limits](m7-campaign.md#record-and-decide). "
        "Replacing signed S invalidates its dependent H results. Changing the common lock reopens both waves in order. "
        "Run the [animation repeats](m7-animation.md#ak20) independently. No credit for pilot work or alternate histories.", "",
        "## Reproduce", "",
        "Regenerate with `python3 -ISB designs/tools/m7.py --write`. Use the [planner](tools/m7_qualification.py) "
        "for an offline export. Substitute 10, 15, 20, 24 or 25 for the desired common pace. Each file describes a plan only. "
        "Checking an export compares it to the current sources. It cannot validate a participant, a receipt or an approval.", "",
        "```sh",
        "python3 -ISB designs/tools/m7_qualification.py --json",
        "python3 -ISB designs/tools/m7_qualification.py --assignments",
        "python3 -ISB designs/tools/m7_qualification.py --appointments 15 > /tmp/m7-booking.json",
        "python3 -ISB designs/tools/m7_qualification.py --check /tmp/m7-booking.json",
        """python3 -ISB designs/tools/m7_continuity_recall.py H --missed '{"H/life/continuity/1":[1,6,7]}'""",
        "```"]


def live():
    if __package__:
        from . import m7_work
    else:
        import m7_work
    index = m7_work.WorkIndex()
    return build(index.delivery,index.packages)


def unique(entries):
    result = dict(entries)
    require(len(entries)==len(result), "duplicate JSON key")
    return result


def check_saved(source):
    data = json.loads(source, object_pairs_hook=unique)
    require(type(data) is dict, "expected planning export")
    kind = data.get("kind")
    if kind == "appointments":
        expected = appointments(data.get("continuity_hours"))
    elif kind == "assignments":
        expected = assignments()
    elif kind == "qualification":
        expected = live()
    else:
        raise ValueError("unknown planning export")
    # Canonical comparison rejects booleans substituted for counts and fractional IDs.
    require(json.dumps(data,sort_keys=True)==json.dumps(expected,sort_keys=True), "changed or stale planning export")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    choice = parser.add_mutually_exclusive_group()
    choice.add_argument("--json",action="store_true",help="include all five calendars and reader rosters")
    choice.add_argument("--assignments",action="store_true",help="primary and relief allocations in JSON")
    choice.add_argument("--appointments",type=int,choices=PACES,help="one pace, both seals and both recall endpoints")
    choice.add_argument("--check",type=Path,help="recompute and compare a saved planning export")
    args = parser.parse_args()
    try:
        if args.check:
            check_saved(args.check.read_text(encoding="utf-8"))
            print("Matches current planning inputs. No approval or evidence credit.")
            return
        if args.appointments:
            data = appointments(args.appointments)
        elif args.assignments:
            data = assignments()
        else:
            data = live()
            if not args.json:
                print(POLICY, EXCLUSIONS, sep="\n")
                for pace,c in data["cases"].items():
                    print(pace, c["label"], span(c["release_weeks"]), "weeks")
                return
        print(json.dumps(data,ensure_ascii=False,indent=2 if not args.appointments else None))
    except (ValueError, OSError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
