"""D14 fresh five-buffer control. python3 -ISB designs/tools/test_m7_transfer_cold.py

An unissued synthetic lead only. Preserve visibility cuts, terminal pins,
W7 releases and the copied D19 layout. No boot or physical service claim.
"""
from hashlib import sha256
import json
from pathlib import Path
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_grid_shaping as shape, test_m7_ui_direct as hud
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_grid_shaping as shape
    import test_m7_ui_direct as hud


lead, paid, s = hud.lead, hud.paid, hud.s
cap, m, w, planes = lead.cap, lead.m, lead.w, lead.planes
writer = lead.ring.writer
OPEN = cap.setup+s._us(lead.BOOK, cap.source)
RECORD = s._us(2*lead.BOOK, cap.source)
FETCH = hud.ui.IMAGE + 3*10304 + 2236*24 + 2048  # cold whole atlas, once


class Grant(NamedTuple):
    lead: lead.Permit
    screen: paid.Grant
    buffers: tuple       # five different physical owners and private sizes
    counts: tuple        # raw slots, ascending authenticated order
    first_split: int
    independent: bool    # concurrent mandatory fill, mesh, and W7 workers


def permit():
    # Issue all rights together, including every changed source date.
    counts = [n for _, n, _ in planes.calendar("early")]
    counts[0] -= 1
    counts[10] += 1
    sizes = (m.STAGE, *m.MANDATORY)
    return Grant(lead.permit(), hud.grant(0)._replace(lease=5001),
                 tuple(enumerate(sizes, 601)), tuple(counts), 21, True)


class Poll(NamedTuple):
    cleared: tuple       # owners initialized here, in order
    ready: int           # both mandatory fills complete
    submit: int
    retired: int         # last map completion, including the next opening


class Ticket(NamedTuple):
    trace: lead.Trace
    polls: tuple
    screen: tuple        # four distinct D19 owner events
    allocated: tuple     # before first use of each slab
    writer: tuple        # slot apertures after startup charges


def _first(original, k):
    # Shape the first two displays only. The 1,598 us book open shifts
    # the pinned input and prefix. Both workers then stop until +33,334.
    packet = m.stream_fixture()[0][0]
    cut = shape._workers(packet, 0, shape.permit("uniform")._replace(leaves=(k,)))
    proof = cut.proof._replace(pinned=cut.proof.pinned+OPEN)
    fees = tuple(a+b+(packet.stored if not i else 0)
                 for i, (a, b) in enumerate(zip(cut.reread_bytes, cut.digest_bytes)))
    if (cut.first_done+OPEN >= cut.resume or proof.reread > original.source.io
            or proof.verified > original.source.worker or sum(fees) != sum(original.charges)):
        raise BufferError("prefix, private worker or debit")
    return original._replace(workers=proof, first_done=cut.first_done+OPEN, charges=fees)


