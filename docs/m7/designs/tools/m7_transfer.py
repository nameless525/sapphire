"""ML mesh + transfer calendar for the six-slab trial, with one issuing queue.

Times are conditional bounds in microseconds on the same clock. The input
roster and receipts model independently authenticated authoring and lifetime
evidence. This is an offline check, never a source of production receipts.
"""
from array import array
from functools import lru_cache
from pathlib import Path
import sys
from struct import pack
from typing import NamedTuple

if __package__:
    from . import m7_resilience as r, test_m7_window_service as codec
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_resilience as r
    import test_m7_window_service as codec

w, v, g, t = r.window, r.vertex, r.h.geo, r.topology
MIB = g.MIB
STAGE = w.GROUP
MANDATORY = (40*w.PAGE,)*3 + (8*w.PAGE,)  # frame generations, then other lanes
FRAMES = 57
FINISH = FRAMES*1_000_000//30
# Independent mesh worker and a page for the unaligned stored body of
# each of the three source pairs. Decoded 2 MiB extents are page aligned.
RAW = w.stream.RAW_HOST + 3*w.PAGE
# Each old slot has its own separately releasable 2 MiB extent.
BATCHES = (7, 6, 1, 18, 24, 24)
EVEN = (8, 6, 2, 16, 24, 24)


def _layout(name):
    """Fixed plans only. No caller-supplied change to ownership or cut order."""
    if type(name) is not str:
        raise ValueError("unknown upload plan")
    if name == "original":
        return BATCHES, None
    if name == "reserve":
        return EVEN, 24  # keep E and F at their original allocation dates
    if name == "early":
        return EVEN, None
    raise ValueError("unknown upload plan")



# One copy of the common index set. The other 79 source streams still
# undergo the full verification and retain their original source charges.
STRIDE = 2*v.IMAGE + r.TAIL
# GVP1 stores an immutable 256-byte record per slot in a full page per slab.
# Charge even unused records. The source peak and prior backing are unchanged.
GRID_RECORD = 256
GRID_EXTENTS = tuple(v.IMAGE+w.PAGE+n*r.TAIL for n in BATCHES)
GRID_BYTES = g.NARROW + sum(GRID_EXTENTS)


class Capacity(NamedTuple):
    # Guaranteed *simultaneous* floors. Source rate includes authenticated
    # reads, validation, all conversion work and shared decoder contention.
    source: int = 320*MIB
    stage: int = 512*MIB
    setup: int = 1500
    submit: int = 400
    fence: int = 5000
    remap: int = 2000
    pending: int = 0
    frames: int = FRAMES


class Upload(NamedTuple):
    frame: int
    slab: int
    first: int
    count: int
    size: int
    decoded: int
    ready: int
    submitted: int
    remapped: int


class Release(NamedTuple):
    slot: int
    epoch: int
    version: int
    last_reader: int
    fence: int
    released: int


class Destination(NamedTuple):
    ordinal: int
    epoch: int
    start: int
    end: int
    output_hash: bytes


def destinations():
    """Independent signed plan in production. Rebuild from the frozen noise roster here."""
    packets = stream_fixture()[0]
    return tuple(Destination(i, 1, i*w.GROUP, (i+1)*w.GROUP, p.output_hash)
                 for i, p in enumerate(packets))


def roster():
    """Offline test material. In play pin content and stream one slot at a time."""
    data = array("I")
    for n in (256, 128, 32):
        data.extend(g.topology(n))
    if sys.byteorder == "big":
        data.byteswap()
    body = data.tobytes()
    return (tuple(t.GridSource(i, 1, 7, t.LEVELS, True, body) for i in range(g.SLOTS)),
            tuple(v.grid()))


