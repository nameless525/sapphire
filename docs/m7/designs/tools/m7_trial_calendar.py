#!/usr/bin/env python3
"""Project both S108 arms from the 8/30/4 delivery schedule.

Ten hours per player is the default. Use --continuity-hours to compare
registered paces for the three 300-hour histories with daily review.
For sensitivity only, --hours 5 10 15 20 varies all players' caps, and
--off S:31 H:10 sets unavailable weeks numbered from 1 in each wave.
Historical comparisons include --five-owner for parent packages,
--review-hours for four readers and --stagger for device reuse.
With --stagger, --solo-interviewer rebooks sessions before enrollment.
No participant records or evidence are read.
"""
import argparse
from collections import Counter
from functools import cache
import json
from pathlib import Path
import sys

if __package__:
    from . import m7, m7_campaign, m7_life, m7_qualification as qualification, m7_staffing
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7
    import m7_campaign
    import m7_life
    import m7_qualification as qualification
    import m7_staffing


ASSUMPTIONS = (
    "Planning only. Five engineering workdays per week from M6 handoff. Seal S after non-H work. "
    "Start H engineering after both signed S108 arms and signed S125 following Exits 63 and 64. "
    "Seal final after L36 and repeat S108 and S125 on the final candidate. "
    "A fresh participant per history. "
    "After a same-lock fix, repeat affected S108 cells plus the sealed sample and repeat S125 in full. "
    "Replacing signed S evidence invalidates bound H results. A changed campaign lock reopens both waves."
)


CONCURRENT = (
    "Reserve independent observer and device capacity per concurrent run. "
    "Each final active second ends one hour before its week closes. Recall starts "
    "at the same UTC offset 7 or 14 days later. Interviews are extra."
)
STAGGER = (
    "Prebooking example only. Ten active hours per player per week maximum. "
    "Each unit serves one tier/OS and stays with a history until play ends. "
    "Reassign in a later week only "
    "after verified archive, reset and installation. Keep interview staff separate from observers. "
    "Sessions are [week, day, start minute, observer], all one-based except minutes "
    "from 00:00 UTC on days 1–5 of each study week. Each lasts one active hour. "
    "Reserve its observer for 15 more minutes, including after the last session. "
    "These capacity totals exclude idle gaps and make no payroll assumptions. "
    "Interview for 15 minutes after each checkpoint. Recall for 30 minutes at the "
    "last session's end time 7 or 14 days later. Allow extra time for interruptions."
)
TURNAROUND_MINUTES = 15
SLOT_MINUTES = 60 + TURNAROUND_MINUTES


def _rebook(slots, interviews, reset_minutes):
    """Exchange sessions within an observer's week before locking any appointments."""
    sessions = {k: v["sessions"] for k, v in slots.items()}
    booked = {t: k for k, row in sessions.items() for t in row}
    minimum_reset = reset_minutes()
    daily_limit = max(max(Counter(t[:2] for t in row).values()) for row in sessions.values())

    def conflicts():
        by_quarter = {}
        for time, session in interviews():
            by_quarter.setdefault(time, []).append(session)
        # Moving one earlier session off a busy day may be necessary before
        # we can move the last session and its recall off that day too.
        overlaps = extra = 0
        targets = set()
        for group in by_quarter.values():
            if len(group) > 1:
                overlaps += len(group) - 1
                for t in group:
                    day = [u for u in sessions[booked[t]] if u[:2] == t[:2]]
                    targets.update(day)
                    extra += len(day)
        return (overlaps, extra), targets

    def fits(key, week, day):
        if key is None:
            return True
        starts = [t for w, d, t, _ in sessions[key] if (w, d) == (week, day)]
        return len(starts) <= daily_limit and all(b - a >= SLOT_MINUTES for a, b in zip(starts, starts[1:]))

    def exchange(a, b):
        for old, new in ((a, b), (b, a)):
            if booked.get(old) is not None:
                row = sessions[booked[old]]
                row[row.index(old)] = new
                row.sort()
        booked[a], booked[b] = booked.get(b), booked[a]

    def improve(score, targets):
        for a in sorted(targets, reverse=True):
            week, _, _, observer = a
            for day in range(1, 6):
                for slot in range(6):
                    b = (week, day, 540 + SLOT_MINUTES*slot + 15*(observer-1), observer)
                    if booked.get(b) == booked[a]:
                        continue
                    exchange(a, b)
                    if (fits(booked[a], week, a[1]) and fits(booked[b], week, day)
                            and reset_minutes() >= minimum_reset):
                        result = conflicts()
                        if result[0] < score:
                            return result
                    exchange(b, a)
        raise ValueError("no single-interviewer booking found for these assignments")

    score, targets = conflicts()
    while score[0]:
        score, targets = improve(score, targets)


