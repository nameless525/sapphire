"""Exploratory GVP1 transition on 48 existing earlier displays. Use --report.

No such dates or production authority are established here. Never extend
boot or move issued uploads. This synthetic contract separates a private
W7 commit from an unchanged live switch. It grants no real-time credit.
"""
from hashlib import sha256
import json
from pathlib import Path
import sys
from typing import NamedTuple, Optional
import unittest

if __package__:
    from . import test_m7_gpu_traffic as traffic, test_m7_grid_ring as ring
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_gpu_traffic as traffic
    import test_m7_grid_ring as ring


s, m, w, planes = ring.s, ring.m, ring.w, ring.p
grid, cap = planes.grid, m.Capacity()
LEAD, LIVE, END = 48, 1_600_000, 3_500_000
BOOK = 2*w.PAGE
RAW = "aebc70f22054d2662ea18e06139d5501bea3dfe2418aaeaa655191917f2d1670"
SPILL = traffic.pixel_cases()["color_spill"]
BREAKS = 2*2*traffic.gpu.ml_pixel_payloads()["display_write"]


class Permit(NamedTuple):
    epoch: int
    generation: int
    prior_displays: int
    live: int
    through: int
    transition_only: bool
    unissued: bool
    private_commits: bool
    dependencies_ready: bool
    source_pairs: int
    paid_destination: int
    raw: str
    stream: str
    screen: str
    other: tuple                # includes every actual UI pass break
    clear_lanes: bool           # independent mandatory service, no competing J4


def permit():
    return Permit(1, 11, LEAD, LIVE, END, True, True, True, True, 3, w.LOGICAL,
                  RAW, s.payload.ROSTER_HASH, ring.SCREEN_HASH,
                  (SPILL,)*LEAD+(s.HI0,)*m.FRAMES, True)


class Group(NamedTuple):
    destination: m.Destination
    source: m.SourceRelease
    workers: s.Proof
    first_done: int
    resume: int
    private_commit: int
    visible: int
    charges: tuple


class Display(NamedTuple):
    frame: int
    asset: Optional[s.Frame]    # no speculative remap on a mandatory-only date
    charged: int
    current: bool               # no fault, stale dependency or cancellation
    whole_slot_ready: Optional[int] = None  # comparison only, never authorizes a writer


class Trace(NamedTuple):
    groups: tuple
    displays: tuple
    switches: tuple
    old: tuple
    epoch: int
    generation: int
    valid_through: int


def _group(packet, cut, dest, source, opening):
    """Independent check of the raw worker pipeline, including output writes.

    Use 176 MiB/s cold, 256 MiB/s reread and decode, +20 us EACH.
    Keep the 30th gather in one of the two banks until display B. A
    verified group still uses the private 4 MiB output and both copies.
    """
    origin = cut.first
    resume = origin+33_334
    pinned = origin+opening+1_000+s._us(packet.stored, 176*s.MIB)
    read = decode = first = pinned
    banks = [pinned]*2
    fees = [packet.stored, 0]
    for i, (size, decoded) in enumerate(packet.sizes):
        leaf = min(w.LEAF, packet.stored-i*w.LEAF)
        read = max(read, banks[i % 2], resume if i >= 30 else pinned)
        read += s._us(max(leaf, size), 256*s.MIB)+20
        decode = max(read, decode, resume if i >= 29 else pinned)
        decode += s._us(decoded, 256*s.MIB)+20
        banks[i % 2] = decode
        fees[int(i >= 30)] += leaf
        fees[int(i >= 29)] += decoded
        if i < 30:
            first = max(first, read)
        if i < 29:
            first = max(first, decode)
    if (first >= resume or decode > origin+48_250 or read > source.io or decode > source.worker
            or not cut.remapped < source.released < cut.publish
            or sum(fees) != 2*packet.stored+w.GROUP):
        raise BufferError("worker, source or private commit")
    proof = s.Proof(cut.ordinal, packet.stored_hash, packet.output_hash, pinned, read, decode)
    return Group(dest, source, proof, first, resume, cut.publish, LIVE+cut.publish, tuple(fees))