def preflight(indices, vertices, *, layout="original"):
    """All certificates precede the first binding switch, including slot 79."""
    batches, _ = _layout(layout)
    grouped = v.plan(vertices)
    if grouped.unique != (80, 80, 1):
        raise ValueError("unproved surface or changed stream classes")
    programs = r.fixed.programs(compact=True)
    signed_draws = v.grid()
    for i, row in enumerate(grouped.rows):
        v.bind(grouped, i, row, epoch=1, generation=11)
        # Eligibility alone cannot identify the requested scene. Compare all
        # three complete typed streams and the entire affine draw record.
        if (row != next(signed_draws) or v.DRAW.unpack(row.record)[:2] != (i, 101+i)
                or grouped.owners[i] != (i, i, 0) or not all(row.relocatable)
                or any(im.revision != 7 for im in row.streams)):
            raise ValueError("incompatible geometry")
        for level in range(3):
            for width in (2, 4):
                r.fixed.route_list(programs, i, level, width)
    # Materialize the exact local plane order in the offline oracle.
    first = 0
    for count in batches:
        batch = grouped.rows[first:first+count]
        blob = b"".join(draw.streams[k].data for k in range(2) for draw in batch)
        blob += batch[0].streams[2].data
        for i, draw in enumerate(batch):
            offsets = tuple(v.IMAGE*n for n in (i, i+count, 2*count))
            for index in (0, g.VERTICES-1):
                pair = r.fixed.legacy_vertex(blob, index, g.VERTICES, offsets=offsets)
                if b"".join(pack("<II", *x) for x in pair) != b"".join(
                        x.data[8*index:8*(index+1)] for x in draw.streams):
                    raise ValueError("different local vertex pull")
        first += count
    t.grid_quote(indices, device_epoch=1, generation=7)


@lru_cache(maxsize=1)
def stream_fixture():
    packets, cuts, pins = codec.witness()
    return packets, cuts, w.Service(), pins


class SourceRelease(NamedTuple):
    ordinal: int
    epoch: int
    stored_hash: bytes
    pages: int
    io: int
    worker: int
    last_reader: int
    cache: int                  # includes readahead and pending CPU reads
    unmapped: int
    released: int


def source_examples():
    """Independent fixture cuts. Never manufacture a release from a caller's last reader."""
    return tuple(SourceRelease(i, 1, packet.stored_hash, 257, start+80_000, start+80_000,
                               start+99_000, start+99_000, start+99_250, start+99_500)
                 for i, packet in enumerate(stream_fixture()[0]) for start in (i*w.PERIOD,))


def qualify_stream(packets, cuts, service, pins, *, releases=None):
    """Require complete source retirement as well as publication and stage remap."""
    durations = codec.qualify(packets, cuts, service, reread=256*MIB, pins=pins)
    if packets != stream_fixture()[0]:
        raise ValueError("changed transfer roster")
    releases = source_examples() if releases is None else releases
    if type(releases) is not tuple or len(releases) != w.GROUPS:
        raise BufferError("missing stream source retirements")
    for packet, cut, pin, duration, end in zip(packets, cuts, pins, durations, releases):
        if (type(end) is not SourceRelease or len(end) != len(SourceRelease._fields)
                or any(type(n) is not int or not 0 <= n < 2**64
                       for n in (*end[:2], *end[3:]))
                or not w.stream.valid_digest(end.stored_hash)
                or end[:4] != (cut.ordinal, cut.epoch, packet.stored_hash, pin.pages)
                or end.last_reader != cut.last_reader
                or not cut.first <= end.io <= end.worker <= end.last_reader
                or end.worker < cut.first+duration
                or end.cache < end.io
                or not max(end.cache, end.last_reader) < end.unmapped < end.released < cut.publish
                or cut.remapped >= cut.publish):
            raise BufferError("invalid or late stream source retirement")
    return durations

def priced_rows(plan, *, pressure, extra):
    """Make all 288 rows pay for the service, even bounded-only controls."""
    rows = r.placements(plan, extra=extra, pressure=pressure)
    return tuple(p._replace(peak=p.peak + (w.WINDOW if p.queue == "bounded" else 0))
                 for p in rows)


