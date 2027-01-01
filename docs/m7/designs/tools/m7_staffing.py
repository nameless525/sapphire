#!/usr/bin/env python3
"""Construct and verify a five-owner M7 schedule. Run with --json for every assignment.

Assignment times use integer half-days from the external M6 handoff. Receipt estimates
use working days from that same origin. Each package occupies one interchangeable
owner without interruption. By default all interface effort stays with the parent.
Use --price-interfaces to test a positive half-day allocation within each budget.
"""
import argparse
from collections import Counter
from dataclasses import asdict, dataclass
from functools import lru_cache
from graphlib import TopologicalSorter
from heapq import heapify, heappop, heappush
import json
import math
from itertools import accumulate, combinations
from pathlib import Path
from statistics import median
import sys
from typing import Optional

if __package__:
    from . import m7
else:
    if __name__ == "__main__" and sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7


OWNERS = 5
REHEARSALS = {"F": "V1", "L": "V2", "P": "V3", "S": "V4"}
MODEL = {
    "time_unit": "half-day",
    "origin": "External M6 handoff completed, D0 included",
    "before_H": m7.BEFORE_H,
    "occupancy": "One uninterrupted owner per package, start inclusive, end exclusive",
    "handoffs": "Zero duration for interfaces and release barriers, all work charged to parents",
    "integration": "D3 can start privately. " + m7.finish_join_text("D3"),
    "campaign": "Require S107.Q from LC0, ED7 and GK0 before any LC1–LC17 start.",
    "exclusions": "External preflight wait, calendar constraints, equipment waits and unbudgeted sign-off time",
    "fifo": "FIFO uses plan order for ties.",
    "priority": "largest direct successor effort, then longest remaining path, then ascending ID",
    "tail": "longest path after the current job, then ascending ID",
    "packing": "Peel serial endpoints. Bound the remaining window by indivisible blocks and total work, "
               "including idle owner slots forced by limited starts in its first tick.",
    "median": "The median rule ranks ready packages by phase and longest remaining path. R and S share "
              "one rank. R paths get the median package duration across B1 through S as a bonus.",
    "receipt": "The receipt rule ranks by phase. Before R, prefer the longest remaining path. "
               "Restrict that path to the phase if effort exceeds five times its longest internal path. "
               "Otherwise, through V1 truncate the path at F and, just before a rehearsal phase, "
               "also add the longest internal path to the score. "
               "R and S share one rank. Add a common bonus to each R job's full remaining path "
               "and the job's own duration to each S job's full remaining path. "
               "Try every R bonus from zero through the largest S score in "
               "half-day ticks. Break ties by remaining path (still truncated where applicable), then ID. "
               "Keep the best order for each finish time that improves R over all shorter finishes. "
               "Try each adjacent R/S priority swap independently on those orders. "
               "Then rank the selected receipt calendar by start and owner. Swap the first "
               "R/S priority with each later R/S priority independently and replay dispatch.",
    "windows": "Starting with the receipt order, try fitting the last 15 starts plus ties in Q, then "
               "in R and S together, at their receipt floors. Try owners in numerical order, scheduling "
               "by earliest propagated deadline, then longest duration and ID. Limit each search to "
               "10,000 partial assignments. Replay dispatch after each fit and keep both calendars as candidates. "
               "If no rule reaches the interval floor, rank the Q replay by start and owner. Try each pairwise "
               "swap within the 30 starts before the first owner gap and within the last 30 starts. "
               "Keep the best replay reaching the floor.",
    "selection": "Choose the shortest interval, breaking ties by earliest cumulative receipts in phase "
                 "order, then by rule order (FIFO, priority, tail, median, receipt, opening, windows, packed, swaps), unchanged priority "
                 "order, smallest bonus and earliest swapped position.",
    "rehearsal": "Before H, try earlier rehearsals by refilling slots in the phase and its successor with ready "
                 "jobs of equal duration, earliest deadline first. Preserve all other receipt deadlines.",
    "receipt_bounds": "Receipt floors assume release by the selected finish. Start at the A lower bound. "
                      "Count prefix paths and five-owner capacity, including later work that must start "
                      "early enough to meet H.ready and idle slots forced by short or scarce terminal jobs. "
                      "Only a floor matched by an assignment proves a minimum.",
    "phase_receipts": "The optimized schedule shows elapsed working days. Integration covers each phase's "
                      "own packages. Optimistic readiness includes all preceding phases with zero extra wait. "
                      "Actual receipts and rehearsals require passing evidence in order.",
}

PRICED_MODEL = {
    **MODEL,
    "occupancy": "One uninterrupted owner for each interface and residual package. Owners may differ.",
    "handoffs": "Only the two release barriers have zero duration. No extra switching costs.",
    "prices": "Sensitivity only. Deduct 3 ticks for R3.mobile, 4 for I20.capture and 1 for every "
              "other interface from the respective parents. Each residual must retain at least 1 tick.",
    "fifo": "FIFO breaks ties by plan order followed by interface register order.",
    "extra_rules": "After the standard rules, dispatch A backward by longest path from the source through "
                   "each job, then longest duration and ascending ID. "
                   "In B1–S trace the first idle gap back through late prerequisites and prioritize "
                   "them together. Dispatch S backward from the interval floor and pack the independent "
                   "R jobs into the remaining owner slots.",
    "split_bound": "For all positive integer splits, reserve one tick per piece and the full parent "
                   "budget whenever all pieces are included. Also bound all work before H together, "
                   "including forced idle slots in A. A path through early interfaces can limit how "
                   "much work moves into A without delaying it. Receipt floors use fixed prices.",
}


@dataclass(frozen=True)
class Assignment:
    start: int
    end: int
    owner: Optional[int]


def durations(packages, nodes):
    ticks = dict.fromkeys(nodes, 0)
    for key, row in packages.items():
        days = row.get("baseline_days") if isinstance(row, dict) else None
        # Receipt days must round-trip through a binary64 half-day count.
        if (key not in ticks or type(days) not in (int, float)
                or not 0 < days < 2 ** 52 or 2 * days != int(2 * days)):
            raise ValueError(f"{key} needs a positive whole number of half-days")
        ticks[key] = int(2 * days)
    return ticks


def price_interfaces(packages, nodes):
    """Reallocate effort without changing any parent budget or dependency."""
    ticks = durations(packages, nodes)
    for key in m7.PARTS:
        parent = key.split(".")[0]
        if key not in ticks or parent not in packages:
            raise ValueError(f"Missing interface or parent for {key}")
        ticks[key] = {"R3.mobile": 3, "I20.capture": 4}.get(key, 1)
        ticks[parent] -= ticks[key]
        if ticks[parent] < 1:
            raise ValueError(f"{parent} needs a positive residual after funding {key}")
    return ticks