def plan(grant):
    """Relative to the earlier origin. All visible dates still use LIVE."""
    if not s._same(grant, permit()):
        raise ValueError("unapproved dates, rights, content or backing")
    # Disjoint, permanently charged host records for the source pins, group
    # versions, slabs and dated receipts. Require a trusted prior roster.
    if 80*128+16*256+6*256+105*128+256 > BOOK:
        raise BufferError("record capacity")
    opening = cap.setup+s._us(BOOK, cap.source)
    record = s._us(2*BOOK, cap.source)
    baseline = traffic.replay("early", True)
    packets, cuts, service, pins = m.stream_fixture()
    releases = m.source_examples()
    m.qualify_stream(packets, cuts, service._replace(read=176*s.MIB), pins, releases=releases)
    groups = tuple(_group(packet, cut, dest, release, opening if not i else 0)
                   for i, (packet, cut, dest, release) in enumerate(
                       zip(packets, cuts, m.destinations(), releases)))
    if len(groups) != 16 or groups[-1].private_commit != LIVE:
        raise BufferError("missing private versions")
    rows = []
    retired = 0
    for f in range(LEAD+m.FRAMES):
        start = w.ceil_div(f*1_000_000, 30)
        if retired > start:
            raise BufferError("outstanding mapping")
        # Price the preauthorization read and a separate full book read
        # and write every display. No staging discount for mandatory traffic.
        debit = 3*s.MANDATORY+2*BOOK+(BOOK if f == 0 else 0)
        if f >= len(baseline) and f != LEAD+s.UI.frame:
            rows.append(Display(f, None, debit, True))
            continue
        ready = start+(opening if not f else 0)
        staged = ready
        piece = proof = None
        first, count, mesh, stream, ui = 80, 0, 0, 0, 0
        if f < len(baseline):
            old = baseline[f]
            first, count, mesh, piece = old.first, old.count, old.mesh, old.piece
            submit, fence, retired = old.submitted, old.fence, old.remapped
            if f < LEAD:
                ordinal, phase = divmod(f, 3)
                job = groups[ordinal]
                proof = job.workers
                if phase < 2:
                    debit += job.charges[phase]
            if piece:
                stream = piece.end-piece.start
                ready = max(ready, proof.verified)
                staged = ready+cap.setup+s._us(stream, cap.stage)
            # Keep whole-slot input overlap as a separate control. For the
            # actual bound only setup and non-emitting index checks can
            # overlap staging. Round each raw subsection independently.
            whole = ready
            lengths = 0
            for slot in range(first, first+count):
                n = sum(length for _, _, length in ring.writer._ranges(slot))
                lengths += n
                copy = s._us(n, cap.stage)
                whole = max(whole+cap.setup+s._us(m.g.SLOT, cap.source), staged)+copy
                prefix = m.g.WIDE if slot else 0
                acquire = max(ready+cap.setup+s._us(prefix, cap.source), staged)
                ready = acquire+s._us(m.g.SLOT-prefix, cap.source)+copy
            if lengths != mesh:
                raise BufferError("slab debit")
            ready = max(ready, staged)
            whole = max(whole, staged)
        else:
            # D19 has not moved relative to the live clock. One standalone
            # mapping, the same source, last reader, submission and fence.
            ui = baseline[s.UI.frame].ui
            ready = max(ready, LIVE+s.UI.ready)+cap.setup+s._us(ui, cap.stage)
            whole = ready
            submit = start+25_000
            fence = submit+cap.submit+cap.fence
            retired = fence+cap.remap
            if not submit+cap.submit <= LIVE+s.UI.last_reader <= fence:
                raise BufferError("screen reader")
        ready += record
        raw = m.g.SLOT*count
        frame = s.Frame(f, 1, 11, first, count, mesh, ui, raw+stream+ui, piece, proof,
                        ready, submit, fence, retired, True)
        if (ready > submit or (proof and not f % 3 and ready > proof.pinned)
                or submit+cap.submit+cap.fence > fence or fence+cap.remap > retired
                or retired*30 > (f+1)*1_000_000 or frame.mapping > m.STAGE
                or frame.decoded > w.GROUP or ui > 2*s.MIB):
            raise BufferError("late or overfull display")
        rows.append(Display(f, frame, debit+raw+stream+ui+3*frame.mapping, True, whole+record))
    switches = tuple(LIVE+n for n in m.boundaries(m.timeline())[1])
    for slab, visible in enumerate(switches):
        dates = [d.asset.remapped for d in rows if d.asset and any(
            s.SLABS[i] == slab for i in range(d.asset.first, d.asset.first+d.asset.count))]
        if not dates or max(dates) > visible:
            raise BufferError("slab misses live switch")
    old = tuple(m.Release(i, 1, 11, END, END, END+1) for i in range(80))
    return Trace(groups, tuple(rows), switches, old, grant.epoch, grant.generation, END)