def _calendar(g, *, gather=65, extra_map=0, upfront=False):
    """Diagnostic variants share arithmetic only. Acceptance replays the exact permit."""
    original = lead.plan(g.lead)
    groups = (_first(original.groups[0], g.first_split), *original.groups[1:])
    rows, polls, windows = [], [], []
    init = tuple(cap.remap+s._us(size, cap.stage) for _, size in g.buffers)
    fill = sum(cap.setup+s._us(n, cap.stage) for n in (m.MANDATORY[0], m.MANDATORY[-1]))
    cursor = deferred = 0
    for old in original.displays:
        f, row = old.frame, old.asset
        start = w.ceil_div(f*1000000, 30)
        elapsed = OPEN+extra_map if not f else 0
        cold = (1+f,) if f < 3 and not upfront else ()
        # One asset poll first. Defer two mandatory remaps after each
        # asset date to the next opening. Poll in series, overlap only
        # independent writes to distinct, already mapped objects.
        if not f:
            cold = (0, 1, 4, 2, 3) if upfront else (0, 1, 4)
            elapsed += init[0]
        other_maps = sum(init[i] for i in cold if i)
        mandatory_ready = max(deferred, start)+elapsed+other_maps+fill
        if upfront:  # Neither writer sees a callback until the entire batch ends.
            elapsed += other_maps
        if not row:
            mandatory_ready += RECORD  # no asset writer to close this display's book
        submit = row.submitted if row else start+22000
        after = w.ceil_div((f+1)*1000000, 30)
        deferred = after+2*cap.remap if row else submit+cap.submit+cap.fence+2*cap.remap
        if (row and row.remapped > after) or (not row and deferred > after):
            raise BufferError("overlapping polls")
        polls.append(Poll(tuple(g.buffers[i][0] for i in cold), mandatory_ready, submit, deferred))
        debit = old.charged
        if f < m.FRAMES:
            n = g.counts[f]
            mesh = sum(size for i in range(cursor, cursor+n) for _, _, size in writer._ranges(i))
            proof = groups[0].workers if f < 3 else row.proof
            if f < 2:
                debit += groups[0].charges[f]-original.groups[0].charges[f]
            raw = (n-row.count)*m.g.SLOT
            debit += raw+3*(mesh-row.mesh)
            row = row._replace(first=cursor, count=n, mesh=mesh, ready=0,
                               decoded=row.decoded+raw, proof=proof)
            owned, finish = writer._windows(row, gather)
            windows.append(tuple((i, a, b, x+elapsed, y+elapsed) for i, a, b, x, y in owned))
            row = row._replace(ready=finish+elapsed+RECORD)
            cursor += n
            if row.decoded > w.GROUP or row.mapping > m.STAGE or n not in (0, 1, 2):
                raise BufferError("invalid mapping")
        elif f == paid.AT:
            direct = hud.display()
            row = direct.asset
            debit = paid.price(direct.charged, extra=FETCH)
        debit += sum(g.buffers[i][1] for i in cold)
        rows.append(old._replace(asset=row, charged=debit, whole_slot_ready=None))
    if cursor != 80 or deferred > lead.END:
        raise BufferError("incomplete route")
    starts = []
    for slab, visible in enumerate(original.switches):
        uses = [r.asset for r in rows[:m.FRAMES]
                if slab in s.SLABS[r.asset.first:r.asset.first+r.asset.count]]
        if not uses or uses[-1].remapped >= visible:
            raise BufferError("missing or late slab")
        starts.append(w.ceil_div(uses[0].frame*1000000, 30))
    events = tuple(paid.expected(g.screen, i) for i in range(4))
    trace = original._replace(displays=tuple(rows), groups=groups)
    return Ticket(trace, tuple(polls), events, tuple(starts), tuple(windows))


def plan(g):
    if not s._same(g, permit()):
        raise ValueError("foreign or already issued schedule")
    return _calendar(g)


def _margins(g, ticket):
    t = ticket.trace
    loads = tuple(x.charged+n for x, n in zip(t.displays, g.lead.other))
    assets = [d.asset for d in t.displays if d.asset]
    return dict(lead=max(loads[:lead.LEAD]), live=max(loads[lead.LEAD:]),
                total=sum(loads)-sum(g.lead.other), first=loads[0],
                mapped=sum(a.mapping for a in assets), decoded=sum(a.decoded for a in assets),
                prefix=min(x.resume-1-x.first_done for x in t.groups),
                mandatory=min(p.submit-p.ready for p in ticket.polls),
                writer=min(min(a.submitted, a.proof.pinned if a.proof and a.frame%3 == 0
                               else a.submitted)-a.ready for a in assets))