def timeline(capacity=Capacity(), *, transfer=None, reserved=MANDATORY, ranges=None,
             layout="original", source_releases=None):
    """One 4 MiB asynchronous buffer. No two mappings may overlap.

    Reserve 2 MiB of independent buffers for mandatory traffic first.
    Verify groups into private memory, then copy after the mesh remap.
    Only the early plan can finish mesh remaps with eight frames after 47.
    """
    batches, withheld = _layout(layout)
    if (type(capacity) is not Capacity or len(capacity) != len(Capacity._fields)
            or any(type(n) is not int or not 0 <= n < 2**64 for n in capacity)
            or min(capacity.source, capacity.stage, capacity.setup, capacity.submit,
                   capacity.fence, capacity.remap) == 0):
        raise ValueError("invalid service bounds")
    packets, cuts, stream, pins = stream_fixture() if transfer is None else transfer
    # Validate typed fields first, even when the descriptor compares equal.
    durations = qualify_stream(packets, cuts, stream, pins, releases=source_releases)
    expected = destinations()
    if ranges is None:
        ranges = expected
    if (type(ranges) is not tuple or len(ranges) != w.GROUPS
            or any(type(d) is not Destination or len(d) != 5
                   or any(type(n) is not int for n in d[:4])
                   or not w.stream.valid_digest(d.output_hash) or d != want
                   for d, want in zip(ranges, expected))):
        raise ValueError("changed transfer destination")
    if (stream.other_leaf_jobs or capacity.pending or stream.os_pending
            or 2*w.LEAF >= MIB):
        raise BufferError("two concurrent leaf jobs or unfunded backlog")
    if (type(reserved) is not tuple or len(reserved) != len(MANDATORY)
            or any(type(x) is not int or x < floor or x % w.PAGE
                   for x, floor in zip(reserved, MANDATORY))
            or sum(reserved)+STAGE > 6*MIB or capacity.submit > 400
            or stream.stage != STAGE or stream.upload != w.GROUP
            or stream.destination != w.LOGICAL):
        raise BufferError("shared ring, upload or submit limit")
    occupied = {3*i+2: cut for i, cut in enumerate(cuts)}
    free = (f for f in range(min(capacity.frames, FRAMES))
            if f not in occupied and f != withheld)
    copies = []
    start = 0
    for slab, n in enumerate(batches):
        remaining = n
        overhead = v.IMAGE + (g.NARROW if not slab else 0)
        while remaining:
            frame = next(free, None)
            if frame is None:
                raise BufferError("no remaining frame")
            # Round the available interval inwards.
            begin = (frame*1_000_000+29)//30
            end = (frame+1)*1_000_000//30
            count = min(remaining, w.GROUP//g.SLOT, (STAGE-overhead)//STRIDE)
            size = overhead + count*STRIDE
            if not 1 <= count <= 2 or size % 8 or size > STAGE:
                raise BufferError("unfunded source or mapping")
            ready = (begin + capacity.setup
                     + w.ceil_div(count*g.SLOT*1_000_000, capacity.source)
                     + w.ceil_div(size*1_000_000, capacity.stage))
            submitted = begin + 25_000
            mapped = submitted + capacity.submit + capacity.fence + capacity.remap
            if ready > submitted or mapped > end:
                raise BufferError("missed mesh upload or remap")
            copies.append(Upload(frame, slab, start, count, size, count*g.SLOT, ready, submitted, mapped))
            start += count
            remaining -= count
            overhead = 0
    # Price a whole additional late copy, even though the codec bound
    # includes a stage pass already. Join writers before each submit.
    for frame, cut in occupied.items():
        last = max(x.remapped for x in copies if x.frame < frame)
        start = max(last, cut.first+durations[cut.ordinal])
        if (start+w.ceil_div(STAGE*1_000_000, capacity.stage) > cut.submitted
                or cut.submitted*30//1_000_000 != frame
                or max(cut.remapped, cut.last_reader) >= cut.publish):
            raise BufferError("unavailable group mapping")
    return tuple(copies)


# D19 folded book + 35 pins and a new theme, all three runs in one display.
# Staging only. All permanent UI targets and prepared sources must already
# have backing. Keep the three independent frame mappings and GI reserve.
MASKS = {"cold": 652_544, "warm": 576_512, "fresh": 908_544}


class Screen(NamedTuple):
    frame: int
    mode: str
    ready: int       # absolute microseconds, all source material ready
    last_reader: int # staging read complete on this submission
    epoch: int = 1
    extra: int = 0   # inclusive additional bytes with internal padding


class Slice(NamedTuple):
    frame: int
    start: int
    end: int
    slack: int
    remapped: int


def screen_plan(requests, *, layout="original"):
    """Optional fixed-rate co-submission. Return no partial plan on failure."""
    if type(requests) is not tuple or len(requests) > FRAMES:
        raise ValueError("invalid screen roster")
    jobs = {job.frame: job for job in timeline(layout=layout)}
    limits = Capacity()
    # With no mesh upload the reserved frame can serve UI alone. Keep
    # the original submit, fence, remap and builder setup, with no other
    # work admitted into the same mapping.
    if layout == "reserve":
        begin = 800_000
        submit = begin + 25_000
        jobs[24] = Upload(24, -1, 0, 0, 0, 0, begin, submit,
                          submit + limits.submit + limits.fence + limits.remap)
    result = []
    for item in requests:
        if (type(item) is not Screen or len(item) != len(Screen._fields)
                or type(item.mode) is not str or item.mode not in MASKS
                or any(type(n) is not int or not 0 <= n < 2**64
                       for n in (item.frame, item.ready, item.last_reader, item.epoch, item.extra))
                or item.epoch != 1 or item.frame >= FRAMES
                or (result and item.frame <= result[-1].frame)):
            raise ValueError("invalid screen receipt")
        job = jobs.get(item.frame)
        if job is None:
            raise BufferError("screen frame unavailable or stream group needs the entire mapping")
        start = w.ceil_div(job.size, 256)*256
        payload = MASKS[item.mode] + 31_488 + 52_800 + 864 + 2048
        size = (w.ceil_div(payload, 256) + w.ceil_div(item.extra, 256))*256
        # A second setup covers UI command recording, mapping and writer
        # joins. The original submission, fence and remap must still hold.
        done = max(job.ready, item.ready) + limits.setup + w.ceil_div(size*1_000_000, limits.stage)
        if (start+size > STAGE or done > job.submitted
                or not job.submitted+limits.submit <= item.last_reader <= job.remapped-limits.remap):
            raise BufferError("screen staging, writer or reader overrun")
        result.append(Slice(job.frame, start, start+size, job.submitted-done, job.remapped))
    return tuple(result)


def boundaries(uploads, *, layout="original"):
    batches, _ = _layout(layout)
    begin, end = [], []
    for i in range(len(batches)):
        jobs = [j for j in uploads if j.slab == i]
        begin.append((jobs[0].frame*1_000_000+29)//30)
        end.append(jobs[-1].remapped)
    return tuple(begin), tuple(end)


def example_releases(uploads, *, layout="original"):
    """Worst required lag for each old whole slot, including the final drain."""
    batches, _ = _layout(layout)
    starts, _ = boundaries(uploads, layout=layout)
    result = []
    for i, n in enumerate(batches):
        limit = starts[i+4] if i+4 < len(starts) else FINISH
        for _ in range(n):
            result.append(Release(len(result), 1, 11, limit-3, limit-2, limit-1))
    return tuple(result)


class Drain(NamedTuple):
    pair: int
    epoch: int
    generation: int
    io: int
    worker: int
    reader: int
    unmapped: int
    released: int


def credit(drains, *, after, before):
    """Only the two additional whole source pairs are ever refundable."""
    if type(drains) is not tuple or len(drains) > 2:
        raise ValueError("missing drain roster")
    seen = set()
    total = 0
    for d in drains:
        if (type(d) is not Drain or len(d) != 8
                or any(type(x) is not int or not 0 <= x < 2**64 for x in d)
                or d.pair not in (1, 2) or d.pair in seen or d[1:3] != (1, 11)
                or min(d.io, d.worker, d.reader) < after
                or not max(d.io, d.worker, d.reader) < d.unmapped < d.released):
            raise ValueError("incomplete source retirement")
        seen.add(d.pair)
        if d.released < before:
            total += g.SOURCE+w.PAGE
    return total


def example_drains():
    return tuple(Drain(pair, 1, 11, FINISH-500, FINISH-450, FINISH-400,
                       FINISH-300, FINISH-200) for pair in (1, 2))


def assess(uploads, releases, *, drains=(), extra=0, pressure=r.ml.GUARD, layout="original"):
    """No release on a tie. Charge the full union again at each allocation.

    Retain the raw worker and all source pairs lacking terminal evidence.
    Accept only the exact reference service recipe and receipt identities.
    """
    batches, _ = _layout(layout)
    if (type(uploads) is not tuple
            or any(type(job) is not Upload or any(type(x) is not int for x in job) for job in uploads)
            or uploads != timeline(layout=layout)):
        raise ValueError("changed workload or unpriced inputs")
    starts, ends = boundaries(uploads, layout=layout)
    quote = _price_live(batches, starts, ends, sum(j.size for j in uploads), releases,
                        drains=drains, extra=extra, pressure=pressure)
    return dict(quote, decoded_bytes=sum(u.decoded for u in uploads), mesh_frames=len(uploads),
                minimum_worker_slack_us=min(u.submitted-u.ready for u in uploads))


def _price_live(batches, starts, ends, final_bytes, releases, *, drains, extra, pressure,
                reserve_outputs=0, packed=False):
    """Price an already checked recipe at physical allocation and signed release cuts."""
    if (type(releases) is not tuple or len(releases) != g.SLOTS
            or any(type(n) is not int or n < 0 for n in (extra, pressure))):
        raise ValueError("unpriced inputs")
    if type(packed) is not bool or packed and batches != BATCHES:
        raise ValueError("unqualified physical layout")
    final = FINISH
    allocation = tuple(j for j, n in enumerate(batches) for _ in range(n))
    for i, receipt in enumerate(releases):
        if (type(receipt) is not Release or len(receipt) != 6
                or any(type(x) is not int or not 0 <= x < 2**64 for x in receipt)
                or receipt[:3] != (i, 1, 11)
                or not ends[allocation[i]] <= min(receipt.last_reader, receipt.fence)
                or max(receipt.last_reader, receipt.fence) >= receipt.released):
            raise ValueError("missing terminal reader or GPU fence")
    base = r.Route("grid", (80, 80, 6), "window", "fixed", pins=2)
    rows = priced_rows(base, extra=r.JOINT+extra+RAW, pressure=pressure)
    if type(reserve_outputs) is not int or reserve_outputs < 0:
        raise ValueError("unpriced output")
    if reserve_outputs:
        # The current and each old render generation already retain one
        # independent full-resolution color output. Top up to three.
        rows = tuple(p._replace(peak=p.peak+(2-p.old)*reserve_outputs) for p in rows)
    # Every base placement already pays the former six slabs plus indices.
    # Remove this exact destination once. Reintroduce each physical slab
    # in full at allocation, plus every old slot until a strict release.
    prior = g.NARROW + g.SLOTS*STRIDE + len(batches)*v.IMAGE
    resident = g.NARROW
    loads, counts = [], []
    for i, n in enumerate(batches):
        resident += GRID_EXTENTS[i] if packed else n*STRIDE + v.IMAGE
        count = sum(a.released < starts[i] for a in releases)
        counts.append(count)
        loads.append((80-count)*g.SLOT + resident-prior)
    if resident != final_bytes:
        raise ValueError("missing destination")
    held = sum(a.released >= final for a in releases)
    # Even if all six batches published, include delayed whole predecessors.
    late = held*g.SLOT + resident-prior
    freed = credit(drains, after=ends[-1], before=final)

    def quoted(delta):
        return r.summary([p._replace(peak=p.peak+delta) for p in rows])
    return dict(loading=quoted(max(*loads, late)), settled=quoted(late-freed), old_at_end=held,
                source_credit=freed,
                released=tuple(counts), copy_bytes=final_bytes,
                last_remap_us=ends[-1], final_us=final)


def traffic_sensitivity(*, layout, screens=(), render_bytes=52_700_000, mandatory=0):
    """Adverse HI0 sensitivity only. All named bytes must be disjoint.

    Charge one external read and one destination write of each copy, even
    padding. The baseline includes any traffic not paired explicitly here.
    Real counters and their physical interval split are still required.
    """
    if any(type(x) is not int or not 0 <= x < 2**64 for x in (render_bytes, mandatory)):
        raise ValueError("invalid disjoint traffic")
    copies = [mandatory]*FRAMES
    for frame in range(2, 3*w.GROUPS, 3):
        copies[frame] += w.GROUP
    for job in timeline(layout=layout):
        copies[job.frame] += job.size
    for ui in screen_plan(screens, layout=layout):
        copies[ui.frame] += ui.end-ui.start
    return tuple(render_bytes + 2*n for n in copies)


def compare_layouts(*, extra=0, pressure=r.ml.GUARD):
    """Compare the *same* 80 slots, stream groups and terminal obligations."""
    original = timeline()
    reserved = timeline(layout="reserve")
    early = timeline(layout="early")
    retained = example_releases(original)
    faster = example_releases(early, layout="early")
    options = dict(extra=extra, pressure=pressure)

    # Keep the initial roster live only for this independent offline check.
    # Production selects exactly one plan before the first switch.
    preflight(*roster(), layout="reserve")
    shared = assess(reserved, retained, layout="reserve", **options)
    late = assess(early, retained, layout="early", **options)
    timely = assess(early, faster, layout="early", **options)
    cap = 60_000_000
    frames = traffic_sensitivity(layout="reserve")
    mandatory = MIB*5//8 + 6*1024  # one frame buffer and GI
    fresh = Screen(0, "fresh", reserved[0].ready, reserved[0].remapped-2_000)
    separate = fresh._replace(frame=24, ready=800_000, last_reader=830_400)
    initial = traffic_sensitivity(layout="reserve", screens=(fresh,), mandatory=mandatory)
    moved = traffic_sensitivity(layout="reserve", screens=(separate,), mandatory=mandatory)
    return dict(batches=EVEN, reserved_frame=24, original_dates=shared,
                early_with_original_releases=late, early_with_earlier_releases=timely,
                disjoint_sensitivity=dict(external_limit=cap, render=52_700_000,
                                          groups_over=tuple(i for i, n in enumerate(frames) if n > cap),
                                          group_peak=max(frames), fresh_on_first=initial[0],
                                          first_without_fresh=moved[0], fresh_alone=moved[24]))


def run(*, extra=0, pressure=r.ml.GUARD):
    r.ml.placements(extra=extra, pressure=pressure)
    preflight(*roster())
    packets, cuts, service, pins = stream_fixture()
    uploads = timeline()
    durations = qualify_stream(packets, cuts, service, pins)
    last_ready = max(max(x.remapped for x in uploads if x.frame < 3*i+2)-c.first
                     for i, c in enumerate(cuts))
    slack = w.SUBMIT-max(last_ready, max(durations))-w.ceil_div(STAGE*1_000_000, Capacity().stage)
    releases = example_releases(uploads)
    held = assess(uploads, releases, extra=extra, pressure=pressure)
    drained = assess(uploads, releases, drains=example_drains(), extra=extra, pressure=pressure)
    return dict(held, after_receipts=drained["settled"], source_release=drained["source_credit"],
                transfer_us=max(durations), transfer_slack_us=w.SUBMIT-max(durations),
                shared_mapping_slack_us=slack)