def positive_split_bound(deps, ticks, *, following=()):
    """Bound an interval and any additional work strictly after its barrier."""
    # Each family consists of a residual package and its interfaces. Every
    # member needs at least one tick. Work above those minima can be shifted
    # outside this interval only if some other member is outside it.
    families = {}
    for key in ticks:
        if ticks[key]:
            families.setdefault(key.split(".")[0], set()).add(key)
    following = set(following) - deps.keys()
    included = deps.keys() | following
    minima = {}
    transfers = {}
    work = later_work = 0
    for group in families.values():
        inside = group & included
        for k in inside:
            minima[k] = ticks[k] if len(group) == 1 else 1
        budget = sum(ticks[k] for k in group) if group == inside else len(inside)
        work += budget
        if following:
            later = group & following
            later_work += budget if later == group else len(later)
            if later and group == inside and len(group - later) == 1:
                early, = group - later
                transfers[early] = budget - len(later)
    bound = lower_bound(deps, minima, minimum_work=work)
    if transfers:
        # Put every transferable tick on each family's sole early job.
        # Shortening this path by a tick shifts at least one tick of work
        # past the barrier. Delaying the barrier costs OWNERS slots and
        # can save at most one required later slot per tick of delay.
        path = max(_path_costs(deps, set(deps), {**minima, **transfers}).values())
        first = positive_split_bound(deps, ticks)
        later_work += max(0, path - first)
        bound = max(bound, first + (later_work + OWNERS - 1) // OWNERS)
    return bound


def successors(deps):
    children = {key: set() for key in deps}
    for key, parents in deps.items():
        for parent in parents:
            children[parent].add(key)
    return children


def _path_costs(links, keys, ticks):
    """Longest costs in an induced DAG. Scheduling does not need path witnesses."""
    children = {k: [] for k in keys}
    costs = {k: ticks[k] for k in keys}
    counts = {}
    ready = []
    for k in keys:
        count = 0
        for parent in links[k]:
            if parent in keys:
                count += 1
                children[parent].append(k)
        if count:
            counts[k] = count
        else:
            ready.append(k)
    for k in ready:
        for child in children[k]:
            cost = costs[k] + ticks[child]
            if cost > costs[child]:
                costs[child] = cost
            counts[child] -= 1
            if not counts[child]:
                ready.append(child)
    if len(ready) != len(keys):
        TopologicalSorter({k: set(links[k]) & keys for k in keys}).prepare()
    return costs


def lower_bound(deps, ticks, *, minimum_work=0, children=None):
    """Combine path and packing bounds with capacity through any later barrier."""
    keys = set(deps)
    path = max(_path_costs(deps, keys, ticks).values())
    # A unique source precedes every other task in a DAG. The reverse holds for
    # a unique sink. Peel both serial chains, including zero-time handoffs.
    if children is None:
        children = successors(deps)
    serial = 0
    for links, rev in ((deps, children), (children, deps)):
        deg = {}
        zero = []
        for k in keys:
            d = sum(1 for v in links[k] if v in keys)
            deg[k] = d
            if not d:
                zero.append(k)
        while len(zero) == 1:
            end = zero.pop()
            serial += ticks[end]
            keys.remove(end)
            for nxt in rev[end]:
                if nxt in keys:
                    deg[nxt] -= 1
                    if not deg[nxt]:
                        zero.append(nxt)
    active = {k for k in keys if ticks[k]}
    work = [ticks[k] for k in active]
    # Only jobs without a positive internal prerequisite can start in the
    # first tick. Ignoring indirect prerequisites via handoffs is optimistic.
    # Work beyond this interval cannot fill its serial or first-tick gaps.
    starts = sum(active.isdisjoint(deps[k]) for k in active)
    idle = max(0, OWNERS - starts) if active else 0
    demand = max(sum(work), minimum_work - serial) + idle
    # Every indivisible package contains floor(duration / b) disjoint b-tick
    # blocks on a single owner. At least one owner receives ceil(blocks / 5).
    packing = (demand + OWNERS - 1) // OWNERS
    if work:
        freq = tuple(Counter(work).items())
        max_w = max(t for t, _ in freq)
        for size in range(2, max_w + 1):
            blocks = sum(c * (t // size) for t, c in freq if t >= size)
            cand = size * ((blocks + OWNERS - 1) // OWNERS)
            if cand > packing:
                packing = cand
    return max(path, serial + packing)


def _priorities(children, ticks, tails, *, tail=False, receipt_phase=None):
    if receipt_phase is not None:
        # Keep long S chains moving alongside R before the hard H barrier.
        bonus = median(ticks[k] for k in children if ticks[k])
        priority = {}
        for k in children:
            if ticks[k]:
                p = receipt_phase[k]
                rank = m7.PHASES.index("R" if p == "S" else p)
                priority[k] = (rank, -tails[k] - (bonus if p == "R" else 0))
        return priority
    if tail:
        return {k: (ticks[k] - tails[k],) for k in children}
    return {k: (-sum(ticks[x] for x in children[k]), -tails[k]) for k in children}


def dispatch(deps, ticks, start, plan_order, *, tail=False, receipt_phase=None, priority=None):
    """Rank only ready packages. A receipt preference never adds a dependency."""
    children = successors(deps)
    if plan_order is None and priority is None:
        tails = _path_costs(children, set(deps), ticks)
        priority = _priorities(children, ticks, tails, tail=tail, receipt_phase=receipt_phase)
    return _dispatcher(deps, ticks, start, children=children)(priority, plan_order)


def _dispatcher(deps, ticks, start, *, prefix=None, backward=False, score_phase=None, children=None):
    """Prepare a fixed release graph once. Each priority trial gets private queues."""
    if children is None:
        children = successors(deps)
    prefix = prefix or {}
    finished = {k for k, job in prefix.items() if job.end <= start}
    busy = sorted((job.end, job.owner, k) for k, job in prefix.items() if job.end > start)
    occupied = {owner for _, owner, _ in busy}
    available = [i for i in range(1, OWNERS + 1) if i not in occupied]
    counts = {k: len(set(parents) - finished) for k, parents in deps.items() if k not in prefix}
    initial = [k for k, count in counts.items() if not count]
    # Priority swaps usually lose. Keep their exact receipt scores in ticks,
    # then replay only winners to materialize the full owner assignments.
    fixed = {}
    if score_phase is not None:
        for k, job in prefix.items():
            if job.owner is not None:
                p = score_phase[k]
                fixed[p] = max(fixed.get(p, 0), job.end)

    # A merge constrains finishes, not private starts. In forward time we
    # need start[target] >= end[input] + reserve - duration[target].
    # Reflection turns this into start[input] >= start[target] + reserve.
    lags = []
    for target, join in m7.FINISH_JOINS.items():
        if target in deps:
            reserve = join["reserved_half_days"]
            for key in join["requires"]:
                lags.append((target, key, reserve) if backward else
                            (key, target, ticks[key] + reserve - ticks[target]))

    def run(priority, plan_order, constraints, floors=(), score_only=False):
        waiting, ready = counts.copy(), initial.copy()
        free, running = available.copy(), busy.copy()
        pending, schedule = [], None if score_only else prefix.copy()
        finishes = fixed.copy() if score_only else None
        assigned = len(prefix)
        alarms, triggers = [], {}
        for source, child, lag in constraints:
            if child in prefix:
                raise ValueError(f"Frozen assignment for {child} violates a finish join")
            if not waiting[child]:
                ready.remove(child)
            waiting[child] += 1
            if source in prefix:
                heappush(alarms, (max(start, prefix[source].start + lag), child))
            else:
                triggers.setdefault(source, []).append((child, lag))
        for child, floor in floors:
            if child in prefix:
                raise ValueError(f"Frozen assignment for {child} violates a finish join")
            if not waiting[child]:
                ready.remove(child)
            waiting[child] += 1
            heappush(alarms, (floor, child))

        def release(keys):
            for child in keys:
                waiting[child] -= 1
                if not waiting[child]:
                    ready.append(child)

        now = start
        while ready or running or pending or alarms:
            # Close simultaneous completions and zero-time handoffs before
            # choosing jobs. No heap order depends on child set iteration.
            while running and running[0][0] == now:
                _, owner, key = heappop(running)
                heappush(free, owner)
                release(children[key])
            while alarms and alarms[0][0] == now:
                release((heappop(alarms)[1],))
            while ready:
                key = ready.pop()
                assigned += 1
                if not ticks[key]:
                    if not score_only:
                        schedule[key] = Assignment(now, now, None)
                    release(children[key])
                else:
                    rank = (now, plan_order[key]) if plan_order is not None else priority[key]
                    heappush(pending, (rank, key))
            while free and pending:
                _, key = heappop(pending)
                owner = heappop(free)
                end = now + ticks[key]
                if score_only:
                    p = score_phase[key]
                    if end > finishes.get(p, 0):
                        finishes[p] = end
                else:
                    schedule[key] = Assignment(now, end, owner)
                heappush(running, (end, owner, key))
                for child, lag in triggers.get(key, ()):
                    heappush(alarms, (now + lag, child))
                if alarms and alarms[0][0] == now:
                    break  # Reconsider the newly released job in this same tick.
            if running:
                now = running[0][0]
            if alarms and (not running or alarms[0][0] < now):
                now = alarms[0][0]
        if assigned != len(deps):
            TopologicalSorter(deps).prepare()  # Preserve the cycle diagnostic.
            raise ValueError("Incomplete scheduling frontier")
        if score_only:
            return now, tuple(accumulate((finishes[p] for p in m7.PHASES if p in finishes), max))
        return schedule

    def assign(priority, plan_order=None, *, score_only=False):
        if score_only and score_phase is None:
            raise ValueError("Scoring requires package phases")
        if score_only and not lags and counts:
            return run(priority, plan_order, (), score_only=True)
        # Keep valid private starts even when they precede an input's start.
        # Retry only violated pairs. For negative forward lags with an unfixed
        # source, enforce a monotonic earliest-start floor rather than clamping
        # lag to zero (which would over-constrain the target to wait for source).
        constraints = set()
        floors = {}
        while True:
            jobs = run(priority, plan_order, constraints, tuple(floors.items()))
            changed = False
            for a, b, lag in lags:
                needed = jobs[a].start + lag
                if jobs[b].start < needed:
                    if a in prefix or lag >= 0:
                        item = (a, b, lag)
                        if item not in constraints:
                            constraints.add(item)
                            changed = True
                    else:
                        floor = max(start, needed)
                        if floor > floors.get(b, start):
                            floors[b] = floor
                            changed = True
            if not changed:
                return schedule_score(jobs, score_phase) if score_only else jobs

    return assign


def _receipt_scorer(deps, ticks, phase, first, cut):
    """Compile the remaining middle-interval jobs once for priority trials.

    Owner numbers break assignment ties, but cannot affect finish times.
    Use integer queues to compare receipts, then run the normal dispatcher
    on winning priorities to recover the complete, verified assignments.
    """
    if m7.FINISH_JOINS.keys() & deps.keys():
        # The live finish reservation belongs to A. If a join moves into
        # the middle, keep its timer and private-start retries in every trial.
        prefix = {k: job for k, job in first.items() if job.start < cut}
        assign = _dispatcher(deps, ticks, cut, prefix=prefix, score_phase=phase)

        def score_joins(order, swaps=(), *, cutoff=None):
            pos = {k: i for i, k in enumerate(order)}
            if not swaps:
                return assign(pos, score_only=True)
            return {(a, b): assign({**pos, a: pos[b], b: pos[a]}, score_only=True) for a, b in swaps}

        return score_joins

    keys = [k for k, job in first.items() if job.owner and job.end > cut]
    index = {k: i for i, k in enumerate(keys)}
    duration = [ticks[k] for k in keys]
    children = [[] for k in keys]
    waiting = []
    for i, k in enumerate(keys):
        # Collapse handoff chains to their positive-duration producers.
        parents = set()
        seen = set()
        stack = list(deps[k])
        while stack:
            v = stack.pop()
            if first[v].end > cut and v not in seen:
                seen.add(v)
                if ticks[v]:
                    parents.add(index[v])
                else:
                    stack.extend(deps[v])
        waiting.append(len(parents))
        for v in parents:
            children[v].append(i)

    phases = {phase[k] for k, job in first.items() if job.owner}
    ranks = {p: i for i, p in enumerate(p for p in m7.PHASES if p in phases)}
    lane = [ranks[phase[k]] for k in keys]
    finishes = [0] * len(ranks)
    for k, job in first.items():
        if job.owner and job.end <= cut:
            p = ranks[phase[k]]
            finishes[p] = max(finishes[p], job.end)
    running = sorted((first[k].end, i) for i, k in enumerate(keys) if first[k].start < cut)
    pending = tuple(i for i, k in enumerate(keys) if not waiting[i] and first[k].start >= cut)
    children_t = tuple(tuple(c) for c in children)
    duration_t = tuple(duration)
    lane_t = tuple(lane)
    # Longest remaining path from each key (including its own duration) and exact
    # remaining work at `cut` for mathematically exact branch-and-bound pruning.
    tail = list(duration)
    indeg_r = [len(c) for c in children]
    rev_parents = [[] for _ in keys]
    for u, ch_u in enumerate(children):
        for v in ch_u:
            rev_parents[v].append(u)
    q_tail = [i for i, d in enumerate(indeg_r) if not d]
    for u in q_tail:
        tu = tail[u]
        for p in rev_parents[u]:
            cand = duration[p] + tu
            if cand > tail[p]:
                tail[p] = cand
            indeg_r[p] -= 1
            if not indeg_r[p]:
                q_tail.append(p)
    tail_t = tuple(tail)
    work_at_cut = sum(end - cut for end, _ in running) + sum(
        duration[i] for i, k in enumerate(keys) if first[k].start >= cut
    )

    def evaluate(order, swaps=(), *, cutoff=None):
        # Adjacent exchanges cannot alter earlier decisions. For wider
        # swaps an intervening job might run while the first is blocked.
        # Replay those from the original cut, including opening swaps.
        _heappop = heappop
        _heappush = heappush
        _len = len
        _owners = OWNERS
        dur = duration_t
        ch = children_t
        ln = lane_t
        tl = tail_t
        job_at = [index[k] for k in order if k in index]
        priority = [0] * _len(keys)
        for pos, i in enumerate(job_at):
            priority[i] = pos
        ready = [priority[i] for i in pending]
        heapify(ready)
        trials, wider, scores = {}, [], {}
        for a, b in swaps:
            i, j = index[a], index[b]
            if priority[j] == priority[i] + 1:
                trials.setdefault(i, []).append(j)
            else:
                wider.append((i, j))

        has_cutoff = cutoff is not None
        max_idle = (_owners * (cutoff - cut) - work_at_cut) if has_cutoff else 0
        fail_score = (cutoff + 1, ()) if has_cutoff else None

        def run_plain(now, busy, counts, ends, queue, idle=0):
            while True:
                while queue and _len(busy) < _owners:
                    i = job_at[_heappop(queue)]
                    if has_cutoff and now + tl[i] > cutoff:
                        return fail_score
                    _heappush(busy, (now + dur[i], i))
                if not busy:
                    best_e = 0
                    out = []
                    for e in ends:
                        if e > best_e:
                            best_e = e
                        out.append(best_e)
                    return now, tuple(out)
                nxt = busy[0][0]
                if has_cutoff:
                    n_busy = _len(busy)
                    if n_busy < _owners:
                        idle += (_owners - n_busy) * (nxt - now)
                        if idle > max_idle:
                            return fail_score
                now = nxt
                while busy and busy[0][0] == now:
                    _, i = _heappop(busy)
                    ends[ln[i]] = now
                    for child in ch[i]:
                        c = counts[child] - 1
                        counts[child] = c
                        if not c:
                            _heappush(queue, priority[child])

        def run_branch(now, busy, counts, ends, queue):
            idle = 0
            while True:
                while queue and _len(busy) < _owners:
                    slot = _heappop(queue)
                    i = job_at[slot]
                    if i in trials:
                        for j in trials[i]:
                            other = priority[j]
                            changed = queue.copy()
                            # If both are ready their priority slots stay
                            # in the heap. Only their identities change.
                            _heappush(changed, slot if other in queue else other)
                            priority[i], priority[j] = other, slot
                            job_at[slot], job_at[other] = j, i
                            scores[keys[i], keys[j]] = run_plain(
                                now, busy.copy(), counts.copy(), ends.copy(), changed, idle)
                            priority[i], priority[j] = slot, other
                            job_at[slot], job_at[other] = i, j
                    _heappush(busy, (now + dur[i], i))
                if not busy:
                    best_e = 0
                    out = []
                    for e in ends:
                        if e > best_e:
                            best_e = e
                        out.append(best_e)
                    return now, tuple(out)
                nxt = busy[0][0]
                if has_cutoff:
                    n_busy = _len(busy)
                    if n_busy < _owners:
                        idle += (_owners - n_busy) * (nxt - now)
                now = nxt
                while busy and busy[0][0] == now:
                    _, i = _heappop(busy)
                    ends[ln[i]] = now
                    for child in ch[i]:
                        c = counts[child] - 1
                        counts[child] = c
                        if not c:
                            _heappush(queue, priority[child])

        for i, j in wider:
            left, right = priority[i], priority[j]
            priority[i], priority[j] = right, left
            job_at[left], job_at[right] = j, i
            changed = [priority[k] for k in pending]
            heapify(changed)
            scores[keys[i], keys[j]] = run_plain(cut, running.copy(), waiting.copy(), finishes.copy(), changed)
            priority[i], priority[j] = left, right
            job_at[left], job_at[right] = i, j
        if not trials and swaps:
            return scores
        if trials:
            result = run_branch(cut, running.copy(), waiting.copy(), finishes.copy(), ready)
        else:
            result = run_plain(cut, running.copy(), waiting.copy(), finishes.copy(), ready)
        return scores if swaps else result

    def trace_starts(order):
        """Fast integer replay returning (starts, ends) dicts for keys at/after cut."""
        _heappop = heappop
        _heappush = heappush
        _len = len
        _owners = OWNERS
        dur = duration_t
        ch = children_t
        job_at = [index[k] for k in order if k in index]
        priority = [0] * _len(keys)
        for pos, i in enumerate(job_at):
            priority[i] = pos
        ready = [priority[i] for i in pending]
        heapify(ready)
        busy = running.copy()
        counts = waiting.copy()
        now = cut
        starts_i = [0] * _len(keys)
        ends_i = [0] * _len(keys)
        for end_t, i in busy:
            ends_i[i] = end_t
        while True:
            while ready and _len(busy) < _owners:
                i = job_at[_heappop(ready)]
                starts_i[i] = now
                end_t = now + dur[i]
                ends_i[i] = end_t
                _heappush(busy, (end_t, i))
            if not busy:
                return starts_i, ends_i
            now = busy[0][0]
            while busy and busy[0][0] == now:
                _, i = _heappop(busy)
                for child in ch[i]:
                    c = counts[child] - 1
                    counts[child] = c
                    if not c:
                        _heappush(ready, priority[child])

    evaluate.index = index
    evaluate.trace_starts = trace_starts
    return evaluate


def receipt_schedule(deps, ticks, start, phase, *, refine=True, children=None):
    """Search B1–S priorities without changing package readiness or barrier edges."""
    if children is None:
        children = successors(deps)
    full = _path_costs(children, set(deps), ticks)
    # Protect the first rehearsal from a much longer expansion path.
    # Capacity-limited phases still break local-path ties by the full path.
    first_rehearsal = next(iter(REHEARSALS))
    through_first = set(m7.PHASES[:m7.PHASES.index(first_rehearsal) + 1])
    early = {k for k in deps if phase.get(k) in through_first}
    rehearsal = _path_costs(children, early, ticks) if any(phase[k] == first_rehearsal for k in early) else {}
    ranks = {}
    for p, following in zip(m7.PHASES[1:-1], m7.PHASES[2:]):
        keys = {k for k in deps if phase.get(k) == p}
        internal = _path_costs(children, keys, ticks)
        effort = sum(ticks[k] for k in keys)
        work_limited = effort > OWNERS * max(internal.values(), default=0)
        rank = m7.PHASES.index("R" if p == "S" else p)
        for k in keys:
            if not ticks[k]:
                continue
            if p in ("R", "S"):
                # Favor long S jobs that need an early uninterrupted slot.
                # The bonus sweep below shifts R as a group, preserving path order.
                score = full[k] + (ticks[k] if p == "S" else 0)
            elif work_limited:
                score = internal[k]
            else:
                # The rehearsal must wait for the preceding receipt even
                # if the rehearsal's own jobs are ready.
                score = rehearsal.get(k, full[k])
                if following in REHEARSALS:
                    score += internal[k]
            tie = full[k] if work_limited else rehearsal.get(k, full[k])
            ranks[k] = (rank, -score, -tie)

    # Once every ready R outranks every ready S, larger bonuses cannot
    # change any decision. Equal scores keep the first (smallest) bonus.
    limit = max((-row[1] for k, row in ranks.items() if phase[k] == "S"), default=0)
    refine = refine and {"R", "S"} <= {phase[k] for k in ranks}

    def priorities(bonus):
        return {k: (rank, score - (bonus if phase[k] == "R" else 0), tie)
                for k, (rank, score, tie) in ranks.items()}

    # Only R and S priorities can change. Until the first assignment in
    # either phase, every decision is identical. Reconsider the whole tie
    # at that instant, and carry forward work still occupying an owner.
    first = dispatch(deps, ticks, start, None, priority=priorities(0))
    cut = min((first[k].start for k in ranks if phase[k] in ("R", "S")), default=start)
    prefix = {k: job for k, job in first.items() if job.start < cut}
    assign = _dispatcher(deps, ticks, cut, prefix=prefix, score_phase=phase)

    evaluate = _receipt_scorer(deps, ticks, phase, first, cut)
    fixed = sorted((k for k in ranks if phase[k] not in ("R", "S") and first[k].end > cut),
                   key=lambda k: (ranks[k], k))
    variable = [k for k in ranks if phase[k] in ("R", "S")]

    def order_for(bonus):
        def key(k):
            _, score, tie = ranks[k]
            return score - (bonus if phase[k] == "R" else 0), tie, k
        return fixed + sorted(variable, key=key)

    best = None
    by_finish = {}
    # Only a change in the relative order of an R and an S can
    # affect dispatch. On a score tie the secondary path and ID decide
    # whether the first changed order is at equality or one tick later.
    changes = {0}
    if limit:
        r_jobs = [k for k in ranks if phase[k] == "R"]
        s_jobs = [k for k in ranks if phase[k] == "S"]
        for r in r_jobs:
            for s in s_jobs:
                threshold = ranks[r][1] - ranks[s][1] + ((ranks[r][2], r) > (ranks[s][2], s))
                if 0 < threshold <= limit:
                    changes.add(threshold)
    ordered_phases = list(phase_receipts(first, phase))
    r_phase_index = ordered_phases.index("R") if "R" in ordered_phases else -2
    for bonus in sorted(changes):
        score = evaluate(order_for(bonus)) if bonus else schedule_score(first, phase)
        if best is None or score < best[0]:
            best = score, bonus
        if refine:
            # Keep one representative per (finish, R) trade-off. A slightly
            # longer schedule can already have the desired R receipt.
            ready = score[1][r_phase_index]
            end = score[0]
            if end not in by_finish or (ready, score) < by_finish[end][:2]:
                by_finish[end] = ready, score, bonus

    frontier = []
    earliest = math.inf
    for end in sorted(by_finish):
        ready, _, bonus = by_finish[end]
        if ready < earliest:
            frontier.append(bonus)
            earliest = ready
    score, bonus = best
    best = score, assign(priorities(bonus)) if bonus else first, bonus
    has_fast_trace = hasattr(evaluate, "trace_starts")
    if has_fast_trace:
        ev_index = evaluate.index
        # Pre-resolve positive-duration prerequisites per key for fast swap filtering.
        int_deps = {}
        for k in variable:
            ev_k = ev_index.get(k)
            if ev_k is not None:
                in_cut = []
                pre_cut_max = 0
                # Walk deps[k] including 0-tick handoffs? In original code, deps[right]
                # was checked directly against jobs[v].end > when.
                for d in deps[k]:
                    di = ev_index.get(d)
                    if di is not None:
                        in_cut.append(di)
                    elif ticks[d]:
                        e = first[d].end
                        if e > pre_cut_max:
                            pre_cut_max = e
                    else:
                        # 0-tick handoff: check its positive producers via jobs fallback
                        in_cut = None
                        break
                if in_cut is not None:
                    int_deps[k] = (tuple(in_cut), pre_cut_max)
    for bonus in sorted(frontier):
        priority = priorities(bonus)
        order = sorted(priority, key=lambda k: (priority[k], k))
        position = {k: i for i, k in enumerate(order)}
        swaps = []
        if has_fast_trace and len(int_deps) == len(variable):
            starts_i, ends_i = evaluate.trace_starts(order)
            for left, right in zip(order, order[1:]):
                if phase[left] not in ("R", "S") or phase[right] not in ("R", "S"):
                    continue
                li, ri = ev_index[left], ev_index[right]
                when = starts_i[li]
                if starts_i[ri] <= when:
                    continue
                in_cut, pre_cut_max = int_deps[right]
                if pre_cut_max > when or any(ends_i[d] > when for d in in_cut):
                    continue
                if ticks[left] == ticks[right] and phase[left] == phase[right] and children[left] == children[right]:
                    continue
                swaps.append((left, right))
        else:
            jobs = assign(priority) if bonus else first
            for left, right in zip(order, order[1:]):
                if phase[left] not in ("R", "S") or phase[right] not in ("R", "S"):
                    continue
                # Swapping adjacent priorities only affects dispatch if both jobs
                # competed for a slot. Simultaneous starts only change owner IDs.
                when = jobs[left].start
                if jobs[right].start <= when or any(jobs[k].end > when for k in deps[right]):
                    continue
                if ticks[left] == ticks[right] and phase[left] == phase[right] and children[left] == children[right]:
                    continue
                swaps.append((left, right))
        scores = evaluate(order, swaps, cutoff=best[0][0]) if swaps else {}
        for left, right in swaps:
            if scores[left, right] < best[0]:
                trial = {**position, left: position[right], right: position[left]}
                best = scores[left, right], assign(trial), bonus
    return best[1], best[2]


def opening_swaps(deps, ticks, phase, seed):
    """Try alternate R/S starts without moving the already running jobs."""
    ranks = {k: (j.start, j.owner) for k, j in seed.items() if j.owner}
    order = sorted((k for k in ranks if phase[k] in ("R", "S")), key=ranks.get)
    if len(order) < 2:
        return seed
    first = order[0]
    cut = seed[first].start
    prefix = {k: j for k, j in seed.items() if j.start < cut}
    assign = _dispatcher(deps, ticks, cut, prefix=prefix, score_phase=phase)
    best, score = seed, schedule_score(seed, phase)
    swaps = [(first, other) for other in order[1:]]
    scores = _receipt_scorer(deps, ticks, phase, seed, cut)(sorted(ranks, key=ranks.get), swaps, cutoff=score[0])
    for _, other in swaps:
        if scores[first, other] < score:
            trial = {**ranks, first: ranks[other], other: ranks[first]}
            best, score = assign(trial), scores[first, other]
    return best


def _close_gaps(deps, ticks, phase, seed, start, deadline):
    """Try bounded priority exchanges before the first idle slot and at the finish."""
    ranks = {k: (j.start, j.owner) for k, j in seed.items() if j.owner}
    order = sorted(ranks, key=ranks.get)
    free = dict.fromkeys(range(1, OWNERS + 1), start)
    stops = []
    for i, k in enumerate(order):
        job = seed[k]
        if job.start > free[job.owner]:
            stops.append(i)
            break
        free[job.owner] = job.end
    stops.append(len(order))
    best = None
    for stop in stops:
        window = order[max(0, stop - 6 * OWNERS):stop]
        if len(window) < 2:
            continue
        # No earlier start can change. Keep work already in progress at
        # the cut, including the whole tie for its first start.
        score = _receipt_scorer(deps, ticks, phase, seed, seed[window[0]].start)
        swaps = list(combinations(window, 2))
        scores = score(order, swaps, cutoff=deadline)
        for pair in swaps:
            if scores[pair][0] <= deadline and (best is None or scores[pair] < best[0]):
                best = scores[pair], pair
    if best is None:
        return None
    left, right = best[1]
    ranks[left], ranks[right] = ranks[right], ranks[left]
    return dispatch(deps, ticks, start, None, priority=ranks)


def receipt_lower_bounds(edges, phase, ticks, earliest_a, h_deadline, *, children=None):
    """Necessary readiness times for any assignment meeting the H.ready deadline."""
    middle = {k for k, p in phase.items() if p not in ("A", "H")}
    paths = _path_costs(edges, middle, ticks)
    tails = _path_costs(successors(edges) if children is None else children, middle, ticks)
    spare = OWNERS * (h_deadline - earliest_a) - sum(ticks[k] for k in middle)
    prefix = set()
    bounds = {}
    for p in m7.PHASES[1:-1]:
        prefix.update(k for k in middle if phase[k] == p)
        work = sum(ticks[k] for k in prefix)
        path = max((paths[k] for k in prefix), default=0)
        ready = earliest_a + max(path, (work + OWNERS - 1) // OWNERS)
        later = middle - prefix
        # In the last window as long as the shortest positive successor
        # path, only terminal jobs can run. Once the prefix finishes, each
        # later terminal can cover at most its own duration in this window.
        # Find the longest such suffix that fits the total idle budget.
        terminals = [ticks[k] for k in later if ticks[k] and tails[k] == ticks[k]]
        upper = min([h_deadline - ready] + [tails[k] - ticks[k] for k in later
                                            if ticks[k] and tails[k] > ticks[k]])
        low, high = 0, upper
        while spare >= 0 and low < high:
            length = (low + high + 1) // 2
            if OWNERS * length - sum(min(length, t) for t in terminals) > spare:
                high = length - 1
            else:
                low = length
        if low < upper:
            ready = h_deadline - low
        # A job must start by deadline minus its longest remaining path.
        # At any candidate receipt, charge only the already-required part
        # of each later job, counting shared descendants exactly once.
        while True:
            mandatory = sum(min(ticks[k], max(0, ready + tails[k] - h_deadline)) for k in later)
            floor = earliest_a + (work + mandatory + OWNERS - 1) // OWNERS
            if floor <= ready:
                break
            ready = floor
        bounds[p] = ready
    return bounds


def backward_schedule(deps, ticks, priority, deadline=None):
    """Dispatch in reverse, then reflect the owner calendars around the finish."""
    backward = _dispatcher(successors(deps), ticks, 0, backward=True)(priority)
    if deadline is None:
        deadline = max(j.end for j in backward.values())
    jobs = {k: Assignment(deadline - j.end, deadline - j.start, j.owner) for k, j in backward.items()}
    # A reflected zero-time job marks its latest consumer-compatible slot.
    # The forward calendar requires the earliest producer-ready instant.
    _close_handoffs(jobs, deps, ticks, reversed(backward))
    return jobs


def _close_handoffs(jobs, deps, ticks, order):
    """Recompute each instantaneous handoff after its inputs, including chains."""
    for k in order:
        if not ticks[k]:
            ready = max((jobs[v].end for v in deps[k]), default=0)
            jobs[k] = Assignment(ready, ready, None)


def fit_window(deps, ticks, start, phase, seed, deadlines, *, children=None):
    """Try an uninterrupted fit near a receipt. A failed search proves nothing."""
    starts = sorted(j.start for k, j in seed.items() if j.owner and phase[k] in deadlines)
    if not starts:
        return seed
    # Keep the search local, including the entire tie at the cut. Freeze
    # jobs already underway. The final dispatch recomputes all handoffs.
    cut = starts[-min(len(starts), 3 * OWNERS)]
    active = {k for k in seed if ticks[k] and phase[k] in deadlines and seed[k].start >= cut}
    if any(seed[v].start >= cut for k in active for v in deps[k] - active):
        return seed  # An outside job or handoff in this window could move.
    free = [cut] * OWNERS
    for j in seed.values():
        if j.owner and j.start < cut:
            free[j.owner - 1] = max(free[j.owner - 1], j.end)
    end = max(deadlines.values())
    if sum(ticks[k] for k in active) > sum(max(0, end - v) for v in free):
        return seed

    # Positive durations make earliest propagated deadline a topological
    # order. For this order, owners free at the same time are equivalent.
    if children is None:
        children = successors(deps)
    due = {}
    for k in reversed(tuple(TopologicalSorter({k: deps[k] & active for k in active}).static_order())):
        due[k] = min([deadlines[phase[k]]] + [due[v] - ticks[v] for v in children[k] & active])
    order = sorted(active, key=lambda k: (due[k], -ticks[k], k))
    jobs = seed.copy()
    budget = 10_000  # Bound failed trials after repricing or dependency edits.

    def place(i):
        nonlocal budget
        if i == len(order):
            return True
        if budget <= 0:
            return False
        budget -= 1
        k = order[i]
        ready = max((jobs[v].end for v in deps[k]), default=start)
        seen = set()
        for index, now in enumerate(free):
            if now in seen or now < ready or now + ticks[k] > due[k]:
                continue
            seen.add(now)
            free[index] = now + ticks[k]
            jobs[k] = Assignment(now, free[index], index + 1)
            if place(i + 1):
                return True
            free[index] = now
        return False

    if not place(0):
        return seed
    priority = {k: (j.start, j.owner) for k, j in jobs.items() if j.owner}
    return dispatch(deps, ticks, start, None, priority=priority)


def pack_suffix(deps, ticks, start, phase, seed, deadline):
    """Try to close a priced schedule at its capacity floor. Failure proves nothing."""
    # If the seed idles, target the start of the gap for the waiting job.
    # Advancing its last prerequisite alone cannot help if that job is blocked.
    free = dict.fromkeys(range(1, OWNERS + 1), start)
    for key, job in sorted(seed.items(), key=lambda item: (item[1].start, item[0])):
        if job.owner is None:
            continue
        if job.start > free[job.owner] and deps[key]:
            latest = {key: free[job.owner]}
            for k in reversed(tuple(TopologicalSorter(deps).static_order())):
                if k in latest:
                    for parent in deps[k]:
                        needed = latest[k] - ticks[parent]
                        if needed < latest.get(parent, seed[parent].start):
                            latest[parent] = needed
            # Move the blocking jobs together ahead of the first displaced
            # job, so it cannot interrupt the chain when the next link is ready.
            head = min(latest.values())
            rank = {k: (v.start, v.owner) for k, v in seed.items() if v.owner is not None}
            for k in latest.keys() - {key}:
                rank[k] = (head, 0)
            seed = dispatch(deps, ticks, start, None, priority=rank)
            break
        free[job.owner] = job.end

    # Freeze through the last prerequisite of any R job. All R jobs still
    # to start are independent and available by this cut.
    r = {k for k in deps if phase.get(k) == "R"}
    s = {k for k in deps if phase.get(k) == "S"}
    cut = max((seed[v].end for k in r for v in deps[k]), default=start)
    remaining = {k for k in r if seed[k].start >= cut}
    fixed = {k: seed[k] for k in deps.keys() - remaining - s - {"H.ready"}}
    available = tuple(max([cut] + [j.end for j in fixed.values() if j.owner == o]) for o in free)

    # Reverse precedence within S and reflect the resulting owner calendars
    # around the target finish. No owner may overlap the frozen prefix.
    local = {k: deps[k] & s for k in s}
    paths = _path_costs(local, s, ticks)
    priority = {k: (-paths[k], len(local[k])) for k in s}
    suffix = backward_schedule(local, ticks, priority, deadline)
    slots = tuple(min((j.start for j in suffix.values() if j.owner == o), default=deadline) for o in free)
    if any(a > b for a, b in zip(available, slots)):
        return None
    if any(fixed[v].end > suffix[k].start for k in s for v in deps[k] & fixed.keys()):
        return None
    if sum(ticks[k] for k in remaining) > sum(slots) - sum(available):
        return None

    # Respect each R job's earliest S consumer as well as owner availability.
    due = {k: min((suffix[v].start for v in s if k in deps[v]), default=deadline) for k in remaining}
    order = sorted(remaining, key=lambda k: (due[k], -ticks[k], k))
    budget = 100_000

    @lru_cache(maxsize=65536)
    def place(i, cursors):
        nonlocal budget
        if i == len(order):
            return ()
        if budget <= 0:
            return None
        budget -= 1
        k = order[i]
        for owner, now in enumerate(cursors):
            end = now + ticks[k]
            if end <= min(slots[owner], due[k]):
                rest = place(i + 1, cursors[:owner] + (end,) + cursors[owner + 1:])
                if rest is not None:
                    return (Assignment(now, end, owner + 1),) + rest
        return None

    try:
        packed = place(0, available)
    finally:
        place.cache_clear()
    if packed is None:
        return None
    return {**fixed, **dict(zip(order, packed)), **suffix, "H.ready": Assignment(deadline, deadline, None)}


def advance_rehearsals(jobs, deps, ticks, phase, *, children=None):
    """Refill existing equal-length slots without delaying another receipt."""
    if children is None:
        children = successors(deps)
    topo = list(TopologicalSorter(deps).static_order())
    # Transitive positive-duration predecessors across 0-tick handoff chains so
    # an active consumer k in p -> h -> k never reads stale trial[h].end or
    # schedules before active producer p is placed.
    eff_deps = {}
    for k in topo:
        d = set()
        for v in deps[k]:
            if ticks[v]:
                d.add(v)
            else:
                d.update(eff_deps[v])
        eff_deps[k] = tuple(d)
    for previous, current, following in zip(m7.PHASES, m7.PHASES[1:], m7.PHASES[2:-1]):
        if current not in REHEARSALS:
            continue
        active = {k for k in deps if ticks[k] and phase[k] in (current, following)}
        slots = sorted((jobs[k] for k in active), key=lambda j: (j.start, j.owner))
        rows = phase_receipts(jobs, phase)
        until = {p: int(round(2 * row["receipt_ready_day"])) for p, row in rows.items()}
        # A slot ending before the preceding receipt can still advance
        # this rehearsal to the same date as that receipt.
        targets = {max(until[previous], j.end) for j in slots}
        for target in sorted(t for t in targets if t < until[current]):
            until[current] = target
            # Propagate deadlines backward through both active jobs and 0-tick
            # handoff chains. Outside positive-duration consumers keep their
            # reserved starts, so the rest of the schedule still fits.
            latest = {}
            handoff_latest = {}
            for k in reversed(topo):
                if k in active:
                    bound = until[phase[k]]
                    for v in children[k]:
                        if v in active:
                            t = latest[v] - ticks[v]
                        elif not ticks[v]:
                            t = handoff_latest[v]
                        else:
                            t = jobs[v].start
                        if t < bound:
                            bound = t
                    latest[k] = bound
                elif not ticks[k]:
                    bound = math.inf
                    for v in children[k]:
                        if v in active:
                            t = latest[v] - ticks[v]
                        elif not ticks[v]:
                            t = handoff_latest[v]
                        else:
                            t = jobs[v].start
                        if t < bound:
                            bound = t
                    handoff_latest[k] = bound
            pending = active.copy()
            trial = jobs.copy()
            for slot in slots:
                candidates = [k for k in pending if ticks[k] == slot.end - slot.start and slot.end <= latest[k]
                              and all(v not in pending and trial[v].end <= slot.start for v in eff_deps[k])]
                if not candidates:
                    break
                k = min(candidates, key=lambda k: (latest[k], k))
                trial[k] = slot
                pending.remove(k)
            if not pending:
                # A newly earlier handoff must fire as soon as it is ready.
                _close_handoffs(trial, deps, ticks, topo)
                # Preserve all finish-join constraints before committing trial.
                joins_ok = all(
                    trial[k].end - join["reserved_half_days"] >= max(trial[req].end for req in join["requires"])
                    for k, join in m7.FINISH_JOINS.items()
                    if k in trial and all(req in trial for req in join["requires"])
                )
                if joins_ok:
                    jobs = trial
                    break
    return jobs


def verify(schedule, deps, ticks):
    """Check the complete barrier-joined graph independently of dispatch order."""
    if schedule.keys() != deps.keys() or ticks.keys() != deps.keys():
        raise ValueError("Schedule must cover exactly the release graph")
    # Validate endpoints before sorting or comparing them with other jobs.
    for key, job in schedule.items():
        if any(parent not in deps for parent in deps[key]):
            raise ValueError(f"Unknown prerequisite for {key}")
        if (not isinstance(job, Assignment) or type(ticks[key]) is not int or ticks[key] < 0
                or type(job.start) is not int or type(job.end) is not int
                or job.start < 0 or job.end - job.start != ticks[key]):
            raise ValueError(f"Invalid time or duration for {key}")
    # Ordering alone cannot detect a cycle made entirely of zero-time handoffs.
    # Fast Kahn acyclicity check; fall back to TopologicalSorter only on a cycle
    # to preserve the exact CycleError diagnostic.
    indeg = {k: len(parents) for k, parents in deps.items()}
    rev = {k: [] for k in deps}
    for k, parents in deps.items():
        for p in parents:
            rev[p].append(k)
    q = [k for k, d in indeg.items() if not d]
    for k in q:
        for child in rev[k]:
            indeg[child] -= 1
            if not indeg[child]:
                q.append(child)
    if len(q) != len(deps):
        TopologicalSorter(deps).prepare()
    previous_end = dict.fromkeys(range(1, OWNERS + 1), 0)
    for key in sorted(schedule, key=lambda k: schedule[k].start):
        job = schedule[key]
        ready = max((schedule[k].end for k in deps[key]), default=0)
        if job.start < ready:
            raise ValueError(f"{key} started before all prerequisites finished")
        if not ticks[key]:
            if job.owner is not None or job.start != ready:
                raise ValueError(f"Invalid zero-duration handoff for {key}")
        else:
            if type(job.owner) is not int or job.owner not in previous_end:
                raise ValueError(f"Invalid owner for {key}")
            if job.start < previous_end[job.owner]:
                raise ValueError(f"Owner {job.owner} overlaps at {key}")
            previous_end[job.owner] = job.end
    for target, join in m7.FINISH_JOINS.items():
        if target in schedule:
            deadline = schedule[target].end - join["reserved_half_days"]
            for k in join["requires"]:
                if k not in schedule or schedule[k].end > deadline:
                    raise ValueError(f"{target} integration needs {k} finished by half-day {deadline}")
    return max(previous_end.values())


def phase_receipts(schedule, phase):
    """Project a schedule or interval onto ordered, zero-wait checkpoints."""
    finishes = {}
    for key, job in schedule.items():
        if job.owner is not None:
            p = phase[key]
            finishes[p] = max(finishes.get(p, 0), job.end)
    rows = {}
    ready = 0
    for p in m7.PHASES:
        if p in finishes:
            ready = max(ready, finishes[p])
            rows[p] = dict(integration_finish_day=finishes[p] / 2, receipt_ready_day=ready / 2,
                           rehearsal=REHEARSALS.get(p))
    return rows


def verify_receipts(rows, schedule, packages):
    """Independently check each date against the package register and full prefix."""
    if list(rows) != m7.PHASES:
        raise ValueError("Expected one receipt per phase in release order")
    through = set()
    for p in m7.PHASES:
        current = {k for k, package in packages.items() if package["phase"] == p}
        through.update(current)
        row = rows[p]
        if (not current or not current <= schedule.keys() or not isinstance(row, dict)
                or type(row.get("integration_finish_day")) not in (int, float)
                or type(row.get("receipt_ready_day")) not in (int, float)
                or row["integration_finish_day"] != max(schedule[k].end for k in current) / 2
                or row["receipt_ready_day"] != max(schedule[k].end for k in through) / 2
                or "rehearsal" not in row or row["rehearsal"] != REHEARSALS.get(p)):
            raise ValueError(f"Invalid receipt for M7-{p}")


def schedule_score(schedule, phase):
    """All candidates start together. Compare finish then successive receipts in half-days."""
    finish = max(job.end for job in schedule.values())
    rows = phase_receipts(schedule, phase)
    return finish, tuple(int(round(2 * row["receipt_ready_day"])) for row in rows.values())


def compare(packages, edges, phase, *, priced=False):
    if (edges.keys() != phase.keys() or not packages.keys() <= phase.keys()
            or set(phase.values()) != set(m7.PHASES)):
        raise ValueError("Staffing needs every release phase and one phase per graph node")
    for key, row in packages.items():
        if not isinstance(row, dict) or row.get("phase") != phase[key]:
            raise ValueError(f"Invalid package phase for {key}")
    for key in phase.keys() - packages.keys():
        if key not in m7.PARTS or phase[key] != m7.PARTS[key][0]:
            raise ValueError(f"Missing package or invalid interface phase for {key}")
    joined = m7.release_barriers(edges, phase)
    ticks = price_interfaces(packages, joined) if priced else durations(packages, joined)
    register = dict(packages)
    if priced:
        register.update({k: {"phase": row[0]} for k, row in m7.PARTS.items()})
    order = {k: i for i, k in enumerate(register)}
    baseline, optimized = {}, {}
    summary = {}
    fifo_time = best_time = bound = 0
    # All policies see the same graph. Reset priorities only at hard barriers,
    # never between overlapping phases inside the middle interval.
    for label, phases, gate in (("A", {"A"}, "A.receipt"),
                                ("B1-S", set(phase.values()) - {"A", "H"}, "H.ready"),
                                ("H", {"H"}, None)):
        keys = {k for k in phase if phase[k] in phases}
        if gate:
            keys.add(gate)
        local = {k: joined[k] & keys for k in keys}
        # Keep the synthetic gate out of the endpoint packing calculation.
        tasks = keys - {gate}
        interval = {k: local[k] for k in tasks}
        children = successors(local)
        interval_children = {k: children[k] & tasks for k in tasks} if gate else children
        floor = lower_bound(interval, ticks, children=interval_children)
        tails = _path_costs(children, keys, ticks)
        assign = _dispatcher(local, ticks, best_time, children=children)
        fifo = assign(None, order)
        fifo_ticks = max(j.end for j in fifo.values()) - best_time
        candidates = {
            "fifo": fifo,
            "priority": assign(_priorities(children, ticks, tails)),
            "tail": assign(_priorities(children, ticks, tails, tail=True)),
        }
        if len(phases) > 1:
            candidates["median"] = assign(_priorities(children, ticks, tails, receipt_phase=phase))
            candidates["receipt"], bonus = receipt_schedule(local, ticks, best_time, phase, children=children)
            candidates["opening"] = opening_swaps(local, ticks, phase, candidates["receipt"])
            target_window = best_time, best_time + floor
            targets = receipt_lower_bounds(local, phase, ticks, *target_window, children=children)
            q = fit_window(local, ticks, best_time, phase, candidates["receipt"], {"Q": targets["Q"]}, children=children)
            rs = fit_window(local, ticks, best_time, phase, q, {p: targets[p] for p in ("R", "S")}, children=children)
            # Replaying R/S can displace Q. Compare both complete calendars.
            candidates["windows"] = min((q, rs), key=lambda jobs: schedule_score(jobs, phase))
            if priced:
                packed = pack_suffix(local, ticks, best_time, phase, candidates["receipt"], best_time + floor)
                if packed is not None:
                    candidates["packed"] = packed
            if all(jobs[gate].end > best_time + floor for jobs in candidates.values()):
                swapped = _close_gaps(local, ticks, phase, q, best_time, best_time + floor)
                if swapped is not None:
                    candidates["swaps"] = swapped
        elif label == "A":
            paths = _path_costs(local, keys, ticks)
            priority = {k: (-paths[k], -ticks[k]) for k in keys}
            candidates["backward"] = backward_schedule(local, ticks, priority)
            if priced:
                middle = {k for k, p in phase.items() if p not in ("A", "H")}
                prefix_floor = positive_split_bound(interval, ticks, following=middle)
        scores = {name: schedule_score(jobs, phase) for name, jobs in candidates.items()}
        selected = min(scores, key=scores.get)
        best_ticks = scores[selected][0] - best_time
        if best_ticks < floor:
            raise ValueError(f"{label} assignment contradicts its lower bound")
        summary[label] = dict(fifo_days=fifo_ticks / 2, optimized_days=best_ticks / 2,
                              lower_bound_days=floor / 2, policy=selected)
        if selected in ("receipt", "opening", "windows", "packed", "swaps"):
            summary[label]["r_bonus_ticks"] = bonus
        if priced:
            split_floor = positive_split_bound(interval, ticks)
            if split_floor > floor:
                raise ValueError(f"{label} split floor exceeds its fixed-price bound")
            summary[label]["positive_split_lower_bound_days"] = split_floor / 2
        # Hard barriers translate a whole FIFO interval without changing
        # any choice. Keep a separate calendar for independent verification.
        delta = fifo_time - best_time
        if delta:
            fifo = {k: Assignment(j.start + delta, j.end + delta, j.owner) for k, j in fifo.items()}
        fifo_time += fifo_ticks
        best_time += best_ticks
        bound += floor
        baseline.update(fifo)
        optimized.update(candidates[selected])

    optimized = advance_rehearsals(optimized, joined, ticks, phase)
    if verify(baseline, joined, ticks) != fifo_time or verify(optimized, joined, ticks) != best_time:
        raise ValueError("Elapsed time disagrees with assignment end times")
    if not bound <= best_time <= fifo_time:
        raise ValueError("Inconsistent schedule bounds")
    receipts = phase_receipts(optimized, phase)
    verify_receipts(receipts, optimized, register)
    # Another assignment reaching this same release could use a shorter H.
    # Reserve only its proven duration floor when bounding earlier receipts.
    deadline = best_time - int(2 * summary["H"]["lower_bound_days"])
    window = int(2 * summary["A"]["lower_bound_days"]), deadline
    # Both calls use exactly the induced middle graph. A changed A or H
    # duration can shift its endpoints, requiring fresh receipt bounds.
    bounds = targets if window == target_window else receipt_lower_bounds(joined, phase, ticks, *window)
    for p, lower in bounds.items():
        if receipts[p]["receipt_ready_day"] * 2 < lower:
            raise ValueError(f"M7-{p} receipt contradicts its lower bound")
    effort = sum(ticks.values()) / 2
    result = dict(owners=OWNERS, owner_days=effort, intervals=summary,
                  phase_receipts=receipts, receipt_wait_days=0.0,
                  receipt_h_deadline_day=deadline / 2, elapsed_optimum_proven=bound == best_time,
                  receipt_lower_bound_days={p: lower / 2 for p, lower in bounds.items()},
                  fifo_days=fifo_time / 2, optimized_days=best_time / 2,
                  lower_bound_days=bound / 2, optimized_weeks=best_time / 10,
                  saved_days=(fifo_time - best_time) / 2,
                  fifo_idle_owner_days=OWNERS * fifo_time / 2 - effort,
                  optimized_idle_owner_days=OWNERS * best_time / 2 - effort,
                  reduction_percent=round(100 * (fifo_time - best_time) / fifo_time, 2))
    if priced:
        # A and the middle cannot both minimize effort shifted across their
        # shared barrier. Count each complete family once across the prefix.
        prefix_days = max(prefix_floor / 2, sum(summary[p]["positive_split_lower_bound_days"]
                                                 for p in ("A", "B1-S")))
        split_days = prefix_days + summary["H"]["positive_split_lower_bound_days"]
        if split_days > bound / 2:
            raise ValueError("Combined split floor exceeds the fixed-price bound")
        result.update(interface_owner_days=sum(ticks[k] for k in m7.PARTS) / 2,
                      positive_split_prefix_lower_bound_days=prefix_days,
                      positive_split_lower_bound_days=split_days,
                      positive_split_optimum_proven=split_days == best_time / 2)
    return result, optimized


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--json", action="store_true", help="Print summary, phase receipts and optimized assignments")
    parser.add_argument("--price-interfaces", action="store_true",
                        help="Fund each interface from its parent and assign an owner to each piece")
    args = parser.parse_args(argv)
    try:
        packages, gates, scenarios, _, _ = m7.parse()
        edges, phase, _, _ = m7.graph(packages, gates, scenarios)
        summary, schedule = compare(packages, edges, phase, priced=args.price_interfaces)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    model = PRICED_MODEL if args.price_interfaces else MODEL
    if args.json:
        rows = [dict(id=k, phase=phase.get(k), **asdict(schedule[k]))
                for k in sorted(schedule, key=lambda k: (schedule[k].start, k))]
        print(json.dumps(dict(summary=summary, model=model, assignments=rows), indent=2))
        return
    print("M7 after external M6 handoff, with five interchangeable owners and half-day starts.")
    if args.price_interfaces:
        print(model["prices"])
        print(model["occupancy"])
        print(f"{len(m7.PARTS)} interfaces use {summary['interface_owner_days']:.1f} owner-days within the budget.")
    else:
        print("One owner per package, all work booked to parents. No extra device or calendar waits.")
    print(model["integration"])
    print(model["campaign"])
    print(f"{model['fifo']} Priority ranks by {MODEL['priority']}. Tail ranks by {MODEL['tail']}.")
    print(MODEL["median"])
    print(MODEL["receipt"])
    print(MODEL["windows"])
    print(MODEL["selection"])
    if args.price_interfaces:
        print(model["extra_rules"])
    print(model["rehearsal"])
    print(model["packing"])
    print()
    print("Verified both schedules. Elapsed working days for five owners")
    print("Interval     FIFO   Optimized   Lower bound   Rule")
    for label, row in [*summary["intervals"].items(), ("Total", summary)]:
        print(f"{label:<9} {row['fifo_days']:7.1f} {row['optimized_days']:11.1f} {row['lower_bound_days']:13.1f}"
              f"   {row.get('policy', '')}".rstrip())
    print(f"{summary['owner_days']:,.1f} owner-days in {summary['optimized_weeks']:.1f} working weeks. "
          f"Saved {summary['saved_days']:.1f} days ({summary['reduction_percent']:.2f}%) vs FIFO.")
    print(f"Idle capacity falls from {summary['fifo_idle_owner_days']:.1f} to "
          f"{summary['optimized_idle_owner_days']:.1f} owner-days.")
    print("Elapsed optimum proven by matching the lower bound." if summary["elapsed_optimum_proven"]
          else "Elapsed optimum unproven. The assignment is an upper bound.")
    if args.price_interfaces:
        print(model["split_bound"])
        print(f"All positive splits need at least {summary['positive_split_prefix_lower_bound_days']:.1f} "
              "days before H.")
        print(f"Lower bound over all positive splits is {summary['positive_split_lower_bound_days']:.1f} days.")
        print("This split attains the bound." if summary["positive_split_optimum_proven"]
              else "This allocation misses the bound. Run test_m7_positive_split.py to check the alternative allocation.")
    print()
    middle = summary["intervals"]["B1-S"]
    if "r_bonus_ticks" in middle:
        print(f"Selected R priority bonus of {middle['r_bonus_ticks']} half-days.")
    print(MODEL["receipt_bounds"])
    print(f"H.ready deadline for these floors is day {summary['receipt_h_deadline_day']:.1f}.")
    attained = [p for p, floor in summary["receipt_lower_bound_days"].items()
                if summary["phase_receipts"][p]["receipt_ready_day"] == floor]
    print("Middle receipts at their lower bounds · " + ", ".join(attained))
    print(MODEL["phase_receipts"])
    print("Phase   Integration finish   Receipt ready   Rehearsal")
    for p, row in summary["phase_receipts"].items():
        print(f"M7-{p:<3} {row['integration_finish_day']:19.1f} {row['receipt_ready_day']:15.1f}"
              f"   {row['rehearsal'] or ''}".rstrip())


if __name__ == "__main__":
    main()