def assess(g, ticket):
    if not s._same(ticket, plan(g)):
        raise BufferError("foreign owner, timing, release or receipt")
    price = lead._price(ticket.trace.old, 3, hud.compact.page)
    if (sum(n for _, n in g.buffers) != 6*s.MIB or price["margin"] < 0
            or not price["eligible"] or price["fit"] != price["eligible"]):
        raise BufferError("unfunded owner")
    out = _margins(g, ticket)
    if (max(out["lead"], out["live"]) > s.LIMIT
            or min(out["prefix"], out["mandatory"], out["writer"]) < 0):
        raise BufferError("failed cold placement")
    return out


def verify_bytes(g, ticket):
    """Offline reference only. Repartition existing exact destination spans
    by slot, not by old display. Keep the original source and binding tests.
    """
    assess(g, ticket)
    t = ticket.trace
    indices, draws = m.roster()
    reference = planes.images("early", indices=indices, draws=draws)
    dst = tuple(bytearray(n) for n in planes.EXTENTS)
    ring, raw, stream = lead.ring._Ring(), sha256(), sha256()
    for d, owned in zip(t.displays, ticket.writer):
        a = d.asset
        if a.piece:
            p = a.piece
            if d.frame % 3 == 1:
                packet, body, expected = m.codec.cook(p.ordinal)
                decoded = s.payload.replay(packet, body)
                if decoded != expected or packet.output_hash != a.proof.output_hash:
                    raise ValueError("wrong W7 version")
            offset, size = p.start-p.ordinal*w.GROUP, p.end-p.start
            start = max(lead.ring._begin(a), a.proof.verified)
            stop = start+cap.setup+s._us(size, cap.stage)+33*65
            with ring.write(a, 0, size, start, stop) as target:
                target[:] = decoded[offset:offset+size]
            target_bytes = decoded[offset:offset+size]
            stream.update(target_bytes)
        for slot, lo, hi, begin, end in owned:
            draw = draws[slot]
            original = (indices[slot].wide, *(b.data for b in draw.streams), planes.split._tail(slot))
            if sum(map(len, original)) != m.g.SLOT:
                raise ValueError("wrong raw slot")
            raw.update(bytes([slot])+draw.record+sha256(b"".join(original)).digest())
            with ring.write(a, lo, hi, begin, end) as target:
                target[:] = b"".join(reference[k][pos:pos+n] for k, pos, n in writer._ranges(slot))
        with ring.seal(a, a.ready-RECORD) as sealed:
            if a.piece and sealed[:size] != target_bytes:
                raise ValueError("changed stream prefix")
            writer._copy(sealed, owned, dst, a.frame, [])
    if (raw.hexdigest() != g.lead.raw or stream.hexdigest() != g.lead.stream
            or dst != reference or sha256(b"".join(dst[:6])).digest() != lead.grid.SLAB_DIGEST):
        raise ValueError("raw source, private version or slab changed")
    # No intervening asset mappings. Use fresh receipts for the copied UI.
    ring.frame = paid.AT
    row = t.displays[paid.AT].asset
    book = paid._Receipts(g.screen, hud.display(), hud.SIZE)
    _, expanded, masks, source = hud.compact.cook(0)
    with ring.write(row, 0, hud.SIZE, lead.LIVE+s.UI.ready, row.ready) as target:
        hud._copy(g.screen, source, target)
    with ring.seal(row, row.ready) as sealed:
        for event in ticket.screen[:3]:
            book.append(event, live=g.screen)
        final = hud.replay(sealed, expanded, masks)
    book.append(ticket.screen[3], live=g.screen)
    if book.published(live=g.screen) != final:
        raise ValueError("wrong published map")
    return ring.mapped, ring.peak, ring.digest.hexdigest()


