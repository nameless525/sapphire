#!/usr/bin/env python3
"""Conditional M7 trials on original ceilings. No hardware admission."""
import argparse
from bisect import bisect_left
from copy import deepcopy
from functools import lru_cache
import json
from pathlib import Path
import sys
from typing import NamedTuple

if __package__:
    from . import m7_grid_transfer as grid
    from . import m7_transfer as m, m7_split_transfer as split, m7_floor as floor
    from . import test_m7_live_assets as a
    from . import test_m7_incident_frontier as i, test_m7_dated_ledger as d
    from . import test_m7_booking_fragments as b, test_m7_rank_service as rank
    from . import test_m7_joint_confirm as joint, test_m7_mesh_residency as mesh
    from . import test_m7_thermal_steps as steps, test_m7_thermal_views as views
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_grid_transfer as grid
    import m7_transfer as m
    import m7_split_transfer as split
    import m7_floor as floor
    import test_m7_live_assets as a
    import test_m7_incident_frontier as i
    import test_m7_dated_ledger as d
    import test_m7_booking_fragments as b
    import test_m7_rank_service as rank
    import test_m7_joint_confirm as joint
    import test_m7_mesh_residency as mesh
    import test_m7_thermal_steps as steps
    import test_m7_thermal_views as views


r, g, w = m.r, m.g, m.w
PRIVATE_SLOT = g.NARROW + 3*m.v.IMAGE + r.TAIL
HANDOFF = 40*1_000_000//30


class Release(NamedTuple):
    name: str
    generation: int
    epoch: int
    last: int
    io: int
    fence: int
    unmap: int
    released: int


def finished():
    """Example complete mapping receipts between final remap and next slot."""
    return tuple(Release(bank.name, bank.generation, 1, HANDOFF-500, HANDOFF-500,
                         HANDOFF-400, HANDOFF-300, HANDOFF-200) for bank in a.BANKS)


def source_credit(receipts, after):
    """Withhold a complete map until even its cache and readahead have gone."""
    if type(receipts) is not tuple or len(receipts) > len(a.BANKS):
        raise ValueError("invalid source receipts")
    live = {(b.name, b.generation): b for b in a.BANKS}
    freed = 0
    for x in receipts:
        if (type(x) is not Release or len(x) != 8 or type(x.name) is not str
                or any(type(v) is not int or not 0 <= v < 2**64 for v in x[1:])
                or x.epoch != 1 or x[:2] not in live or min(x[3:6]) < after
                or not max(x[3:6]) < x.unmap < x.released):
            raise ValueError("invalid mapping generation or retirement")
        bank = live.pop(x[:2])
        if x.released < HANDOFF:
            freed += bank.count*a.KEY + a.ENVELOPE
    return freed


