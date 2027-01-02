#!/usr/bin/env python3
"""What-if calendars from live M7 inputs. Integer half-days throughout."""
import argparse
from collections import defaultdict
from graphlib import TopologicalSorter
from heapq import heapify, heappop, heappush
from itertools import combinations
import json
from pathlib import Path
import random
import sys

if __package__:
    from . import m7, m7_staffing as staff, m7_work
    from .m7_acceleration_audit import audit
else:
    if __name__ == "__main__" and sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7, m7_staffing as staff, m7_work
    from m7_acceleration_audit import audit

DATA = Path(__file__).resolve().parent / "integration/parallel.tsv"
STAGES = "ABH"
DOMAINS = "12345"
PHASE = {p: n for n, p in enumerate(m7.PHASES)}
HEADER = "id head main side extra tail lead_work side_work extra_work merge_check".split()


# The accepted decision is explicit. Sensitivity runs must not silently
# select a different set of packages as estimates or production lags change.
ACTIVE_SPLITS = """D1 D3 D5 I1 I4 I5 I11
AK1 BI8 ED2 ED7 FM6 GK0 LC8 LC9 M9 O5 SO1 SO2 VX4 WK0 WL2 WL4 WS3
L32 L34 L35 L36""".split()
ACTIVE_PAIRS = (7, 9, 8, 2, 4)
CONTENT_DAYS = 34
LEGACY_PAIRS = (6, 7, 6, 1, 4)
LEGACY_CONTENT_DAYS = 59
FALLBACK_PAIRS = {40: (6, 9, 8, 2, 4), LEGACY_CONTENT_DAYS: LEGACY_PAIRS}


def approved(study):
    absent = set(ACTIVE_SPLITS) - study.candidates.keys()
    if absent or len(set(ACTIVE_SPLITS)) != 28:
        raise ValueError(f"Review active M7 work splits: {sorted(absent)}")
    return {key: study.candidates[key] for key in ACTIVE_SPLITS}


def stage(phase):
    return phase if phase in ("A", "H") else "B"


def load_splits(index, prices, path=DATA):
    rows = path.read_text(encoding="utf-8").splitlines()
    if not rows or rows[0].split("\t") != HEADER:
        raise ValueError("Invalid parallel work register")
    proposals = {}
    for row in rows[1:]:
        fields = row.split("\t")
        key = fields[0]
        if len(fields) != len(HEADER) or key not in index.packages or key in proposals:
            raise ValueError("Invalid or repeated parallel work ID " + key)
        values = [float(x) * 2 for x in fields[1:6]]
        if not all(v.is_integer() and v >= 0 for v in values):
            raise ValueError("Expected nonnegative half-days at " + key)
        parts = tuple(map(int, values))
        head, main, side, extra, tail = parts
        if (sum(parts) != prices[key] or head < 1 or not main >= side >= extra or side == 0
                or tail < max(2, 2 * index.packages[key]["verification_days"])
                or any(not text.strip() or "|" in text for text in fields[6:])
                or any(fields[i] == "-" for i in (6, 7, 9)) or bool(extra) == (fields[8] == "-")):
            raise ValueError("Review parallel work, budget or verification tail at " + key)
        proposals[key] = parts
    return proposals


def tasks(index, priced, splits, charge):
    """Lead duration, helper offset and two nested helper durations."""
    prices = (staff.price_interfaces if priced else staff.durations)(index.packages, index.phase)
    result = {k: (ticks, 0, 0, 0) for k, ticks in prices.items()}
    for k, (head, main, side, extra, tail) in splits.items():
        result[k] = (head + main + tail + charge * (1 + bool(extra)), head, side, extra)
    return result