def _price(old, banks=1, extra=0):
    # Reuse only the all-retained maximum of the original 288 placements.
    # Last uses are at or after END, so earlier physical allocations cannot
    # earn a release and no claim is made on a later settled price.
    price = grid.quote(floor_banks=banks, releases=old, extra=BOOK+extra)
    if price["old_at_end"] != 80 or any(price["released"]) or price["source_credit"]:
        raise BufferError("early credit")
    return price["loading"]


def assess(grant, receipts):
    if not s._same(receipts, plan(grant)):
        raise BufferError("changed readiness, private lease, switch or validity")
    loads = tuple(r.charged+grant.other[r.frame] for r in receipts.displays)
    assets = tuple(r.asset for r in receipts.displays if r.asset)
    before = receipts.displays[:LEAD]
    return dict(displays=len(loads), lead_peak=max(loads[:LEAD]), live_peak=max(loads[LEAD:]),
                screen=loads[LEAD+s.UI.frame], extra_breaks=loads[LEAD+s.UI.frame]+BREAKS,
                lead_other_limit=s.LIMIT-max(d.charged for d in before),
                live_other_limit=s.LIMIT-max(d.charged for d in receipts.displays[LEAD:]),
                total_excluding_other=sum(d.charged for d in receipts.displays),
                min_prefix_us=min(g.resume-1-g.first_done for g in receipts.groups),
                min_writer_us=min(f.submitted-f.ready for f in assets),
                whole_slot_writer_us=min(d.asset.submitted-d.whole_slot_ready
                                         for d in receipts.displays if d.asset),
                mapped=sum(f.mapping for f in assets), decoded=sum(f.decoded for f in assets),
                early_slots=sum(d.asset.count for d in before),
                held_at_live=sum(g.destination.end-g.destination.start for g in receipts.groups
                                 if g.private_commit <= LIVE < g.visible),
                first_publication=receipts.groups[0].visible, last_switch=receipts.switches[-1])


def _bytes(trace):
    """Verify raw, private decode and UI fixture bytes separately from timing."""
    indices, draws = m.roster()
    digest = sha256()
    for i, (index, draw) in enumerate(zip(indices, draws)):
        source = (index.wide, *(image.data for image in draw.streams), planes.split._tail(i))
        if sum(map(len, source)) != m.g.SLOT:
            raise ValueError("wrong raw extent")
        digest.update(bytes([i]))
        digest.update(draw.record)
        digest.update(sha256(b"".join(source)).digest())
    triples = tuple((r.asset.first, r.asset.count, r.asset.mesh) for r in trace.displays[:57])
    images = planes._join("early", planes._pack("early", triples, indices, draws))
    if digest.hexdigest() != RAW or sha256(b"".join(images[:6])).digest() != grid.SLAB_DIGEST:
        raise ValueError("source or slab identity")
    mesh = sum(map(len, images))
    del images, indices, draws
    stream = s.payload.verify_all(plan=tuple((trace.displays[3*i+1].asset.piece,
                                              trace.displays[3*i+2].asset.piece)
                                             for i in range(w.GROUPS)))
    chunks = ring._fresh()
    screen = bytearray(trace.displays[LEAD+24].asset.ui)
    ring._screen(screen, chunks)
    ring._check_screen(memoryview(screen).toreadonly(), chunks)
    return dict(raw=RAW, mesh=mesh, stream=stream["sha256"], screen=ring.SCREEN_HASH)