def _stagger(stage, assignments, slots, lag, phones, solo_interviewer=False):
    """Construct one fixed ten-hour plan. Each session has an observer and a device."""
    # Spread S's four campaign runs and Town across 30 weeks without crossing
    # observer shift boundaries mid-participant, keeping daily<=2 and peak=30.
    s_campaign = {
        "adventurer": (1, [10]*10),
        "merchant": (1, [8]*10 + [10]*2),
        "founder": (2, [2]*9 + [8]*8 + [9]*2),
        "scholar": (11, [2]*2 + [10]*6 + [9]*4),
        "town": (13, [2]*8 + [9]*2 + [8]*6 + [9]*2),
    }
    spare = [2, 2] + [10]*6 + [9, 6]
    # H has nine, nine and eight parallel 100-hour studies in ten-week
    # blocks. Leave one unit free for each of the paired short studies.
    starts = {"DH/macOS": [11, 21], "DL/macOS": [1, 21], "DH/Linux": [1, 11, 21, 21]}
    short = {
        "native": [(17, [2]), (18, [2])] if phones == 4 else [(31, [2]), (31, [2])],
        "absence": [(11, [2]*3), (14, [2]*3)],
        "wilderness": [(19, [2]*3), (22, [2]*3)],
        "resident": [(25, [2]*3), (28, [2]*3)],
        "upbringing": [(1, [2]*10), (21, [2]*10)],
        "month": [(21, [3]*5), (26, [3]*5)],
        "neighborhood": [(21, [3, 3, 2, 2, 2]), (26, [3, 3, 2, 2, 2])],
        "fantasy": [(21, [2, 2, 2, 3, 3]), (26, [2, 2, 2, 3, 3])],
    }
    types = {}
    for key, row in assignments.items():
        device = types[key] = row["tier"] + "/" + row["os"]
        name = row.get("study", row.get("route"))
        total = row["intervals"][-1]["hour"]
        if name == "continuity":
            start, hours = 1, [10]*30
        elif stage == "S" and total == 100:
            start, hours = s_campaign[name]
        elif stage == "S":
            start = 31 - len(spare)
            hours = []
            left = total
            while left:
                take = min(spare[0], left)
                hours.append(take)
                left -= take
                spare[0] -= take
                if not spare[0]:
                    spare.pop(0)
        elif total == 100:
            start, hours = starts.setdefault(device, [1, 11, 21]).pop(0), [10]*10
        else:
            start, hours = short[name][row["replicate"] - 1]
        if sum(hours) != total:
            raise ValueError("recheck booking against changed assignment " + key)
        slots[key] = dict(play_week_hours=list(enumerate(hours, start)),
                          recall_week=start + len(hours) - 1 + lag)

    def elapsed_minutes(session):
        week, day, minute, _ = session
        return (7*(week-1) + day-1)*1440 + minute

    # Greedy interval coloring per tier/OS. Hold the same unit over every pause.
    busy = {}
    used = Counter()
    order = sorted(slots, key=lambda k: slots[k]["play_week_hours"][0][0])
    for key in order:
        record = slots[key]
        play = record["play_week_hours"]
        pool = busy.setdefault(types[key], [])
        unit = next((i for i, last in enumerate(pool) if last < play[0][0]), len(pool))
        if unit == len(pool):
            pool.append(0)
        pool[unit] = play[-1][0]
        record["device"] = f"{types[key]}/{unit + 1}"
        # Fill up to 28 of 30 starts per observer, cycling days before
        # time of day. Offset observers to reduce simultaneous interviews.
        sessions = record["sessions"] = []
        for week, count in play:
            for _ in range(count):
                observer, slot = divmod(used[week], 28)
                minute = 540 + SLOT_MINUTES*(slot // 5) + 15*observer
                sessions.append((week, slot % 5 + 1, minute, observer + 1))
                used[week] += 1
        sessions.sort()

    def reset_minutes():
        checkout = {}
        margins = []
        for key in order:
            device = slots[key]["device"]
            sessions = slots[key]["sessions"]
            if device in checkout:
                margins.append(elapsed_minutes(sessions[0]) - checkout[device])
            checkout[device] = elapsed_minutes(sessions[-1]) + SLOT_MINUTES
        return min(margins)

    def interviews():
        for key, record in slots.items():
            sessions = record["sessions"]
            for checkpoint in assignments[key]["intervals"]:
                session = sessions[checkpoint["hour"] - 1]
                yield elapsed_minutes(session) + 60, session
            for offset in (60, 75):
                yield elapsed_minutes(sessions[-1]) + lag * 10080 + offset, sessions[-1]

    if solo_interviewer:
        _rebook(slots, interviews, reset_minutes)
    demand = Counter(time for time, _ in interviews())
    return dict(device_counts={k: len(v) for k, v in sorted(busy.items())},
                shortest_reset_hours=reset_minutes() / 60, observers=(max(used.values()) + 27) // 28,
                peak_interviewers=max(demand.values()))


def _delivery():
    if __package__:
        from . import m7_delivery
    else:
        import m7_delivery
    return m7_delivery.build()


@cache
def _delivery_ticks():
    """Read both intervals from a single audited delivery schedule."""
    delivery = _delivery()
    ready = delivery["receipts"]["S"]["receipt_ready_day"]
    after = delivery["intervals"]["H"]["days"]
    jobs = delivery["jobs"]
    if (max(jobs[key]["end"] for key in ("AK20", "LC9")) > ready
            or jobs["L32"]["start"] != ready or jobs["L36"]["end"] != ready + after
            or delivery["days"] != ready + after):
        raise ValueError("recheck S and H seal assumptions")
    return _work_ticks(dict(before_S_days=ready, after_signed_S_days=after))


def engineering(*, five_owner=False):
    """Keep the H work between trials in both the active and historical plans."""
    if not five_owner:
        before, after = _delivery_ticks()
        return dict(before_S_days=before / 2, after_signed_S_days=after / 2)

    # The historical plan prices interfaces on parents and omits the content wait.
    packages, gates, scenarios, _, _ = m7.parse()
    edges, phases, _, _ = m7.graph(packages, gates, scenarios)
    _, jobs = m7_staffing.compare(packages, edges, phases)
    deps = m7.release_barriers(edges, phases)
    end = m7_staffing.verify(jobs, deps, m7_staffing.durations(packages, deps))
    ready = jobs["H.ready"].end
    if (max(jobs[key].end for key in ("AK20", "LC9")) > ready
            or jobs["L36"].end != end or end <= ready):
        raise ValueError("recheck S and H seal assumptions")
    return dict(before_S_days=ready / 2, after_signed_S_days=(end - ready) / 2)


def _book(hours, cap, lag, off):
    """Earliest finish for one isolated slot with a fixed recall delay.

    Pack earlier full weeks greedily. If the final week's recall conflicts,
    keep that last block whole and move it to the first legal pair of weeks.
    No play or contact in intervening weeks after the final interview.
    """
    play = []
    week = 0
    while hours:
        week += 1
        if week in off or (hours <= cap and week + lag in off):
            continue
        block = min(hours, cap)
        play.append((week, block))
        hours -= block
    return play, week + lag


def _require(condition, detail):
    if not condition:
        raise ValueError(f"invalid trial booking: {detail}")


def _compare(record, expected, label):
    for field, value in expected.items():
        _require(type(record.get(field)) is type(value) and record[field] == value,
                 f"{label} {field}")


def _integers(row, count):
    return type(row) in (list, tuple) and len(row) == count and all(type(n) is int for n in row)


def _check_reservation(record, expected, label):
    claim = record.get("observer_reservation")
    _require(type(claim) is dict and claim.keys() == expected.keys(), f"{label} observer reservation")
    _compare(claim, expected, label)


def _verify_sessions(stage, slots, roster, lag, phones, solo):
    """Check absolute minute intervals, independent of the dispatch and exchange rules."""
    observers = 2 if stage == "S" else 4
    horizon = 31 if stage == "H" and phones == 3 else 30
    units, occupied, holds = Counter(), {}, {}
    shifts, interviews = Counter(), Counter()
    for key, assignment in roster.items():
        family = assignment["tier"] + "/" + assignment["os"]
        total = assignment["intervals"][-1]["hour"]
        units[family] += (total + 9) // 10
        record = slots[key]
        sessions, device = record.get("sessions"), record.get("device")
        _require(type(sessions) is list and len(sessions) == total, f"{key} session count")
        _require(type(device) is str and device.rpartition("/")[0] == family, f"{key} device")
        weekly, daily = Counter(), Counter()
        checkpoints = {item["hour"] for item in assignment["intervals"]}
        previous = -75
        for hour, session in enumerate(sessions, 1):
            _require(_integers(session, 4), f"{key} session fields")
            week, day, minute, observer = session
            _require(1 <= week <= horizon and 1 <= day <= 5 and 540 <= minute <= 960
                     and minute % 15 == 0 and 1 <= observer <= observers, f"{key} session time or observer")
            start = ((week-1)*7 + day-1)*1440 + minute
            daily[week, day] += 1
            weekly[week] += 1
            _require(start >= previous + 75 and daily[week, day] <= (2 if stage == "S" else 3),
                     f"{key} session order or daily limit")
            previous = start
            if hour == 1:
                first = start
            # Occupy all five quarters, including the turnaround after play.
            mask = 31 << ((minute - 540) // 15)
            shift = week, day, observer
            _require(not occupied.get(shift, 0) & mask, f"{key} observer overlap")
            occupied[shift] = occupied.get(shift, 0) | mask
            shifts[week, observer] += 1
            if hour in checkpoints:
                interviews[start + 60] += 1
        for offset in (60, 75):
            interviews[previous + 10080*lag + offset] += 1
        _require(weekly == dict(record["play_week_hours"]), f"{key} session weeks")
        # Reserve the unit through every intervening week, including pauses.
        calendar = holds.setdefault(device, [None] * horizon)
        for w in range(sessions[0][0]-1, sessions[-1][0]):
            _require(calendar[w] is None, f"{key} overlapping device reservation")
            calendar[w] = first, previous + 75

    counts = {k: (weeks+horizon-1)//horizon for k, weeks in units.items()}
    _require(set(holds) == {f"{k}/{i+1}" for k, n in counts.items() for i in range(n)},
             f"{stage} device inventory")
    margins = []
    for calendar in holds.values():
        last = None
        for span in calendar:
            if span is not None and span != last:
                if last is not None:
                    margins.append(span[0] - last[1])
                last = span
    peak = max(interviews.values())
    if solo:
        _require(max(Counter(t // 1440 for t in interviews).values()) <= 20
                 and max(Counter(t // 10080 for t in interviews).values()) <= 32,
                 f"{stage} interviewer hours")
    limit = 1 if solo else (2 if stage == "S" else 3)
    _require(max(shifts.values()) <= 28 and peak <= limit,
             f"{stage} observer or interviewer limit")
    return dict(observers=observers, peak_interviewers=peak, device_counts=counts,
                shortest_reset_hours=min(margins)/60), shifts


def _verify_wave(stage, wave, hours, continuity, lag, phones, solo):
    """Reconcile the submitted bookings and charges to the two worksheet templates."""
    campaign, life = m7_campaign.template(stage), m7_life.template(stage)
    roster = {f'{stage}/campaign/{r["route"]}/{r["magic"]}': r for r in campaign["runs"]}
    roster.update({f'{stage}/life/{r["study"]}/{r["replicate"]}': r for r in life["runs"]})
    grid = {(r, m) for r in m7_campaign.ROUTES for m in m7_campaign.MAGIC}
    _require(len(campaign["scripted"]) == 24 and
             {(s["route"], s["magic"]) for s in campaign["scripted"]} == grid, f"{stage} scripts")
    _require(len(roster) == len(campaign["runs"]) + len(life["runs"]) == (14 if stage == "S" else 44),
             f"{stage} history count")
    # Check the denominators independently of the template rows used to charge play
    # and interviews. Losing an intermediate checkpoint leaves the last hour intact.
    pairs = m7_campaign.REHEARSAL if stage == "S" else grid
    expected = {f"{stage}/campaign/{r}/{m}": m7_campaign.HOURS for r, m in pairs}
    for study, duration, *_ in m7_life.STUDIES:
        for rep in range(1, 2 if stage == "S" else 3):
            expected[f"{stage}/life/{study}/{rep}"] = (*range(25, duration, 25), duration)
    _require(roster.keys() == expected.keys(), f"{stage} history assignments")
    for key, checkpoints in expected.items():
        observed = tuple(item["hour"] for item in roster[key]["intervals"])
        _require(_integers(observed, len(checkpoints)) and observed == checkpoints,
                 f"{key} checkpoint hours")
    slots, off = wave.get("slots"), wave.get("off")
    _require(type(slots) is dict and slots.keys() == roster.keys(), f"{stage} assignments")
    _require(type(off) is list and all(type(w) is int and w > 0 for w in off)
             and all(x < y for x, y in zip(off, off[1:])), f"{stage} unavailable weeks")
    blocked = set(off)
    load, recall = Counter(), {}
    checkpoints = 0
    for key, assignment in roster.items():
        row = slots[key]
        _require(type(row) is dict and type(row.get("play_week_hours")) is list, f"{key} weekly plan")
        cap = continuity if assignment.get("study") == "continuity" else hours
        previous = total = 0
        for pair in row["play_week_hours"]:
            _require(_integers(pair, 2), f"{key} weekly fields")
            week, count = pair
            _require(previous < week and week not in blocked and 1 <= count <= cap, f"{key} weekly limit")
            previous = week
            total += count
            load[week] += count
        _require(total == assignment["intervals"][-1]["hour"], f"{key} active hours")
        checkpoints += len(assignment["intervals"])
        recall[key] = previous + lag
        _require(recall[key] not in blocked, f"{key} unavailable recall")
        _compare(row, dict(recall_week=recall[key]), key)
        if phones is None:
            _require("device" not in row and "sessions" not in row, f"{key} unexpected sessions")

    last = max(recall.values())
    active = sum(load.values())
    interviews = (checkpoints + 2*len(roster)) / 4
    review = (22 * len(campaign["runs"]) + 4 * len(campaign["scripted"])
              + 2 * sum(1 + len(r["intervals"]) for r in life["runs"]))
    totals = dict(weeks=last, participants=len(roster), active_hours=active,
                  campaign_weeks=max(w for k, w in recall.items() if "/campaign/" in k),
                  life_weeks=max(w for k, w in recall.items() if "/life/" in k),
                  pacing_slots=[k for k, w in recall.items() if w == last],
                  peak_weekly_observer_hours=max(load.values()), interview_hours_per_side=interviews,
                  review_hours=review, person_hours=active*2 + interviews*2 + review)
    if phones is not None:
        _require(not blocked and hours == continuity == 10, f"{stage} stagger assumptions")
        staffing, shifts = _verify_sessions(stage, slots, roster, lag, phones, solo)
        totals.update(staffing)
        if "observer_reservation" in wave:
            # Each checked session occupied five quarters. Interviews and recalls
            # use separate staff. Unbooked time between sessions stays free.
            weekly = Counter()
            for (week, _), count in shifts.items():
                weekly[week] += 5 * count
            reserved = sum(weekly.values()) / 4
            expected = dict(turnaround_hours=reserved - active, reserved_observer_hours=reserved,
                            person_hours_including_holds=totals["person_hours"] + reserved - active,
                            peak_weekly_observer_hours=max(weekly.values()) / 4,
                            peak_weekly_hours_per_observer=5 * max(shifts.values()) / 4)
            _check_reservation(wave, expected, stage)
        devices = wave.get("device_counts")
        _require(type(devices) is dict and all(type(n) is int for n in devices.values()),
                 f"{stage} device counts")
    else:
        fields = {"observers", "peak_interviewers", "device_counts", "shortest_reset_hours",
                  "observer_reservation"}
        _require(fields.isdisjoint(wave), f"{stage} unexpected staggered staffing")
    _compare(wave, totals, stage)


def _work_ticks(work):
    # Tenths of weeks correspond to half workdays on the engineering calendar.
    # Leave enough precision for both intervals on the projected decimal timeline.
    _require(type(work) is dict, "engineering calendar")
    values = work.get("before_S_days"), work.get("after_signed_S_days")
    _require(all(type(n) in (int, float) and 0 < n < 2**48 and n*2 == int(n*2) for n in values),
             "expected positive engineering intervals in half-day increments")
    return int(2*values[0]), int(2*values[1])


def verify_booking(case):
    """Verify a fresh or saved planning projection without re-running the dispatcher.

    The calendar assumes availability. It supplies no observed play or release evidence.
    Older exports lack explicit controls. Reconcile them with today's engineering
    calendar and recover the resource model from their claimed inventory and peaks.
    """
    _require(type(case) is dict and all(type(case.get(s)) is dict for s in ("S", "H")), "waves")
    hours, continuity = case.get("active_hours_per_week"), case.get("continuity_hours_per_week")
    days = case.get("recall_days")
    _require(all(type(n) is int and 1 <= n <= 40 for n in (hours, continuity)), "active hours")
    _require(type(days) is int and days in (7, 14), "recall delay")
    if "booking_inputs" in case:
        inputs = case["booking_inputs"]
        before, after = _work_ticks(inputs)
        _require("stagger" in inputs, "device model")
        phones, solo = inputs["stagger"], inputs.get("solo_interviewer")
    else:
        before, after = _work_ticks(engineering())
        counts = case["H"].get("device_counts", {})
        _require(type(counts) is dict, "device counts")
        phones = counts.get("ML/Android")
        solo = all(case[s].get("peak_interviewers") == 1 for s in ("S", "H"))
    _require(phones is None or type(phones) is int and phones in (3, 4), "device model")
    _require(type(solo) is bool and (not solo or phones is not None), "interviewer model")
    for stage in ("S", "H"):
        _verify_wave(stage, case[stage], hours, continuity, days//7, phones, solo)
    _verify_timeline(case, before, after)
    if "review_booking" in case:
        _verify_review(case, case["review_booking"])


def _verify_timeline(case, before, after):
    inputs = case.get("booking_inputs", {})
    review = dict(S=0, H=0)
    if "daily_review" in inputs:
        _require(inputs["daily_review"] is True and inputs["stagger"] is None
                 and case["active_hours_per_week"] == qualification.DEFAULT
                 and case["continuity_hours_per_week"] in qualification.PACES
                 and not any(case[s]["off"] for s in "SH") and "review_booking" not in case,
                 "daily review assumptions")
        for s in "SH":
            review[s] = 2 * (qualification.SCRIPT_DAYS[s] + qualification.HUMAN_DAYS[s])
    h_start = before + 10*case["S"]["weeks"] + review["S"]
    final = h_start + after
    _compare(case, dict(S_start_week=before/10, H_work_start_week=h_start/10,
                        final_start_week=final/10, elapsed_weeks=(final+10*case["H"]["weeks"]+review["H"])/10,
                        person_hours=case["S"]["person_hours"] + case["H"]["person_hours"]), "timeline")
    # Earlier staggered exports did not include the reservation breakdown.
    waves = case["S"], case["H"]
    if "observer_turnaround_minutes" in inputs:
        _compare(inputs, {"observer_turnaround_minutes": 15}, "booking inputs")
    elif all("observer_reservation" not in row for row in (case, *waves)):
        return
    _require(all("observer_reservation" in row for row in waves), "missing observer reservation")
    fields = ("turnaround_hours", "reserved_observer_hours", "person_hours_including_holds")
    _check_reservation(case, {k: sum(row["observer_reservation"][k] for row in waves)
                              for k in fields}, "timeline")


def _reservation(active, person_hours):
    turnaround = active * TURNAROUND_MINUTES / 60
    return dict(turnaround_hours=turnaround, reserved_observer_hours=active + turnaround,
                person_hours_including_holds=person_hours + turnaround)


def wave(stage, hours, lag, off=(), continuity_hours=None, *, stagger=None, solo_interviewer=False):
    """Reserve each template row once. No cross-run pooling or partial credit."""
    if stage not in ("S", "H") or type(lag) is not int or lag not in (1, 2):
        raise ValueError("expected S or H and a recall delay of 1 or 2 weeks")
    if continuity_hours is None:
        continuity_hours = hours
    if any(type(n) is not int or not 1 <= n <= 40 for n in (hours, continuity_hours)):
        raise ValueError("model uses 1–40 whole active hours per available week")
    off = tuple(off)
    if any(type(w) is not int or w < 1 for w in off):
        raise ValueError("weeks off must be positive integers")
    unavailable = set(off)
    if type(solo_interviewer) is not bool or (solo_interviewer and stagger is None):
        raise ValueError("one interviewer requires a staggered prebooking")
    if stagger is not None and (type(stagger) is not int or stagger not in (3, 4)
                                or (hours, continuity_hours) != (10, 10) or unavailable):
        raise ValueError("staggering uses a 10-hour cap, no weeks off and 3 or 4 H ML Android units")
    campaign = m7_campaign.template(stage)
    life = m7_life.template(stage)
    slots = {}
    assignments = {}
    for row in campaign["runs"] + life["runs"]:
        if "route" in row:
            key = f'{stage}/campaign/{row["route"]}/{row["magic"]}'
        else:
            key = f'{stage}/life/{row["study"]}/{row["replicate"]}'
        if key in assignments:
            raise ValueError("duplicate assignment " + key)
        assignments[key] = row
        if stagger is not None:
            continue
        cap = continuity_hours if row.get("study") == "continuity" else hours
        play, recall = _book(row["intervals"][-1]["hour"], cap, lag, unavailable)
        slots[key] = dict(play_week_hours=play, recall_week=recall)
    extra = _stagger(stage, assignments, slots, lag, stagger, solo_interviewer) if stagger is not None else {}
    observer = Counter()
    for record in slots.values():
        observer.update(dict(record["play_week_hours"]))

    last = max(r["recall_week"] for r in slots.values())
    campaigns, studies = campaign["runs"], life["runs"]
    checkpoints = sum(len(r["intervals"]) for r in campaigns + studies)
    # m7-campaign.md and m7-life-trials.md production assumptions.
    active = sum(observer.values())
    interviews = checkpoints / 4 + len(slots) / 2
    review = (2 * 11 * len(campaigns) + 4 * len(campaign["scripted"])
              + 2 * sum(len(r["intervals"]) + 1 for r in studies))
    result = dict(weeks=last, off=sorted(unavailable), participants=len(slots),
                  campaign_weeks=max(r["recall_week"] for k, r in slots.items() if "/campaign/" in k),
                  life_weeks=max(r["recall_week"] for k, r in slots.items() if "/life/" in k),
                  pacing_slots=[k for k, r in slots.items() if r["recall_week"] == last],
                  peak_weekly_observer_hours=max(observer.values()),
                  active_hours=active, interview_hours_per_side=interviews,
                  review_hours=review, person_hours=2 * (active + interviews) + review,
                  slots=slots, **extra)
    if stagger is not None:
        shifts = Counter((w, obs) for row in slots.values() for w, _, _, obs in row["sessions"])
        result["observer_reservation"] = dict(
            **_reservation(active, result["person_hours"]),
            peak_weekly_observer_hours=max(observer.values()) * SLOT_MINUTES / 60,
            peak_weekly_hours_per_observer=max(shifts.values()) * SLOT_MINUTES / 60)
    _verify_wave(stage, result, hours, continuity_hours, lag, stagger, solo_interviewer)
    return result


def project(work, hours, lag, off=(), continuity_hours=None, *, stagger=None, solo_interviewer=False):
    """Base sensitivity only. Review labor is priced but review time is excluded."""
    breaks = {"S": set(), "H": set()}
    for stage, week in off:
        if stage not in breaks or type(week) is not int or week < 1:
            raise ValueError("expected stage-local weeks off such as S:31 or H:2")
        breaks[stage].add(week)
    s, h = (wave(stage, hours, lag, breaks[stage], continuity_hours, stagger=stagger,
                 solo_interviewer=solo_interviewer)
            for stage in ("S", "H"))
    before, after = _work_ticks(work)
    inputs = dict(stagger=stagger, solo_interviewer=solo_interviewer,
                  before_S_days=before/2, after_signed_S_days=after/2)
    h_start = before + 10 * s["weeks"]
    case = dict(booking_inputs=inputs, active_hours_per_week=hours,
                continuity_hours_per_week=hours if continuity_hours is None else continuity_hours,
                recall_days=7 * lag, S=s, H=h, S_start_week=before / 10,
                H_work_start_week=h_start / 10, final_start_week=(h_start + after) / 10,
                elapsed_weeks=(h_start + after + 10 * h["weeks"]) / 10,
                person_hours=s["person_hours"] + h["person_hours"])
    if stagger is not None:
        inputs["observer_turnaround_minutes"] = TURNAROUND_MINUTES
        case["observer_reservation"] = _reservation(s["active_hours"] + h["active_hours"],
                                                    case["person_hours"])
    _verify_timeline(case, before, after)
    return case


REVIEW = (
    "The historical review projection adds four reviewers at the stated weekly hours each. "
    "Reserve four hours per scripted comparison before enrollment. Independent human review starts "
    "only after all recalls and joint packet admission. Keep both reviewers "
    "on each whole history. Use transfers only with qualified staff, language "
    "coverage and independence. Work may span weeks. Add actual controls, "
    "queues, adjudication, repeats and signatures separately."
)


def _review_pairs(stage, wave, cap):
    """Minimize whole review weeks, then transfers between two independent pairs."""
    campaign = m7_campaign.template(stage)
    costs = {f'{stage}/campaign/{r["route"]}/{r["magic"]}': 11 for r in campaign["runs"]}
    costs.update({f'{stage}/life/{r["study"]}/{r["replicate"]}': len(r["intervals"]) + 1
                  for r in m7_life.template(stage)["runs"]})
    total = sum(costs.values())
    scripts = len(campaign["scripted"])
    if costs.keys() != wave["slots"].keys() or 2*total + 4*scripts != wave["review_hours"]:
        raise ValueError("review assignment differs from booked wave")

    # For each reachable first-pair load, retain the fewest transfers. The
    # other pair receives exactly the complement. Neither shares a decision.
    base = sum(v for k, v in costs.items() if "/campaign/" in k)
    moves = {base: ()}
    for key, cost in costs.items():
        delta = -cost if "/campaign/" in key else cost
        for load, prior in tuple(moves.items()):
            new = load + delta
            if new not in moves or len(prior) + 1 < len(moves[new]):
                moves[new] = prior + (key,)

    def weeks(hours):
        return (hours + cap - 1) // cap

    def rank(load):
        peak = max(load, total - load)
        return weeks(peak), len(moves[load]), peak

    best = min(moves, key=rank)
    return dict(script_weeks=weeks(4*((scripts + 3)//4)),
                arm_hours_each=[base, total-base], arm_weeks=rank(base)[0],
                balanced_hours_each=[best, total-best], balanced_weeks=rank(best)[0],
                transfer=moves[best])


def _verify_review(case, plan):
    """Replay the stated transfers and both timelines without dispatching reviewers."""
    _require(type(plan) is dict, "review booking")
    cap = plan.get("hours_per_reviewer_week")
    _require(type(cap) is int and 1 <= cap <= 40, "weekly review capacity")
    # Four people each review six of the 24 scripts before play. Each human
    # history then occupies both members of one pair for the full review.
    script_weeks = (24 + cap - 1) // cap
    for stage in ("S", "H"):
        wave, row = case[stage], plan.get(stage)
        _require(type(row) is dict, f"{stage} review")
        moves = row.get("transfer")
        _require(type(moves) in (tuple, list) and
                 all(type(k) is str and k in wave["slots"] for k in moves)
                 and len(set(moves)) == len(moves), f"{stage} review transfers")
        arm, balanced = [0, 0], [0, 0]
        for key, slot in wave["slots"].items():
            life = "/life/" in key
            hours = sum(n for _, n in slot["play_week_hours"])
            cost = (hours + 24) // 25 + 1 if life else 11
            arm[life] += cost
            balanced[life != (key in moves)] += cost
        _require(2 * sum(arm) + 4 * 24 == wave["review_hours"], f"{stage} review hours")
        # Both fixed rosters attain the two-pair lower bound at every supported
        # cap. A self-consistent copy of the slower arm split is not balanced.
        minimum = (sum(arm) + 2 * cap - 1) // (2 * cap)
        _require(max(balanced) <= minimum * cap, f"{stage} balanced review duration")
        for mode, loads in (("arm", arm), ("balanced", balanced)):
            field = mode + "_hours_each"
            _require(_integers(row.get(field), 2) and row[field] == loads, f"{stage} {field}")
            _compare(row, {mode + "_weeks": (max(loads) + cap - 1) // cap,
                           "script_weeks": script_weeks}, f"{stage} review")

    # Walk forward from the S seal, including both script reservations. Use
    # half-day ticks so that each boundary includes the preceding phase once.
    start = round(case["S_start_week"] * 10) + 10 * script_weeks
    engineering_ticks = round(case["final_start_week"] * 10) - round(case["H_work_start_week"] * 10)
    _compare(plan, {"S_play_start_week": start / 10}, "review")
    for mode in ("arm", "balanced"):
        work = start + 10 * (case["S"]["weeks"] + plan["S"][mode + "_weeks"])
        play = work + engineering_ticks + 10 * script_weeks
        end = play + 10 * (case["H"]["weeks"] + plan["H"][mode + "_weeks"])
        _compare(plan, {mode + "_H_work_start_week": work / 10,
                        mode + "_H_play_start_week": play / 10,
                        mode + "_elapsed_weeks": end / 10}, "review")


def review_booking(case, cap):
    """Historical four-reader comparison. Active review uses m7_qualification.path."""
    if type(cap) is not int or not 1 <= cap <= 40:
        raise ValueError("use 1–40 whole review hours per reviewer per week")
    verify_booking(case)
    _require("daily_review" not in case.get("booking_inputs", {}), "review already included")
    plan = {s: _review_pairs(s, case[s], cap) for s in ("S", "H")}
    plan["hours_per_reviewer_week"] = cap
    plan["S_play_start_week"] = case["S_start_week"] + plan["S"]["script_weeks"]
    for mode in ("arm", "balanced"):
        extra = plan["S"]["script_weeks"] + plan["S"][mode + "_weeks"]
        plan[mode + "_H_work_start_week"] = case["H_work_start_week"] + extra
        extra += plan["H"]["script_weeks"]
        plan[mode + "_H_play_start_week"] = case["final_start_week"] + extra
        plan[mode + "_elapsed_weeks"] = case["elapsed_weeks"] + extra + plan["H"][mode + "_weeks"]
    _verify_review(case, plan)
    return plan


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--five-owner", action="store_true",
                        help="compare the historical five-owner parent-package schedule")
    parser.add_argument("--hours", nargs="+", type=int, help="all-player cap, default 10. Other caps are sensitivity only")
    parser.add_argument("--continuity-hours", type=int,
                        help=f"registered comparisons {', '.join(map(str, qualification.PACES))}. Other caps are sensitivity only")
    parser.add_argument("--off", nargs="+", default=[], metavar="STAGE:WEEK")
    parser.add_argument("--review-hours", type=int, metavar="N",
                        help="historical comparison with four qualified staff at N hours each per week")
    parser.add_argument("--json", action="store_true", help="include each slot's active hours by week")
    parser.add_argument("--stagger", type=int, nargs="?", const=4, choices=(3, 4),
                        help="fixed 10h example with 3 or 4 H ML Android phones, no weeks off")
    parser.add_argument("--solo-interviewer", action="store_true",
                        help="with --stagger, allow up to three sessions per player per day for one interviewer")
    args = parser.parse_args(argv)
    model = ("Historical five-owner parent schedule, with content production separate."
             if args.five_owner else "8/30/4 delivery schedule including the modeled content handoff.")
    assumptions = model + " " + ASSUMPTIONS
    if args.review_hours is not None:
        assumptions += " " + REVIEW
    if args.solo_interviewer:
        assumptions += (" Confirm one interviewer's availability and language coverage before enrollment. "
                        "Prebook the new times with participants for up to two sessions per day in S and three in H.")
    caps = args.hours or [qualification.DEFAULT]
    pace = args.continuity_hours if args.continuity_hours is not None else qualification.DEFAULT
    registered = (caps == [qualification.DEFAULT] and pace in qualification.PACES
                  and not (args.off or args.stagger or args.five_owner) and args.review_hours is None)
    plan = None
    try:
        if registered:
            delivery = _delivery()
            plan = qualification.path(delivery, pace)
            before, after = qualification.offsets(delivery)
            work = dict(before_S_days=before, after_signed_S_days=after)
            plan["readers"] = {
                s: dict(script_readers=qualification.SCRIPT_READERS[s], script_days=qualification.SCRIPT_DAYS[s],
                        human_readers=2 * qualification.PAIRS[s], human_days=qualification.HUMAN_DAYS[s])
                for s in "SH"}
            assumptions += " " + qualification.POLICY + " " + qualification.EXCLUSIONS
        else:
            work = engineering(five_owner=args.five_owner)
            assumptions += (" Sensitivity only. See m7_qualification.py for current release dates and reader assignments. "
                            "Base elapsed weeks exclude locks, controls, recruitment, breaks, review, signatures, "
                            "retries and uncovered production, device and soak waits. ")
            assumptions += STAGGER if args.stagger else CONCURRENT
        off = [(item.partition(":")[0], int(item.partition(":")[2])) for item in args.off]
        cases = [project(work, hours, lag, off, args.continuity_hours, stagger=args.stagger,
                         solo_interviewer=args.solo_interviewer)
                 for hours in caps for lag in (1, 2)]
        if plan:
            # Keep the base projection API for research. Active exports use
            # the signed S boundary and the shifted H seal from qualification.
            milestones = plan["milestone_weeks"]
            for i, case in enumerate(cases):
                case["booking_inputs"]["daily_review"] = True
                case.update(S_start_week=milestones["S.SEAL"][i],
                            H_work_start_week=milestones["H.START"][i],
                            final_start_week=milestones["H.SEAL"][i],
                            elapsed_weeks=plan["release_weeks"][i])
                verify_booking(case)
        elif args.review_hours is not None:
            for case in cases:
                case["review_booking"] = review_booking(case, args.review_hours)
    except ValueError as error:
        parser.error(str(error))
    if args.json:
        print(json.dumps(dict(assumptions=assumptions, engineering=work, cases=cases, qualification=plan), indent=2))
        return
    print(assumptions)
    print(f"Engineering days before S / after signed S  {work['before_S_days']:g} / "
          f"{work['after_signed_S_days']:g}")
    if plan:
        label = "conditional" if plan["conditional"] else "default"
        print(f"Qualification with daily review at {pace} h/week for Continuity ({label})  "
              f"{qualification.span(plan['release_weeks'])} weeks")
        for stage, row in plan["readers"].items():
            print(f"  {stage}  {row['script_readers']} script readers for {row['script_days']} "
                  f"workday{'s' if row['script_days'] != 1 else ''}, "
                  f"{row['human_readers']} human readers for {row['human_days']} workdays")
    else:
        print("Base comparison excludes review time")
    print("h/wk  continuity  recall(d)  S(wk)  H(wk)  elapsed(wk)  peak active observer h/wk S/H")
    for case in cases:
        s, h = case["S"], case["H"]
        print(f"{case['active_hours_per_week']:4}  {case['continuity_hours_per_week']:10}  "
              f"{case['recall_days']:9}  {s['weeks']:5}  {h['weeks']:5}  {case['elapsed_weeks']:11.1f}  "
              f"{s['peak_weekly_observer_hours']:5}/{h['peak_weekly_observer_hours']}")
        if args.stagger:
            for stage, r in (("S", s), ("H", h)):
                reserved = r["observer_reservation"]
                print(f"  {stage}  devices {sum(r['device_counts'].values())}, "
                      f"shortest reset window {r['shortest_reset_hours']:g} h, "
                      f"observers {r['observers']}, peak interviewers {r['peak_interviewers']}")
                print(f"     Peak reserved observer hours/week {reserved['peak_weekly_observer_hours']:g} "
                      f"across staff, {reserved['peak_weekly_hours_per_observer']:g} per observer")
        if "review_booking" in case:
            review = case["review_booking"]
            print(f"  Including review at {args.review_hours} h/week each, "
                  f"{review['arm_elapsed_weeks']:.1f} weeks by arm, "
                  f"{review['balanced_elapsed_weeks']:.1f} weeks balanced")
    print(f"Human trials and review across both waves  {cases[0]['person_hours']:,.1f} person-hours")
    if args.stagger:
        reserved = cases[0]["observer_reservation"]
        print(f"Reserved observer time  {reserved['reserved_observer_hours']:,.2f} hours "
              f"including {reserved['turnaround_hours']:,.2f} hours of turnaround")
        print(f"Human trials and review including observer holds  "
              f"{reserved['person_hours_including_holds']:,.2f} person-hours")


if __name__ == "__main__":
    main()