class Network:
    """Separate the graph only at the two existing release barriers."""

    def __init__(self, index, section, content=0, strict_q=False):
        self.keys = sorted(k for k, p in index.phase.items() if stage(p) == section)
        block = set(self.keys)
        joined = m7.release_barriers(index._edges, index.phase)
        self.before = {k: sorted(joined[k] & block) for k in self.keys}
        if strict_q and section == "B":
            through_q = {k for k in block if PHASE[index.phase[k]] <= PHASE["Q"]}
            for consumer in m7.CAMPAIGN_RECEIPT["consumers"]:
                self.before[consumer] = sorted(set(self.before[consumer]) | through_q)
        self.joins = {k: [(p, v["reserved_half_days"]) for p in v["requires"]]
                      for k, v in m7.FINISH_JOINS.items() if k in block}
        # The production wait starts only when all three S107.Q
        # inputs are ready. LC8 assembly waits for delivery of all signed batches.
        if content and section == "B":
            inputs = sorted(through_q) if strict_q else m7.CAMPAIGN_RECEIPT["requires"]
            self.joins["LC8"] = [(p, content) for p in inputs]
        self.parents = {k: sorted(set(ps) | {p for p, _ in self.joins.get(k, ())})
                        for k, ps in self.before.items()}
        self.order = list(TopologicalSorter(self.parents).static_order())
        self.children = {k: [] for k in self.keys}
        for k, preds in self.parents.items():
            for p in preds:
                self.children[p].append(k)
        self.domain = {k: index.designs[k.split(".")[0]]["path"].split("/")[1][1] for k in self.keys}
        self.rank = {k: PHASE[index.phase[k]] for k in self.keys}

    def lags(self, k, work):
        for p, lag in self.joins.get(k, ()):
            yield p, lag + (work[k][0] if k == "LC8" else 0)

    def timing(self, work):
        """Finish-to-finish lags for D3, ordinary finish-to-start edges elsewhere."""
        finish, tail = {}, dict.fromkeys(self.keys, 0)
        for k in self.order:
            duration = work[k][0]
            t = max((finish[p] for p in self.before[k]), default=0) + duration
            for p, lag in self.lags(k, work):
                t = max(t, finish[p] + lag)
            finish[k] = t
        for k in reversed(self.order):
            for p in self.before[k]:
                tail[p] = max(tail[p], tail[k] + work[k][0])
            for p, lag in self.lags(k, work):
                tail[p] = max(tail[p], tail[k] + lag)
        return finish, tail

    def priority_order(self, score):
        left = {k: len(v) for k, v in self.parents.items()}
        ready = [(score[k], k) for k in self.keys if not left[k]]
        heapify(ready)
        while ready:
            _, k = heappop(ready)
            yield k
            for child in self.children[k]:
                left[child] -= 1
                if not left[child]:
                    heappush(ready, (score[child], child))



def permitted(team):
    return {d: [i for i, slots in enumerate(team, 1) if d in slots] for d in DOMAINS}


def ceiling(n, d):
    return (n + d - 1) // d


def lower_bound(net, work, team, finish, tail):
    """Necessary capacity by qualification and time window, including sparse openings.

    At tick t count all work intervals which could cover t when meeting the
    deadline. Capacity and that count are both upper bounds on useful labor.
    A feasible schedule must supply the entire effort under this envelope.
    """
    by_skill = permitted(team)
    demand = defaultdict(int)
    windows = []
    for k in net.keys:
        length, offset, side, extra = work[k]
        if not length:
            continue
        d = net.domain[k]
        if len(by_skill[d]) < 1 + bool(side) + bool(extra):
            raise ValueError("Not enough qualified slots at " + k)
        demand[d] += length + side + extra
        for start, cost in ((0, length), (offset, side), (offset, extra)):
            if cost:
                windows.append((finish[k] - length + start, tail[k] + length - start - cost))
    low = max(finish.values())
    for size in range(1, len(demand) + 1):
        for subset in combinations(demand, size):
            slots = len(set().union(*(by_skill[d] for d in subset)))
            low = max(low, ceiling(sum(demand[d] for d in subset), slots))
    total = sum(demand.values())

    def possible(limit):
        change = [0] * (limit + 1)
        for a, b in windows:
            change[a] += 1
            change[limit - b] -= 1
        active = usable = 0
        for delta in change[:-1]:
            active += delta
            usable += min(len(team), active)
        return usable >= total

    high = total + low
    while low < high:
        mid = (low + high) // 2
        if possible(mid):
            high = mid
        else:
            low = mid + 1
    return low


def blocked(mask, length):
    """Bit i is set if any occupied tick intersects [i,i+length)."""
    width = 1
    while width < length:
        step = min(width, length - width)
        mask |= mask >> step
        width += step
    return mask