class Cold(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.g = permit()
        cls.ticket = plan(cls.g)

    def test_full_replay_and_unchanged_visibility(self):
        g, trace = self.g, self.ticket.trace
        original = lead.plan(g.lead)
        self.assertEqual(assess(g, self.ticket),
                         dict(lead=58643726, live=59868608, first=58528526, total=918033440,
                              mapped=72844288, decoded=235876864, prefix=1650,
                              mandatory=1646, writer=3000))
        self.assertEqual(self.ticket.allocated, (0, 200000, 333334, 366667, 833334, 1433334))
        self.assertEqual([i for poll in self.ticket.polls for i in poll.cleared],
                         [601, 602, 605, 603, 604])
        self.assertEqual((trace.displays[0].asset.ready, self.ticket.polls[0].ready), (21125, 21343))
        self.assertEqual(trace.displays[10].asset.mapping, 2408448)
        self.assertEqual(sum(g.counts[:lead.LEAD]), 62)
        self.assertEqual(trace.switches, original.switches)
        self.assertEqual(trace.old, original.old)
        self.assertEqual(trace.groups[1:], original.groups[1:])
        first = trace.groups[0]
        self.assertEqual(first[:2]+first[5:7], original.groups[0][:2]+original.groups[0][5:7])
        self.assertEqual((first.first_done, first.workers.verified), (30896, 45082))
        for a, b in zip(trace.displays, original.displays):
            if a.asset:
                self.assertEqual(a.asset[-4:], b.asset[-4:])
        self.assertEqual(verify_bytes(g, self.ticket), (72844288, 2408448,
                         "65a90b83e6a9a6dec8c6e691b5295b446a8ea9e98138915ffecd5defe60778ab"))
        for banks, peak in ((1, 1595074842), (3, 1609197850)):
            self.assertEqual(lead._price(trace.old, banks, hud.compact.page)["peak"], peak)

    def test_cold_and_timing_stress(self):
        g = self.g
        old = g._replace(first_split=30, counts=tuple(n for _, n, _ in planes.calendar("early")))
        adverse = _margins(old, _calendar(old))
        self.assertEqual((adverse["first"], adverse["writer"]), (61901806, -3938))
        upfront = _margins(g, _calendar(g, upfront=True))
        self.assertEqual((upfront["first"], upfront["mandatory"], upfront["writer"]),
                         (59839246, -2785, -8033))
        for fee, slack in ((155, 30), (156, -3)):
            self.assertEqual(_margins(g, _calendar(g, gather=fee))["writer"], slack)
        for fee, slack in ((3657, 0), (3658, -1)):
            self.assertEqual(_margins(g, _calendar(g, extra_map=fee))["mandatory"], slack)
        # One further external source read per mandatory byte.
        loads = [d.charged+g.lead.other[d.frame] for d in self.ticket.trace.displays]
        self.assertEqual(max(loads)+s.MANDATORY-s.LIMIT, 655040)
        # Keep all five copied buffers. If both directions and the cold
        # draw are external in the same 60 us, this precedes any blending.
        copies = hud.ui.IMAGE+hud.ui.STREAM+(FETCH-hud.ui.IMAGE)
        self.assertEqual(w.ceil_div((2*copies+FETCH)*1000000, 60), 36948800000)

    def test_no_retroactive_grant_or_late_release(self):
        g, q = self.g, self.ticket
        for change in (dict(lead=g.lead._replace(unissued=False)), dict(independent=False),
                       dict(screen=hud.grant(0)), dict(first_split=30),
                       dict(buffers=(g.buffers[1], *g.buffers[1:])),
                       dict(buffers=g.buffers[:-1]), dict(counts=g.counts[::-1])):
            self.assertRaises(ValueError, plan, g._replace(**change))
        for change in (dict(trace=lead.plan(g.lead)), dict(allocated=q.allocated[1:]),
                       dict(screen=q.screen[:-1]), dict(writer=q.writer[1:]),
                       dict(polls=(q.polls[0]._replace(retired=37335), *q.polls[1:]))):
            self.assertRaises(BufferError, assess, g, q._replace(**change))


if __name__ == "__main__":
    if sys.argv[1:] == ["--report"]:
        grant = permit()
        ticket = plan(grant)
        print(json.dumps(dict(assess(grant, ticket), proof=verify_bytes(grant, ticket))))
    else:
        unittest.main()