def prefetch(*, frames=120):
    """Fresh keys, then fresh private meshes, then the 16 original groups.

    These dates must already be available before the first group deadline.
    One verified ML probe per job, charging the entire envelope and CPU cell
    generation again for every job. No composed surface or GPU grid here.
    """
    if type(frames) is not int or frames < 120:
        raise BufferError("missing prefetch capacity")
    cap = m.Capacity()
    probes = [(b.keys*a.KEY+a.ENVELOPE+b.cells, b.keys*a.KEY)
              for b in a.BANKS for _ in range(b.probes)]
    # The decoded upload count is separate from physical ring traffic.
    jobs = probes + [(g.SLOT, PRIVATE_SLOT)]*g.SLOTS
    ends = []
    for frame, (source, size) in enumerate(jobs):
        begin = w.ceil_div(frame*1_000_000, 30)
        ready = (cap.setup + w.ceil_div(source*1_000_000, cap.source)
                 + w.ceil_div(size*1_000_000, cap.stage))
        done = begin + 25_000 + cap.submit + cap.fence + cap.remap
        if (max(size, source) > w.GROUP or size > m.STAGE or size % 8
                or (frame < len(probes) and source > 2*g.MIB)
                or ready > 25_000 or done >= (frame+1)*1_000_000//30):
            raise BufferError("unfunded prefetch")
        ends.append(done)
    if len(probes) != 40 or len(jobs) != 120 or sum(m.MANDATORY)+m.STAGE != 6*g.MIB:
        raise ValueError("changed placement")
    packets, cuts, stream, pins = m.stream_fixture()
    m.qualify_stream(packets, cuts, stream, pins)
    return ends[39], ends[-1]


class FreshBatch(NamedTuple):
    frame: int
    first: int       # ordinal in the original 40 + 80 job order
    source: int      # inclusive asset debit, even after narrowing
    copied: int
    texture: int
    ready: tuple     # absolute end of each serial job, including its copy
    submitted: int
    fence: int
    remapped: int


class FreshLease(NamedTuple):
    ordinal: int
    available: int   # all authenticated dependencies
    drained: int     # I/O, worker, source reader and writer joins
    fence: int
    remapped: int
    publish: int     # preserve each original job's logical frame boundary
    epoch: int = 1
    success: bool = True


def fresh_leases(batches):
    """Exact successful fixture on one clock. Production needs independent evidence."""
    return tuple(FreshLease(job.first+i, 0, end, job.fence, job.remapped,
                            (job.first+i+1)*1_000_000//30)
                 for job in batches for i, end in enumerate(job.ready))


def _check_fresh_leases(batches, leases):
    if type(leases) is not tuple or len(leases) != 120:
        raise ValueError("missing fresh leases")
    for job in batches:
        # Only one raw source pair. Each job must release it before the
        # next serial read. All copies share one submission and remap.
        start = w.ceil_div(job.frame*1_000_000, 30)
        for i, end in enumerate(job.ready):
            n = job.first+i
            lease = leases[n]
            if (type(lease) is not FreshLease or len(lease) != len(FreshLease._fields)
                    or any(type(x) is not int or not 0 <= x < 2**64 for x in lease[:-1])
                    or lease.ordinal != n or lease.epoch != 1 or lease.success is not True
                    or lease.publish != (n+1)*1_000_000//30):
                raise ValueError("changed fresh job or publication")
            release_by = end if i+1 < len(job.ready) else job.submitted
            if (lease.available > start or not end <= lease.drained <= release_by
                    or (lease.fence, lease.remapped) != (job.fence, job.remapped)
                    or lease.remapped >= lease.publish):
                raise BufferError("late fresh reader, fence or remap")
            start = end


@lru_cache(maxsize=2)
def _fresh_batches_default(key_only):
    return _fresh_batches_compute(key_only=key_only, capacity=m.Capacity(frames=120),
                                  leases=None, reserved=m.MANDATORY, transfer=None)


def fresh_batches(*, key_only=False, capacity=m.Capacity(frames=120), leases=None,
                  reserved=m.MANDATORY, transfer=None):
    """Pack ordered jobs privately within the original two prefetch phases.

    The conservative control applies both asset and texture limits to the
    entire probe input. Key-only accounting requires independent evidence
    that only the key array is a texture raise. Both pay the full input.
    """
    if (type(key_only) is bool and leases is None and transfer is None
            and reserved == m.MANDATORY and capacity == m.Capacity(frames=120)
            and type(capacity) is m.Capacity):
        return _fresh_batches_default(key_only)
    return _fresh_batches_compute(key_only=key_only, capacity=capacity, leases=leases,
                                  reserved=reserved, transfer=transfer)


def _fresh_batches_compute(*, key_only=False, capacity=m.Capacity(frames=120), leases=None,
                           reserved=m.MANDATORY, transfer=None):
    if (type(key_only) is not bool or type(capacity) is not m.Capacity
            or len(capacity) != len(m.Capacity._fields)
            or any(type(n) is not int or not 0 <= n < 2**64 for n in capacity)
            or not min(capacity.source, capacity.stage, capacity.submit, capacity.fence, capacity.remap)
            or type(reserved) is not tuple or any(type(n) is not int for n in reserved)):
        raise ValueError("invalid fresh schedule")
    if (capacity.frames < 120 or capacity.pending or capacity.submit > 400 or capacity.setup < 1500
            or reserved != m.MANDATORY or sum(reserved)+m.STAGE != 6*g.MIB):
        raise BufferError("fresh dates, worker or ring capacity")
    # Preserve the original 16 groups beginning at 4 s. No outstanding
    # prefetch reader may borrow their decoder, mapping or upload credit.
    packets, cuts, stream, pins = m.stream_fixture() if transfer is None else transfer
    m.qualify_stream(packets, cuts, stream, pins)
    if (packets != m.stream_fixture()[0] or stream.other_leaf_jobs or stream.os_pending
            or stream.stage != m.STAGE or stream.upload != w.GROUP or stream.destination != w.LOGICAL
            or any(max(c.remapped, c.last_reader) >= c.publish for c in cuts)):
        raise BufferError("changed stream roster or undrained lease")
    probes = tuple((b.keys*a.KEY+a.ENVELOPE+b.cells, b.keys*a.KEY)
                   for b in a.BANKS for _ in range(b.probes))
    if len(probes) != 40 or g.SLOTS != 80 or sum(x[1] for x in probes) != 510*a.KEY:
        raise ValueError("changed fresh roster")
    batches = []
    for base, jobs in ((0, probes), (40, ((g.SLOT, PRIVATE_SLOT),)*g.SLOTS)):
        frame, first = base, 0
        while first < len(jobs):
            begin = w.ceil_div(frame*1_000_000, 30)
            ready = []
            source = copied = texture = 0
            for read, size in jobs[first:first+3]:
                raise_bytes = 0 if base else (size if key_only else read)
                if (source+read > w.GROUP or copied+size > m.STAGE
                        or texture+raise_bytes > 2*g.MIB):
                    break
                if size % 256:
                    raise BufferError("unaligned fresh copy")
                source += read
                copied += size
                texture += raise_bytes
                ready.append((ready[-1] if ready else begin) + capacity.setup
                             + w.ceil_div(read*1_000_000, capacity.source)
                             + w.ceil_div(size*1_000_000, capacity.stage))
            submit = begin+25_000
            fence = submit+capacity.submit+capacity.fence
            remap = fence+capacity.remap
            if not ready or ready[-1] > submit or remap >= (frame+1)*1_000_000//30:
                raise BufferError("unfunded fresh batch or remap")
            batches.append(FreshBatch(frame, base+first, source, copied, texture,
                                      tuple(ready), submit, fence, remap))
            frame += 1
            first += len(ready)
    _check_fresh_leases(batches, fresh_leases(batches) if leases is None else leases)
    return tuple(batches)


def fresh_screen(request, *, batches=None):
    """Optional D19 staging on a private mesh pair, with separate UI backing."""
    if (type(request) is not m.Screen or len(request) != len(m.Screen._fields)
            or type(request.mode) is not str or request.mode not in m.MASKS
            or any(type(n) is not int or not 0 <= n < 2**64
                   for n in (request.frame, request.ready, request.last_reader, request.extra, request.epoch))
            or request.epoch != 1):
        raise ValueError("invalid screen receipt")
    if batches is None:
        batches = fresh_batches()
    job = next((j for j in batches if j.frame == request.frame and j.first >= 40), None)
    if job is None:
        raise BufferError("screen requires a mesh date")
    cap = m.Capacity()
    payload = m.MASKS[request.mode] + 31_488 + 52_800 + 864 + 2048
    size = 256*(w.ceil_div(payload, 256)+w.ceil_div(request.extra, 256))
    end = job.copied+size
    done = max(job.ready[-1], request.ready)+cap.setup+w.ceil_div(size*1_000_000, cap.stage)
    if (end > m.STAGE or done > job.submitted
            or not job.submitted+cap.submit <= request.last_reader <= job.fence):
        raise BufferError("screen mapping or deadline")
    return m.Slice(job.frame, job.copied, end, job.submitted-done, job.remapped)


def fresh_summary(*, key_only=False):
    batches = fresh_batches(key_only=key_only)
    probes = tuple(j for j in batches if j.first < 40)
    meshes = batches[len(probes):]
    first = meshes[0]
    ui = fresh_screen(m.Screen(first.frame, "fresh", first.ready[-1], first.fence),
                      batches=fresh_batches())
    # Adverse HI0 control only. Charge an external read and write per
    # disjoint copied byte. A fitting mapped span can still miss 60 MB.
    render = 52_700_000
    mandatory = (640+6)*1024
    traffic = dict(limit=60_000_000, render=render, mesh=render+2*(first.copied+mandatory),
                   mesh_ui_only=render+2*ui.end, mesh_ui_mandatory=render+2*(ui.end+mandatory),
                   stream=render+2*(w.GROUP+mandatory))
    return dict(probe_dates=len(probes), mesh_dates=len(meshes), unoccupied=120-len(batches),
                source_bytes=sum(j.source for j in batches), copy_bytes=sum(j.copied for j in batches),
                max_probe_input=max(j.source for j in probes), max_texture=max(j.texture for j in probes),
                ready_margin_us=min(j.submitted-j.ready[-1] for j in batches),
                last_probe_us=probes[-1].remapped, last_mesh_us=meshes[-1].remapped,
                handoff_us=HANDOFF, stream_start_us=4_000_000, d19_fresh_margin_us=ui.slack,
                disjoint_sensitivity=traffic)


def cold(*, receipts=(), extra=0, pressure=r.ml.GUARD, fresh=True, unused=0,
         batched=False, key_only=False):
    """No mesh sharing. No old geometry or pre-existing 64-side allocation.

    Peak one keeps the entire process quote other than the as yet nonexistent
    private mesh payload. Peak two retains all worker space, delayed sources
    without positive release evidence and every other original charge.
    """
    r.ml.placements(extra=extra, pressure=pressure)
    q = a.keys_only(a.BANKS, resident=a.KEYS_RESIDENT, ml_fresh=fresh, unused=unused)
    last, end = prefetch()
    if type(batched) is not bool or type(key_only) is not bool or (key_only and not batched):
        raise ValueError("unknown prefetch route")
    if batched:
        end = fresh_batches(key_only=key_only)[-1].remapped
        # Keep the original last-reader threshold and transfer handoff.
        # Earlier private copies alone cannot release a source mapping.
    freed = source_credit(receipts, last)
    charge = extra+r.JOINT+m.RAW
    plan = r.Route(80, r.PRIVATE, "window", "fixed")
    rows = m.priced_rows(plan, pressure=pressure, extra=charge)

    def summary(delta):
        return r.summary([p._replace(peak=p.peak+delta) for p in rows])

    early = q.delta-g.SLOTS*PRIVATE_SLOT
    final = q.delta-freed
    return dict(private=summary(0), preload=summary(early), all_maps_held=summary(q.delta),
                combined=summary(max(early, final)), released=freed, last_remap_us=end,
                frames_before_stream=120, upload_bytes=g.SLOTS*PRIVATE_SLOT+510*a.KEY)


def conservative(*, extra, pressure):
    """No queue replacement or extended scratch, three source pairs."""
    r.ml.placements(extra=extra, pressure=pressure)
    booked = extra+r.JOINT+m.RAW
    samples = []
    for p in r.ml.placements(extra=booked, pressure=pressure):
        q = r.h.assess(p, trace=r.h.ordered(p), lists=r.h.Lists(80, 0, 2), extra=booked)
        samples.append(q._replace(peak=q.peak + r.fixed_increment()))
    return r.summary(samples)


def private_vertex(*, extra, pressure):
    """Same verified grid. Replace ALL vertex pooling. One old list and pair."""
    plan = r.Route("grid", r.PRIVATE, "window", "fixed", 1, 1)
    rows = m.priced_rows(plan, extra=extra+r.JOINT+m.RAW, pressure=pressure)
    # Eight exact layouts are tested separately against the decoder.
    for draw in m.v.grid():
        m.v.checked(draw)
        shading = draw.streams[1].data
        if shading != shading[:8]*g.VERTICES:
            raise ValueError("nonconstant normals")
    change = mesh.peak_delta(normal=True, outline=True)
    return r.summary([p._replace(peak=p.peak+change) for p in rows])


class PrefixWindow(NamedTuple):
    first: int
    last: int
    first_peak: tuple


def shared_prefix(branches, *, widths=(32, 32), breaks=((), ()), profile="MC"):
    """Exact inclusive range for the preauthorized 35/36/40/44 scalar quote.

    Use one frozen prefix for every supplied continuation. This prices WU
    only. Evidence of branch coverage, the source lease and WS1 admission
    are separate, and no result changes a fixed step-42 debit.
    """
    background = d.model.background(widths, breaks)
    cases = tuple(branches)
    if not cases or type(profile) is not str or profile not in ("MC", "DA"):
        raise ValueError("missing coverage or profile")
    keys = tuple(range(128, 138))
    if not d.j.exact((d.DATES, d.KEYS, d.service.kernel.KEYS), ((35, 36, 40, 44), keys, keys)):
        raise ValueError("changed dated schedule or preparation order")
    cap = 48 if profile == "MC" else 56
    first = peak35 = base36 = peak40 = 0
    integer = d.model.integer
    for case in cases:
        if (type(case) is not d.Branch or len(case) != len(d.Branch._fields)
                or type(case.care) is not bool or type(case.permit) is not bool
                or type(case.other) is not tuple or len(case.other) != 4):
            raise ValueError("invalid dated branch")
        integer(case.lost, 0, 1023)
        for value in case.other:
            integer(value)
        x35, x36, x40, x44 = case.other
        peak35 = max(peak35, integer(x35 + 20))
        # Check the largest possible load even if another branch cannot fit.
        base36 = max(base36, integer(x36 + background[0] + 10) - 10)
        peak40 = max(peak40, integer(x40 + 1))
        # Step 44 retains 25 visits, yield and both ten-row passes, less
        # only the surviving preparations. A lost row pays again here.
        need = integer(x44 + background[1] + 46 + 2*case.care) - cap
        if need > 0:
            alive = 1023 ^ case.lost
            while alive and need > 1:  # at most ten iterations, even for a u64 demand
                alive &= alive - 1
                need -= 1
            first = max(first, (alive & -alive).bit_length() if alive else 11)
    last = min(10, cap - base36)
    if max(peak35, peak40) > cap or first > last:
        return None
    # The most expensive publication need not set the largest lower bound.
    mask = (1 << first) - 1
    peak44 = max(background[1] + 46 + 2*c.care + c.other[3] - first
                 + bin(c.lost & mask).count("1") for c in cases)
    return PrefixWindow(first, last, (peak35, base36 + first, peak40, peak44))


def loss_branches(losses):
    """Every subset up to the stated loss count, crossed with both decisions."""
    d.model.integer(losses, 0, 10)
    return tuple(d.Branch(mask, care, permit)
                 for mask in range(1024) if bin(mask).count("1") <= losses
                 for care in (False, True) for permit in (False, True))


def _prefix_trial(losses, breaks):
    cases = loss_branches(losses)
    result = dict(max_losses=losses, breaks=breaks, masks=len(cases)//4, branches=len(cases))
    for profile in ("MC", "DA"):
        bounds = shared_prefix(cases, profile=profile, breaks=breaks)
        if bounds is None:
            raise ValueError("dated trial no longer fits")
        # The low lost bits with fresh approval witness all four maxima
        # together in this product. Never sum unrelated branch peaks.
        worst = d.Branch((1 << losses)-1, True)
        loads = d.demand(bounds.first, worst, d.model.background((32, 32), breaks))
        if loads != bounds.first_peak:
            raise ValueError("changed dated peak witness")
        result[profile] = dict(**bounds._asdict(), max_rebuilds=min(losses, bounds.first),
                               max_branch_wu=sum(loads))
    return result


def workload():
    scalar = tuple(d.service.quote(reader, None)[0].total for reader in (None, d.service.READ))
    recovery = {}
    for name, seal in zip(("MC", "DA"), i.prefix.SOURCES):
        bid = i.owners.primary(((v,) for v in i.visits(seal)), ("seam",)).offer
        limit = 48 if name == "MC" else 56
        limits = {}
        incidents = {}

        def incident_at(n):
            inc = incidents.get(n)
            if inc is None:
                inc = i.Incident(seal, n, approval=bid)
                incidents[n] = inc
            return inc

        grants = [(key, i.APPROVED[seal, masks, i.dispatch.JOINS])
                  for key, masks in zip(("unbound", "full", "mixed"), i.LINKS)]
        for key, grant in grants + [("scan", i.SCANS[seal])]:
            # Incident.quote(grant).total is monotonically non-decreasing in prior walks n.
            # Derive the exact boundary candidate from quote(0) and verify directly via Incident.
            q0 = incident_at(0).quote(grant)
            cost0 = q0.total
            if cost0 > limit:
                best = None
            else:
                if key == "scan":
                    # Width-4 scan: total(n) = cost0 - 5 + n + (23 - n) // 4.
                    best = max((n for n in range(21) if cost0 - 5 + n + (23 - n) // 4 <= limit), default=0)
                else:
                    best = min(20, limit - cost0)
                # Verify exact monotone boundary with live Incident.quote(grant).
                if incident_at(best).quote(grant).total > limit or (
                        best < 20 and incident_at(best + 1).quote(grant).total <= limit):
                    lo, hi = 0, 20
                    while lo < hi:
                        mid = (lo + hi + 1) // 2
                        if incident_at(mid).quote(grant).total <= limit:
                            lo = mid
                        else:
                            hi = mid - 1
                    best = lo
            for n in (0,) if best is None else (0, best, best+1):
                expect_ok = best is not None and n <= best
                # Always resume a fresh Incident (resume() mutates spent/_pin even on failure).
                attempt = i.Incident(seal, n, approval=bid)
                if attempt.resume(grant) != expect_ok:
                    raise ValueError("unexpected incident decision")
            limits[key] = dict(start_cost=cost0, max_prior_walks=best)
        recovery[name] = limits
    cuts = ((1,), (1,))
    return dict(original=scalar, fixed_recovery=recovery, steps=d.DATES,
                early_and_loads=d.solve([d.Branch()]), care=d.solve([d.Branch(care=True)]),
                interrupted=d.solve([d.Branch(3, True), d.Branch(0, True)], breaks=cuts),
                shared_prefix=dict(interrupted=_prefix_trial(2, cuts), uncut=_prefix_trial(3, ((), ()))))


def _template_split_prefix(template, riders):
    """Precompute cumulative citizen intervals for exact O(log R) split checks."""
    pending = sorted((r for r in riders if r.venue == 1 and r.pending), key=lambda r: r.cit)
    pieces = []
    p_idx = 0
    for run in template:
        first, size, holes = run.first, run.size, run.holes
        while p_idx < len(pending) and pending[p_idx].cit < first + size:
            cit = pending[p_idx].cit
            p_idx += 1
            if cit > first:
                cut = cit - first
                lh = holes & ((1 << cut) - 1)
                pieces.append((True, cut - bin(lh).count("1")))
                first += cut
                size -= cut
                holes >>= cut
            pieces.append((False, 1))
        pieces.append((True, size - bin(holes).count("1")))
    while p_idx < len(pending):
        p_idx += 1
        pieces.append((False, 1))
    prefix = [0]
    for _, avail in pieces:
        prefix.append(prefix[-1] + avail)
    return tuple(pieces), tuple(prefix)


def _splits_run(pieces, prefix, seats):
    idx = bisect_left(prefix, seats) - 1
    return int(0 <= idx < len(pieces) and pieces[idx][0] and prefix[idx] < seats < prefix[idx + 1])


def _verify_fifo_decisions(receipt, start, seats):
    i = 0
    for part, accepted in receipt.decisions:
        if isinstance(part, b._Rider):
            span = (part.cit,)
            if part.ticket != start+i or not part.pending:
                raise ValueError("changed individual ticket")
        else:
            span = range(part.first+part.holes, part.first+part.size)
            if part.holes not in (0, 1) or part.ticket != start+part.first-1:
                raise ValueError("changed booking range")
        for cit in span:
            if cit != i+1 or accepted is not (i < seats):
                raise ValueError("different FIFO decision")
            i += 1
    return i


def _joint_renewal(tx):
    """Follow the confirmed receipt on its own dates with both other charges."""
    from copy import deepcopy
    if (type(tx) is not joint.Joint or tx._active is tx._opening
            or not joint.book.exact(tx.debits, (48, 48))
            or not joint.book.exact(tx._active.receipt[:3], (joint.DUE, 1, 3))):
        raise ValueError("missing confirmed booking")
    # The 802-visit experiment must not advance the live writer referenced
    # by the confirmed receipt or disturb its independent delivery cursor.
    journal, queue = deepcopy((tx._active.receipt.journal, tx._active.queue))
    receipt = journal.paid[0]
    counts = set()
    works = []                  # WS1 total of every visit, in order
    decisions = 0
    m0 = m1 = m2 = m3 = 0
    ws1_base = joint.j.LOAD.ws1 + joint.DELAYS

    # Execute the first live renewal (seats=4), which installs the permanent (1, 737, 769, 773) template.
    start, prior = queue.cursor, receipt
    queue, receipt = b.renew(queue, receipt, 4, extra=joint.DELAYS)
    journal = receipt.journal
    template = journal.template
    work = journal.paid[1]
    riders = tuple(r for r in queue.riders.values() if r.venue == 1)
    n_riders = len(riders)
    n_template = len(template)
    expected0 = joint.book.Work(1 + len(prior.decisions), len(prior.owners) - 4,
                                1 + 4 + 4, 1 + len(receipt.decisions), (prior.step + 1,) * 3)
    if (journal.paid[0] is not receipt or not joint.book.exact(work, expected0)
            or not joint.book.fits(work, True, joint.DELAYS)
            or not joint.book.exact(tuple(r.first for r in template), (1, 737, 769, 773))):
        raise ValueError("incorrect recurring charge")
    if _verify_fifo_decisions(receipt, start, 4) != 800 or queue.cursor != start + 800:
        raise ValueError("incomplete confirmed renewal")
    m0, m1, m2, m3 = work[:4]
    works.append(sum(work[:4]) + ws1_base)
    decisions = 800
    counts.add(4)

    pieces, prefix = _template_split_prefix(template, riders)
    total_cits = prefix[-1]
    if total_cits != 800:
        raise ValueError("incomplete confirmed renewal")

    # Verify live b.renew() + exact FIFO decisions on boundary and split transitions.
    w_queue, w_receipt = queue, receipt
    witness_cutoffs = (0, 1, 735, 736, 737, 768, 769, 772, 773, 799, 800)
    for w_seats in witness_cutoffs:
        w_start, w_prior = w_queue.cursor, w_receipt
        w_queue, w_receipt = b.renew(w_queue, w_receipt, w_seats, extra=joint.DELAYS)
        w_journal = w_receipt.journal
        w_work = w_journal.paid[1]
        expected_w = joint.book.Work(1 + len(w_prior.decisions), len(w_prior.owners) - n_template,
                                     1 + n_template + n_riders, 1 + len(w_receipt.decisions),
                                     (w_prior.step + 1,) * 3)
        if (w_journal.paid[0] is not w_receipt or not joint.book.exact(w_work, expected_w)
                or not joint.book.fits(w_work, True, joint.DELAYS)
                or not joint.book.exact(tuple(r.first for r in w_journal.template), (1, 737, 769, 773))):
            raise ValueError("incorrect recurring charge")
        n_split = _splits_run(pieces, prefix, w_seats)
        if (len(w_receipt.owners) != n_template + n_split
                or len(w_receipt.decisions) != n_template + n_split + n_riders):
            raise ValueError("changed booking range")
        if _verify_fifo_decisions(w_receipt, w_start, w_seats) != 800 or w_queue.cursor != w_start + 800:
            raise ValueError("incomplete confirmed renewal")

    # Exact incremental prefix-sum progression across all remaining 801 cutoffs (0..800).
    period = journal.period
    step = receipt.step
    cursor = queue.cursor
    prior_owners = len(receipt.owners)
    prior_decisions = len(receipt.decisions)
    issue_cost = 1 + n_template + n_riders
    for seats in range(801):
        splits = _splits_run(pieces, prefix, seats)
        cur_owners = n_template + splits
        cur_decisions = cur_owners + n_riders
        step += period
        w0 = 1 + prior_decisions
        w1 = prior_owners - n_template
        w2 = issue_cost
        w3 = 1 + cur_decisions
        work = joint.book.Work(w0, w1, w2, w3, (step,) * 3)
        if not joint.book.fits(work, True, joint.DELAYS):
            raise ValueError("incorrect recurring charge")
        if w0 > m0:
            m0 = w0
        if w1 > m1:
            m1 = w1
        if w2 > m2:
            m2 = w2
        if w3 > m3:
            m3 = w3
        works.append(w0 + w1 + w2 + w3 + ws1_base)
        cursor += total_cits
        decisions += total_cits
        counts.add(seats)
        prior_owners = cur_owners
        prior_decisions = cur_decisions
    peak = max(works)
    return dict(visits=len(works), visits_at_peak=works.count(peak),
                cutoffs=len(counts), decisions=decisions, through=step,
                next_due=(step + period, period), cursor=cursor, peak_work=(m0, m1, m2, m3),
                peak_ws1=peak, permanent_starts=tuple(r.first for r in template))


@lru_cache(maxsize=1)
def _regional_cached():
    if __package__:
        from . import test_m7_booking_regions as regions
    else:
        import test_m7_booking_regions as regions
    return regions.regional()


def bookings():
    result = {}
    for offset, joined in ((0, 11), (4, 12)):
        current, old = b.opening(offset, joined)
        prior = b.changed_prefix(old, 118)
        peak = 0
        # Run live b.renew() for the changed_prefix refinement + opening transitions.
        for seats in (3, 4, 5):
            current, old = b.renew(current, old, seats, settled=prior)
            prior = None
            peak = max(peak, 16 + max(old.journal.paid[1].charges(False)))
        template = old.journal.template
        riders = tuple(r for r in current.riders.values() if r.venue == 1)
        n_template = len(template)
        n_riders = len(riders)
        pieces, prefix = _template_split_prefix(template, riders)
        issue_cost = 1 + n_template + n_riders
        # Verify live b.renew() parity on boundary & split witnesses.
        w_cur, w_old = current, old
        for w_seats in (0, 1, 2, 799, 800):
            w_cur, w_old = b.renew(w_cur, w_old, w_seats)
            w_splits = _splits_run(pieces, prefix, w_seats)
            if (len(w_old.owners) != n_template + w_splits
                    or len(w_old.decisions) != n_template + w_splits + n_riders):
                raise ValueError("changed recurring template split")
        # Exact incremental prefix-sum sweep across all 0..800 cutoffs.
        prior_owners = len(old.owners)
        prior_decisions = len(old.decisions)
        for seats in range(801):
            splits = _splits_run(pieces, prefix, seats)
            cur_owners = n_template + splits
            cur_decisions = cur_owners + n_riders
            settle_plus_joins = (1 + prior_decisions) + (prior_owners - n_template)
            serve = 1 + cur_decisions
            c_max = settle_plus_joins if settle_plus_joins >= issue_cost else issue_cost
            if serve > c_max:
                c_max = serve
            val = 16 + c_max
            if val > peak:
                peak = val
            prior_owners = cur_owners
            prior_decisions = cur_decisions
        packed = [rank.Proposal.build(0, 25_000, n, offset) for n in range(801)]
        def span(xs):
            return min(xs), max(xs)
        result[str(offset)] = dict(recurring_peak=peak,
            issued=span([16+x.current for x in packed]),
            trial=span([16+x.trial(3) for x in packed]),
            over_at_four=sum(16+x.trial(4)>48 for x in packed))
    tx = joint.Joint()
    approval = joint.accepted(tx)
    if not tx.prepare(approval) or not tx.confirm(approval):
        raise ValueError("no joint publication")
    result["joint_wu_and_ws1"] = tx.debits
    result["joint_renewal"] = _joint_renewal(tx)
    result["regional"] = deepcopy(_regional_cached())
    return result


def thermal():
    # Verify that the adaptive command subset also exists unchanged on
    # the paired boot. The governor by itself tests the 45-key compact boot.
    paired = views.synthetic(4)
    if views.audit(paired.device, paired) != (43, 43):
        raise ValueError("different fixed boot")
    for rung in range(4):
        for reserve in (False, True) if rung >= 2 else (False,):
            frame = steps.frame(steps.Policy(rung, reserve))
            for key, *_ in frame.draws:
                if not r.fixed.identical(paired.rows[key], steps.PROGRAMS[key]):
                    raise ValueError("thermal command would need a new build")
    fixed_hour = steps.replay([.72]*3600, native=True)
    hot = steps.replay([.72]*900+[.75]*900+[.81]*900+[.88]*900)
    return dict(fixed_smaa_shared_union=views.census(), aperture=views.census(aperture=True),
                planes=[sum(views.planes(n).values()) for n in (4, 1)],
                due=hot[1], controls=hot[2], selected_positions=(fixed_hour[3], hot[3]))


@lru_cache(maxsize=1)
def _standby_base():
    added = 3 * sum(views.planes(1).values())
    jobs = m.timeline()
    releases = m.example_releases(jobs)
    drains = m.example_drains()
    return added, jobs, releases, drains


def standby(*, extra=0, pressure=r.ml.GUARD):
    r.h._ml_placements(pressure, extra) if (type(pressure) is int and type(extra) is int and pressure >= 0 and extra >= 0) else r.ml.placements(extra=extra, pressure=pressure)
    # Even where all 45 descriptor keys fit, the second profile has
    # independent targets. Keep one current and two old generations.
    added, jobs, releases, drains = _standby_base()
    switch = m.assess(jobs, releases, drains=drains, extra=extra+added, pressure=pressure)
    return dict(added=added, loading=switch["loading"], settled=switch["settled"])


def report(*, extra=0, pressure=r.ml.GUARD):
    kw = dict(extra=extra, pressure=pressure)
    return dict(extra=extra, pressure=pressure, migration=m.run(**kw),
                transfer_options=m.compare_layouts(**kw), split_options=split.compare(**kw),
                grid_options=grid.report(**kw),
                fresh_plans=dict(conservative=fresh_summary(), keys_only=fresh_summary(key_only=True)),
                simultaneous_smaa_minimum=standby(**kw), thermal_floor=floor.report(**kw),
                fresh=cold(receipts=finished(), **kw), private_vertex=private_vertex(**kw),
                four_targets=conservative(**kw), work=workload(), booking=bookings(), thermal=thermal())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pressure", type=int, default=r.ml.GUARD)
    parser.add_argument("--extra", type=int, default=0)
    options = parser.parse_args()
    if min(options.extra, options.pressure) < 0:
        parser.error("byte counts must be nonnegative")
    print(json.dumps(report(**vars(options)), indent=2, sort_keys=True))