def book(busy, eligible, ready, spec):
    length, head, side, extra = spec
    if not length:
        return 0, ready, ready, 0, 0
    # The lead interval contains both helper intervals, and side contains
    # extra. Matching is exact by counting free slots at each nested width.
    lead = one = two = small = pair = triple = 0
    if len(eligible) < 1 + bool(side) + bool(extra):
        raise ValueError("Too few eligible workers")
    for worker in eligible:
        occupied = busy[worker] >> ready
        lead |= ~blocked(occupied, length)
        if side:
            mask = ~blocked(occupied >> head, side)
            two |= mask & one
            one |= mask
        if extra:
            mask = ~blocked(occupied >> head, extra)
            triple |= mask & pair
            pair |= mask & small
            small |= mask
    valid = lead & (two if side else -1) & (triple if extra else -1)
    first = ready + (valid & -valid).bit_length() - 1

    def reserve(at, n):
        if not n:
            return 0
        span = ((1 << n) - 1) << at
        for worker in eligible:
            if not busy[worker] & span:
                busy[worker] |= span
                return worker
        raise AssertionError("No slot for planned interval")

    return (reserve(first, length), first, first + length,
            reserve(first + head, side), reserve(first + head, extra))


def dispatch(net, work, team, order):
    busy = [0] * (len(team) + 1)
    pool = permitted(team)
    jobs = {}
    for k in order:
        ready = max((jobs[p][2] for p in net.before[k]), default=0)
        for p, lag in net.lags(k, work):
            ready = max(ready, jobs[p][2] + lag - work[k][0])
        jobs[k] = book(busy, pool[net.domain[k]], ready, work[k])
    return jobs



def optimize(net, work, team, finish, tail, floor, slack):
    """Compare deterministic topological list schedules. Earlier phases win ties."""
    def quality(jobs):
        ends = [0] * len(PHASE)
        for k, assignment in jobs.items():
            i = net.rank[k]
            ends[i] = max(ends[i], assignment[2])
        return max(ends), ends

    candidates = []
    # Weight the remaining path, phase and already constrained windows
    # differently. A phase-biased order can backfill spare workers upstream.
    for bias, urgency in ((0, 0), (0, 2), (4, 0), (8, 0), (16, 0), (32, 0),
                          (128, 0), (8, 1), (16, 1), (32, 1), (64, 1), (1, 4)):
        priority = {}
        for k in net.keys:
            path = work[k][0] + tail[k]
            score = bias * net.rank[k] - 4 * path - urgency * (finish[k] - work[k][0])
            priority[k] = (score, -path, -len(net.children[k]))
        jobs = dispatch(net, work, team, net.priority_order(priority))
        quality_now = quality(jobs)
        candidates.append((quality_now, jobs))
        if quality_now[0] == floor and len(net.keys) < 100:
            break
    if len(net.keys) < 100:
        # In a small stage every one of these orders can miss by half a day what a slightly different one fits.
        # The draws are the same each time.
        draw = random.Random(0).random
        for _ in range(500):
            if min(score for score, _ in candidates)[0] == floor:
                break
            jobs = dispatch(net, work, team, net.priority_order(
                {k: (-work[k][0] - tail[k] - 8 * draw(),) for k in net.keys}))
            candidates.append((quality(jobs), jobs))
        return min(candidates, key=lambda pair: pair[0])[1]
    # Virtual due dates change dispatch priority only. Keep the predecessors
    # of early rehearsal builds visible even if far from the longest chain.
    # The last three keep V1 to Q early in the 34-day plan.
    targets = [(0, 0, 0, 0, 0), (47, 36, 26, 14, 5), (60, 48, 34, 17, 7),
               (38, 25, 20, 10, 5), (70, 58, 45, 25, 10), (53, 43, 32, 22, 10),
               (35, 35, 35, 19, 3), (50, 49, 47, 25, 11), (30, 25, 25, 25, 6),
               (39, 35, 29, 17, 2), (49, 48, 46, 27, 9), (52, 47, 46, 40, 0), (51, 46, 41, 40, 22)]
    dues = []
    for weights in targets:
        downstream = {}
        for k in net.keys:
            downstream[k] = max((w * floor // 100 for p, w in zip("FLPQR", weights)
                                 if net.rank[k] <= PHASE[p]), default=0)
        for k in reversed(net.order):
            for p in net.before[k]:
                downstream[p] = max(downstream[p], downstream[k] + work[k][0])
            for p, lag in net.lags(k, work):
                downstream[p] = max(downstream[p], downstream[k] + lag)
        # Half a step of bias is enough to settle near ties for the earlier phase.
        for bias in (0, .5, 3):
            priority = {k: (-downstream[k] - work[k][0] + bias * net.rank[k], -tail[k], net.rank[k])
                        for k in net.keys}
            jobs = dispatch(net, work, team, net.priority_order(priority))
            candidates.append((quality(jobs), jobs))
        dues.append(downstream)
    shortest = min(score[0] for score, _ in candidates)
    if floor < shortest <= floor + 2:
        # Two chains that share people can miss the bound by half a day here too. Nudge the same orders.
        for downstream in dues:
            draw = random.Random(0).random
            for _ in range(60):
                jobs = dispatch(net, work, team, net.priority_order(
                    {k: (-downstream[k] - work[k][0] - 8 * draw(), -tail[k], net.rank[k]) for k in net.keys}))
                candidates.append((quality(jobs), jobs))
        shortest = min(score[0] for score, _ in candidates)

    def rank(pair):
        (elapsed, ends), _ = pair
        due = [max(ends[:PHASE[p] + 1]) for p in "FLPQR"]
        return sum(due), elapsed, due

    return min((pair for pair in candidates if pair[0][0] <= shortest + slack), key=rank)[1]