def report():
    grant = permit()
    trace = plan(grant)
    original = traffic.budgets("early", True)["service"]
    return dict(qualification="unverified", original=original,
                original_over=original["peak_floor"]+s.HI0-s.LIMIT,
                transition=assess(grant, trace), proof=_bytes(trace), book=BOOK,
                live_origin=LIVE, switches=trace.switches,
                private_commits=tuple(g.private_commit for g in trace.groups),
                visible=tuple(g.visible for g in trace.groups),
                retained=_price(trace.old), retained_three=_price(trace.old, banks=3),
                extra_private_outputs=_price(trace.old, extra=15*w.GROUP),
                second_destination=_price(trace.old, extra=w.LOGICAL))


class GridLead(unittest.TestCase):
    def test_no_adjustment_to_issued_work(self):
        data = report()
        self.assertEqual(data["original_over"], 13_444_974)
        self.assertEqual(data["retained"]["peak"], 1_595_058_458)
        self.assertEqual(data["retained"]["fit"], 72)
        self.assertEqual(data["retained_three"]["margin"], 1_431_270)
        self.assertLess(data["extra_private_outputs"]["margin"], 0)
        self.assertLess(data["second_destination"]["margin"], 0)
        self.assertEqual(data["proof"]["mesh"], 4_931_584)
        x = data["transition"]
        self.assertEqual((x["lead_peak"], x["live_peak"]), (56_921_070, 59_517_280))
        self.assertEqual((x["screen"], x["extra_breaks"]), (59_108_192, 71_191_392))
        self.assertEqual((x["mapped"], x["decoded"]), (73_036_288, 235_876_864))
        self.assertEqual((x["min_prefix_us"], x["min_writer_us"]), (52, 5226))
        self.assertEqual(x["whole_slot_writer_us"], 5325)
        self.assertEqual((x["early_slots"], x["held_at_live"]), (62, 67_108_864))
        self.assertEqual((x["first_publication"], x["last_switch"]), (1_700_000, 3_499_067))
        self.assertEqual(x["total_excluding_other"], 910_981_568)

    def test_private_before_visible_and_all_deadlines(self):
        trace = plan(permit())
        self.assertEqual(len(trace.displays), 105)
        for i, g in enumerate(trace.groups):
            self.assertEqual(g.private_commit, (i+1)*100_000)
            self.assertEqual(g.visible-g.private_commit, 1_600_000)
            self.assertLess(g.source.released, g.private_commit)
            self.assertEqual(g.workers.verified, i*100_000+42_697)
            a, b, c = (d.asset for d in trace.displays[3*i:3*i+3])
            self.assertEqual((a.count, b.piece.end-b.piece.start, c.piece.end-c.piece.start),
                             (1 if i == 8 else 2, 2_097_152, 2_097_152))
            self.assertEqual((c.submitted, c.fence, c.remapped),
                             tuple(i*100_000+n for n in (80_000, 90_000, 95_000)))
            self.assertLessEqual(a.ready, g.workers.pinned)
            self.assertLess(c.remapped, g.private_commit)
        self.assertEqual(trace.displays[72].asset.submitted, LIVE+825_000)
        self.assertEqual(trace.displays[72].asset.remapped, LIVE+832_400)
        self.assertEqual(max(d.asset.decoded for d in trace.displays if d.asset), 4_194_304)
        self.assertEqual(sum(d.asset is None for d in trace.displays), 47)

    def test_first_clock_and_funding_boundaries(self):
        packets, cuts, _, _ = m.stream_fixture()
        first = packets[0], cuts[0], m.destinations()[0], m.source_examples()[0]
        self.assertEqual(_group(*first, 1_598).first_done, 33_281)
        self.assertEqual(_group(*first, 1_650).first_done, 33_333)
        self.assertRaises(BufferError, _group, *first, 1_651)
        t = plan(permit())
        for cost, margin in ((15_554_278, 0), (15_554_279, -1)):
            self.assertEqual(_price(t.old, extra=cost)["margin"], margin)
        # Even one further held output crosses the three-bank ceiling.
        self.assertLess(_price(t.old, banks=3, extra=w.GROUP)["margin"], 0)

    def test_raw_subsection_cuts_against_serialized_ring(self):
        dates = plan(permit()).displays
        for d in dates[:57]:
            # The ring has no lead preauthorization or ledger work.
            self.assertIsNotNone(d.asset)
            overhead = 196+(1598 if not d.frame else 0)
            _, joined = ring.writer._windows(d.asset._replace(ready=0), 0)
            self.assertEqual(d.asset.ready, joined+overhead)
            self.assertLessEqual(d.whole_slot_ready, d.asset.ready)
        self.assertEqual([dates[i].asset.ready for i in (0, 1, 2, 10, 56, 72)],
                         [19125, 50804, 74774, 348300, 1882489, 2403551])
        # Display 2 waits for stream release at +72,074 us, then pays
        # 2,442 us for the remaining 819,200 B, 62 us staging and 196 us records.
        self.assertEqual(dates[2].asset.ready, 72074+2442+62+196)
        self.assertEqual(dates[2].asset.submitted-dates[2].asset.ready, 5226)
        self.assertEqual((dates[24].asset.mapping, dates[24].asset.ui), (33024, 0))
        self.assertEqual((dates[72].asset.mapping, dates[72].asset.ui), (995840, 995840))
        self.assertEqual(dates[72].charged+s.HI0+dates[72].asset.ui, 60104032)

    def test_preconditions_and_late_faults(self):
        p = permit()
        for changed in (dict(prior_displays=47), dict(transition_only=False), dict(through=END-1),
                        dict(unissued=False), dict(private_commits=False), dict(epoch=True),
                        dict(clear_lanes=False), dict(paid_destination=w.LOGICAL-1),
                        dict(raw=""), dict(dependencies_ready=False), dict(other=(s.HI0,)*105)):
            self.assertRaises(ValueError, plan, p._replace(**changed))
        t = plan(p)
        group = t.groups[0]
        # A receipt using the older whole-slot join is premature.
        d = t.displays[2]
        earlier = d._replace(asset=d.asset._replace(ready=d.whole_slot_ready))
        self.assertRaises(BufferError, assess, p,
                          t._replace(displays=(*t.displays[:2], earlier, *t.displays[3:])))
        for changed in (group._replace(visible=group.private_commit),
                        group._replace(source=group.source._replace(released=100_000)),
                        group._replace(destination=t.groups[1].destination)):
            self.assertRaises(BufferError, assess, p, t._replace(groups=(changed, *t.groups[1:])))
        for altered in (t._replace(displays=t.displays[:-1]), t._replace(valid_through=END-1),
                        t._replace(old=t.old[:-1]), t._replace(epoch=2),
                        t._replace(displays=(*t.displays[:-1], t.displays[-1]._replace(current=False)))):
            self.assertRaises(BufferError, assess, p, altered)


if __name__ == "__main__":
    if sys.argv[1:] == ["--report"]:
        print(json.dumps(report(), indent=2, sort_keys=True))
    else:
        unittest.main()