def roster(size, style="pool", start=None, end=None):
    """Named stages can borrow different people. No staff shared across simultaneous slots."""
    if not 1 <= size <= 128:
        raise ValueError("Expected 1–128 slots")
    if style == "pool":
        return {k: (DOMAINS,) * n for k, n in zip(STAGES, (start or size, size, end or size))}
    if size < 5 or style not in ("dedicated", "paired"):
        raise ValueError("Specialist comparisons need at least five engineers")
    # Allocate one home slot per pillar, then add to the most loaded group.
    # These are approximate demand weights for B1–S in pillar order.
    counts = dict.fromkeys(DOMAINS, 1)
    weights = dict(zip(DOMAINS, (423.5, 888.5, 1174, 327, 303.5)))
    for _ in range(size - 5):
        counts[max(counts, key=lambda d: weights[d] / counts[d])] += 1
    secondary = dict(zip(DOMAINS, "23451" if style == "paired" else [""] * 5))
    middle = tuple(d + secondary[d] for d in DOMAINS for _ in range(counts[d]))
    a_size = start or size
    opening = ("1",) * (a_size - 2) + ("5", "15") if a_size >= 3 else ("15",) * a_size
    return dict(A=opening, B=middle, H=("1",) * (end or size))


class Study:
    def __init__(self, content=0, index=None, strict_q=False):
        if type(content) is not int or content < 0:
            raise ValueError("Expected whole working days of content production")
        self.content = content
        self.strict_q = strict_q
        self.index = index or m7_work.WorkIndex()
        self.net = {s: Network(self.index, s, content * 2, strict_q) for s in STAGES}
        self.candidates = load_splits(self.index, staff.price_interfaces(self.index.packages, self.index.phase))
        self.cache = {}

    def select(self, mode, charge):
        """Remove splits with no local gain, then reverse-delete redundant branches."""
        if mode in ("parent", "priced"):
            return {}
        if mode not in ("all", "focus", "ends"):
            raise ValueError("Unknown model")
        selected = {k: v for k, v in self.candidates.items()
                    if v[2] + v[3] > charge * (1 + bool(v[3]))}
        if mode == "all":
            return selected
        # A single shortest-critical-path set is sufficient. The result is
        # inclusion-minimal for this overhead, not necessarily minimum cost.
        base = tasks(self.index, True, {}, charge)
        work = tasks(self.index, True, selected, charge)
        for s, net in self.net.items():
            goal = max(net.timing(work)[0].values())
            for k in sorted(set(net.keys) & set(selected), key=lambda k: (-selected[k][3], k)):
                spec, work[k] = work[k], base[k]
                if (mode == "ends" and s == "B") or max(net.timing(work)[0].values()) == goal:
                    del selected[k]
                else:
                    work[k] = spec
        return selected

    def solve(self, groups, mode="priced", charge=1, custom=None, slack=0):
        if type(slack) is not int or slack < 0:
            raise ValueError("Expected nonnegative rehearsal slack in half-days")
        if type(charge) is not int or charge < 0:
            raise ValueError("Charge must be nonnegative half-day ticks")
        priced = mode != "parent"
        splits = self.select(mode, charge) if custom is None else custom
        work = tasks(self.index, priced, splits, charge)
        jobs, intervals, critical = {}, {}, {}
        offset = 0
        official = None
        if not self.strict_q and not self.content and not splits and all(groups[s] == (DOMAINS,) * 5 for s in STAGES):
            official = staff.compare(self.index.packages, self.index._edges, self.index.phase, priced=priced)[1]
        for s, net in self.net.items():
            team = groups[s]
            key = (s, team, tuple(work[k] for k in net.keys), official is not None, slack)
            if key not in self.cache:
                finish, tail = net.timing(work)
                cp = max(finish.values())
                bound = lower_bound(net, work, team, finish, tail)
                if official is not None:
                    local = {k: (official[k].owner or 0, official[k].start - offset,
                                 official[k].end - offset, 0, 0) for k in net.keys}
                else:
                    local = optimize(net, work, team, finish, tail, bound, slack)
                duration = max(t[2] for t in local.values())
                if duration < bound:
                    raise ValueError("Schedule beats its lower bound")
                ties = sorted((k for k in net.keys if finish[k] + tail[k] == cp),
                              key=lambda k: (finish[k], k))
                self.cache[key] = local, duration, bound, cp, ties
            local, duration, bound, cp, ties = self.cache[key]
            critical[s] = ties
            intervals[s] = dict(days=duration / 2, floor=bound / 2, path=cp / 2, slots=len(team))
            for k, (lead, a, b, side, extra) in local.items():
                jobs[k] = (lead, a + offset, b + offset, side, extra)
            offset += duration
        audit(self.index, jobs, splits, groups, charge, priced=priced)
        signed = max(jobs[k][2] for k in m7.CAMPAIGN_RECEIPT["requires"])
        if self.strict_q:
            signed = max(jobs[k][2] for k, p in self.index.phase.items() if PHASE[p] <= PHASE["Q"])
            if min(jobs[k][1] for k in m7.CAMPAIGN_RECEIPT["consumers"]) < signed:
                raise ValueError("Strict Q hold violated")
        delivery = signed + self.content * 2
        if delivery > jobs["LC8"][1]:
            raise ValueError("LC8 would start before content delivery")
        projections = {k: staff.Assignment(v[1], v[2], v[0] or None) for k, v in jobs.items()}
        dates = staff.phase_receipts(projections, self.index.phase)
        total = sum(n + side + extra for n, _, side, extra in work.values()) / 2
        assigned = sum(row["days"] * row["slots"] for row in intervals.values())
        return dict(mode=mode, roster=groups, days=offset / 2, effort=total, slot_days=assigned,
                    rehearsal_slack_days=slack / 2, content_days=self.content, production_ready=delivery / 2,
                    require_full_q=self.strict_q, production_start=signed / 2,
                    path=sum(r["path"] for r in intervals.values()), critical=critical,
                    floor=sum(r["floor"] for r in intervals.values()), intervals=intervals, receipts=dates,
                    tick_unit="half working day", charge=charge, splits=splits, jobs=jobs,
                    job_columns=["lead", "start", "end", "side", "extra"],
                    split_columns=["head", "main", "side", "extra", "tail"])



def paired(counts):
    """Two adjacent qualifications per slot in B1–S. Six physics, one tools,
    and one dual-qualified slot in A. Four physics slots in H.
    """
    if len(counts) != 5 or any(type(i) is not int or i < 0 for i in counts):
        raise ValueError("Expected five counts for 12,23,34,45,51")
    groups = roster(sum(counts), "paired", 8, 4)
    groups["B"] = tuple(pair for pair, n in zip(("12", "23", "34", "45", "51"), counts)
                        for _ in range(n))
    return groups


def search(study, slots, mode="focus", charge=1, slack=0):
    """Local roster search, one person transferred between skill pairs per move."""
    initial = roster(slots, "paired", 8, 4)["B"]
    current = tuple(initial.count(pair) for pair in ("12", "23", "34", "45", "51"))
    visited = {}

    def visit(counts):
        if counts in visited:
            return
        try:
            row = study.solve(paired(counts), mode, charge, slack=slack)
        except ValueError as error:
            if str(error).startswith("Not enough qualified slots"):
                return
            raise
        dates = [row["receipts"][k]["receipt_ready_day"] for k in "FLPQR"]
        visited[counts] = (row["days"], sum(dates), dates)

    visit(current)
    for _ in range(4):
        for i, n in enumerate(current):
            if n <= 1:
                continue
            for j in range(5):
                new = list(current)
                new[i] -= 1
                new[j] += 1
                visit(tuple(new))
        if not visited:
            raise ValueError("No qualified roster in this neighborhood")
        best = min(visited, key=visited.get)
        if best == current:
            break
        current = best
    return current, len(visited)



def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--model", choices=("parent", "priced", "ends", "focus", "all", "pilot"),
                        default="pilot", help="pilot keeps the active plan's 28 splits even during stress tests")
    parser.add_argument("--team", choices=("pool", "dedicated", "paired", "pilot", "search"), default="pilot",
                        help="pilot selects 8/30/4. Other teams use --staff or --counts")
    parser.add_argument("--counts", type=int, nargs=5, metavar=("12", "23", "34", "45", "51"),
                        help="Override middle pair counts in the pilot")
    parser.add_argument("--staff", type=int, help="Pool size or B1–S headcount for specialists or local search")
    parser.add_argument("--content-days", type=int, default=CONTENT_DAYS, help="Working days from campaign gate to signed inputs")
    parser.add_argument("--strict-q", action="store_true", help="Also wait for all work through Q before all LC streams")
    parser.add_argument("--charge", type=int, default=1, help="Extra lead half-days for each helper")
    parser.add_argument("--slack", type=int, default=0, help="Half-days to trade for earlier receipts")
    parser.add_argument("--json", action="store_true", help="Include all assignments and exact qualifications")
    args = parser.parse_args(argv)
    if args.team == "pilot" and args.staff is not None or args.team != "pilot" and args.counts:
        parser.error("Use --counts with the pilot and --staff with other teams")
    if not 0 <= args.content_days <= 2000 or not 0 <= args.charge <= 100:
        parser.error("Content must be 0–2000 days and coordination 0–100 half-days per helper")
    try:
        n = sum(ACTIVE_PAIRS) if args.staff is None else args.staff
        study = Study(args.content_days, strict_q=args.strict_q)
        if args.team == "search":
            if args.model == "pilot":
                parser.error("Select a search model such as --model focus")
            counts, tried = search(study, n, args.model, args.charge, args.slack)
            team = paired(counts)
        elif args.team == "pilot":
            team = paired(args.counts or ACTIVE_PAIRS)
        else:
            team = roster(n) if args.team == "pool" else roster(n, args.team, 8, 4)
        fixed = approved(study) if args.model == "pilot" else None
        result = study.solve(team, args.model, args.charge, fixed, args.slack)
    except ValueError as error:
        parser.error(str(error))
    if args.team == "search":
        result.update(pair_counts=counts, rosters_checked=tried)
    if args.json:
        print(json.dumps(result, indent=2, sort_keys=True))
        return
    print("Scenario only. All times in working days from M6. Human qualification and external waits excluded.")
    print("A / B1–S / H slots", *(len(team[s]) for s in STAGES))
    if args.team == "search":
        print("Counts for 12 23 34 45 51", counts, "rosters checked", tried)
    print("Packages split", len(result["splits"]), "engineering effort", result["effort"],
          "reserved slot-days", result["slot_days"])
    print("Campaign inputs", result["production_start"], "signed content earliest", result["production_ready"])
    print("Precedence path", result["path"], "capacity-aware floor", result["floor"],
          "scheduled", result["days"], "weeks", result["days"] / 5)
    for s in STAGES:
        print("B1–S" if s == "B" else s, result["intervals"][s])
        print("Zero float, ties included", *result["critical"][s])
    for p in "FLPS":
        print(staff.REHEARSALS[p], result["receipts"][p]["receipt_ready_day"])


if __name__ == "__main__":
    main()
