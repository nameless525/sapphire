"""WC01, one private host work slab on a new unissued WR01-derived calendar.

No alias of physical sources, GPU resources, release records or live controls.
Python oracle temporaries are not a bound on a production implementation.
"""
from contextlib import contextmanager
from hashlib import sha256, shake_256
import json
from pathlib import Path
from struct import Struct
import sys
from threading import Lock
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_transfer_reservation as wr
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_transfer_reservation as wr

src, s, m, lead, PAGE = wr.src, wr.s, wr.m, wr.lead, wr.PAGE
cap, ui, cold = src.cap, src.ui, src.cold
WORK, META = m.g.WORK, m.g.META
ROUTING = 3*80*256
HEADER = Struct("<4sI10Q32s136x")
EVENT = Struct("<9Q32s152x")
# One simultaneous layout for complete row, raw plane and tail operations.
# Fixed SHA and native workspace must also fit on the selected implementation.
PARTS = (29952, 6144, 6144, 3072, 3840, 4096, 4096, 4096, 4096)
# Offline memset witness for WORK[49152:]. No additional live source page.
ZERO = bytes(PAGE)


class Grant(NamedTuple):
    base: wr.Grant
    record: bytes


def permit():
    g = wr.permit()
    # Work and routing are existing CPU owners. WC01 assigns the final
    # work page to the screen after the full mesh drain. Reserve space
    # above the original routing records for this header and five receipts.
    h = HEADER.pack(b"WC01", 1, 11, 901, WORK, 3*PAGE, 902, ROUTING, META,
                    lead.END, g.sources.route.screen.lease, 5, sha256(g.record).digest())
    return Grant(g, h)


def receipts():
    """Synthetic completed intervals. Only issue the record after the action.

    'end' includes terminal worker, view and callback closure. Freeze that
    evidence before starting the scrub, independently of the mesh remap.
    'logged' is the later batched flush of the pair on dates 57 and 71.
    """
    chain = permit().record
    events = []
    for f, role, start, end, logged in (
            (0, 1, cold.OPEN, 1899067, 1912899),
            (57, 2, 1911007, 1912850, 1912899),
            (71, 3, 2373478, 2382153, 2383801),
            (71, 4, 2382154, 2383752, 2383801),
            (72, 5, 2400000, 2432420, 2432469)):
        chain = EVENT.pack(901, f, role, start, end, logged, 6001 if role >= 3 else 0,
                           0 if role == 1 else 3*PAGE, WORK, sha256(chain).digest())
        events.append(chain)
    return tuple(events)


def _handoff(closed, scrubbed, following, role):
    """The in-memory closure must precede reuse even with a shared log flush."""
    a, b, c = EVENT.unpack(closed), EVENT.unpack(scrubbed), EVENT.unpack(following)
    if (a[2] != role-1 or b[2] != role or c[2] != role+1 or a[5] != b[5]
            or not a[4] < b[3] < b[4] < b[5] < c[3] or b[-1] != sha256(closed).digest()):
        raise BufferError("missing closure before scrub")


def _price(q, extra, pressure=wr.GUARD, banks=wr.HOT_BANKS):
    # The original grid path pays m.g.WORK and m.g.META in m7_headroom.assess,
    # plus four conversion and two draw pages in m7_grid_transfer.EXTRA.
    # Keep the two draw pages, the original WORK, META and all three sources.
    floor = lead.grid.floor.charges(banks)
    if (WORK != 4*PAGE or lead.grid.EXTRA != 6*PAGE or 3*80*128 > 2*PAGE
            or sum(PARTS) != WORK or sum(PARTS[:5]) != 3*PAGE):
        raise BufferError("unpriced workspace")
    cost = floor["total_addition"]+2*PAGE+3*s.MANDATORY+extra
    result = m._price_live(m.BATCHES, q.allocated, q.trace.switches, m.GRID_BYTES,
                           q.trace.old, drains=(), extra=cost, pressure=pressure,
                           reserve_outputs=floor["native_output"], packed=True)
    if result["old_at_end"] != 80 or any(result["released"]) or result["source_credit"]:
        raise BufferError("unexpected retirement")
    return result["loading"]


def plan(g, *, extra=0, competing=0, pressure=wr.GUARD, cache=(), retained=(),
         banks=wr.HOT_BANKS):
    if (not s._same(g, permit()) or type(pressure) is not int or not 0 <= pressure <= wr.GUARD
            or any(type(i) is not int or not 0 <= i < 2**64 for i in (extra, competing))):
        raise ValueError("foreign grant or price")
    q, base = wr.plan(g.base, cache=cache, retained=retained, banks=banks)
    rows = q.trace.displays
    owners = {r[0] for r in wr.SPAN.iter_unpack(g.base.record[wr.HEADER.size:])}
    owners.update(i for i, _ in g.base.sources.route.buffers)
    if (owners.intersection((901, 902, g.base.sources.route.screen.lease))
            or HEADER.size != EVENT.size or EVENT.size != 256):
        raise BufferError("overlapping or changed owner inventory")
    used = ROUTING+len(g.record)+5*EVENT.size
    if used+competing > META:
        raise BufferError("metadata conflict")
    # Page-rounded routing read and write on each transition. Date zero
    # separately pays a dispatch and two template pages. No bulk workspace
    # clear required before first use: write every consumed byte first.
    one = s._us(PAGE, cap.source)
    opening = cap.setup+4*one
    first = rows[0].asset
    # Serialize dispatch after the WR01 open, before all four prefix checks.
    # Only the first raw slot aperture shifts. W7 and mandatory dates stay.
    done = first.ready+opening
    margin = min(first.submitted, first.proof.pinned)-done
    # Date 57 uses a fresh dispatch, a routing pair, a whole WR01 pair and
    # a separate page scrub and verification after mandatory close.
    scrub = cap.setup+4*one+cold.RECORD
    handoff = q.polls[57].ready+scrub
    mesh = max(d.asset.remapped for d in rows[:57])
    screen = ui._window(cold.plan(cold.permit()))
    # On 71 the idle mesh worker reads the approval in its own fresh
    # invocation. It overlaps only mandatory work, finishes before the
    # pin, and does not touch the immutable screen. After checkpoint close
    # scrub, verify, and write both receipts on the same routing page.
    check = wr.w.ceil_div(71*1000000, 30)+cap.setup+one
    clean = screen.closed+1+cap.setup+3*one
    second = lead.LIVE+s.UI.ready
    mapped = screen.mapped+one
    logged = screen.release+one  # same dispatch, after the last reader
    if (len(rows) != 105 or any(d.asset for d in rows[57:71])
            or any(d.asset for d in rows[73:]) or rows[72].asset.count
            or not mesh < q.polls[57].ready < handoff < check < screen.pin
            or handoff > q.polls[57].submit or clean > q.polls[71].submit
            or clean >= second or mapped > rows[72].asset.ready or margin < 0
            or logged > 73*1000000//30):
        raise BufferError("workspace overlap or deadline")
    # The separate event log is host metadata, never a WR01 ledger entry.
    dates = ((cold.OPEN, mesh, handoff), (q.polls[57].ready, handoff-one, handoff),
             (screen.pin, screen.closed, clean), (screen.closed+1, clean-one, clean),
             (second, screen.release, logged))
    if dates != tuple(EVENT.unpack(e)[3:6] for e in receipts()):
        raise BufferError("unapproved workspace appointments")
    delta = {0: 4*PAGE, 57: 4*PAGE+2*lead.BOOK, 71: 4*PAGE, 72: 2*PAGE}
    totals = tuple(d.charged+other+delta.get(d.frame, 0)
                   for d, other in zip(rows, g.base.sources.route.lead.other))
    stressed = tuple(v+2*lead.BOOK*(f in (*src.EARLY, *range(48, 57), 71, 72))
                     for f, v in enumerate(totals))
    price = _price(q, extra, pressure, banks)
    if (max(stressed) > s.LIMIT or price["fit"] != price["eligible"] or price["eligible"] != 72
            or margin < cold.RECORD or mapped+cold.RECORD > rows[72].asset.ready):
        raise BufferError("unfunded placement or transfer")
    writer = tuple((i, lo, hi, a+opening, b+opening) for i, lo, hi, a, b in q.writer[0])
    updated = tuple(d._replace(charged=d.charged+delta.get(d.frame, 0),
                               asset=first._replace(ready=done) if d.frame == 0 else d.asset)
                    for d in rows)
    ticket = q._replace(trace=q.trace._replace(displays=updated), writer=(writer, *q.writer[1:]))
    metrics = cold._margins(g.base.sources.route, ticket)
    if (metrics["writer"] != margin or min(metrics["prefix"], metrics["mandatory"]) < 0
            or metrics["total"] != sum(totals)-sum(g.base.sources.route.lead.other)):
        raise BufferError("inconsistent calendar")
    return ticket, dict(
        used=used, price=price, opening=opening, first=done, margin=margin,
        calendar=metrics, logged=logged, free_w7_pages=base["unused_source_pages"],
        handoff=handoff, checked=check, clean=clean, mapped=mapped,
        loads=tuple(totals[f] for f in delta), peak=max(totals),
        traffic=metrics["total"], stress=max(stressed),
        stress_total=sum(stressed)-sum(g.base.sources.route.lead.other))


class _Owner:
    """Claim one step under lock, then release the lock during external work.

    A concurrent or reentrant call permanently fails the attempt, including
    the active call. Only its successful exit can advance the phase.
    """
    def __init__(self, phase, error):
        self.phase, self.error, self.lock = phase, error, Lock()

    @contextmanager
    def step(self, before, after):
        with self.lock:
            if before is None or self.phase != before:
                self.phase = -1
                raise self.error("spent or concurrent operation")
            self.phase = None
        try:
            yield
        except BaseException:
            with self.lock:
                self.phase = -1
            raise
        with self.lock:
            if self.phase is not None:
                raise self.error("operation invalidated")
            self.phase = after

    def check(self):
        with self.lock:
            if self.phase is not None:
                raise self.error("operation invalidated")


class _Work:
    """Physical ranges in the paid slab. Big integer math is an offline oracle.

    Native code can check first + y*stride independently per u32 lane,
    with a separate seam, as in grid_check.rs. Hash state, aligned spill,
    view handles and dispatch must fit their real charged allowances.
    """
    def __init__(self, records):
        self.slab = bytearray([0xcc])*WORK
        self.owner = _Owner(1, BufferError)
        self.records = records  # validated WC01 or WC02 trace, for offline comparison
        with memoryview(self.slab) as buf:
            pos = 0
            for size, *fields in m.t._row_templates():
                for n in fields:
                    buf[pos:pos+size] = n.to_bytes(size, "little")
                    pos += size
            if pos != PARTS[0]:
                raise BufferError("template extent")

    def mesh(self, raw, start, digest, out=None):
        with self.owner.step(1, 1):
            self._rows(raw, start, digest, out)

    def _rows(self, raw, start, digest, out):
        if (type(start) is not int or (start, len(raw)) not in (
                (0, src.CUT), (0, m.g.WIDE), (src.CUT, m.g.WIDE-src.CUT))
                or out is not None and len(raw) != m.g.WIDE):
            raise ValueError("wrong authenticated extent")
        with memoryview(self.slab) as b:
            pos = offset = used = 0
            for n in (6144, 3072, 768):
                first, stride, seam = [int.from_bytes(b[pos+i*n:pos+(i+1)*n], "little")
                                       for i in range(3)]
                pos += 3*n
                row, expected = b[29952:29952+n], b[36096:36096+n]
                for y in range(128):
                    if start <= offset < start+len(raw):
                        row[:] = raw[used:used+n]
                        expected[:] = (seam if y == 127 else first+y*stride).to_bytes(n, "little")
                        if row != expected:
                            raise ValueError("damaged raw row")
                        digest.update(row)
                        if out is not None:
                            narrow = b[42240:42240+n//2]
                            narrow[::2], narrow[1::2] = row[::4], row[1::4]
                            out[offset//2:(offset+n)//2] = narrow
                        used += n
                    offset += n
            if pos != PARTS[0] or offset != m.g.WIDE or used != len(raw):
                raise ValueError("missing row")

    def finish(self, i, suffix, digest, target):
        with self.owner.step(1, 1):
            return self._finish(i, suffix, digest, target)

    def _finish(self, i, suffix, digest, target):
        p = src.p
        start = src.CUT if i in src.SLOTS else 0
        if (type(i) is not int or not 0 <= i < 80 or type(suffix) is not bytes
                or len(suffix) != m.g.SLOT-start
                or len(target) != sum(n for _, _, n in cold.writer._ranges(i))):
            raise ValueError("wrong slot, source length or writer")
        end = m.g.WIDE-start
        with memoryview(self.slab) as b, memoryview(suffix) as raw:
            self._rows(raw[:end], start, digest, target if i == 0 else None)
            # Only page four holds a 4 KiB block, three 8 B samples, the
            # 256 B header, and a zero block. Remaining space is reserved.
            block = b[49152:53248]
            words = b[53248:53272]
            hdr = b[53504:53760]
            cursor = p.NARROW if i == 0 else 0
            slab, k = p.LOCATIONS[i]
            n = p.BATCHES[slab]
            carrier = i == p.CARRIERS["early"][slab]
            for role in range(3):
                for j in range(0, p.SURFACE, len(block)):
                    block[:] = raw[end:end+len(block)]
                    end += len(block)
                    digest.update(block)
                    if j == 0:
                        words[8*role:8*role+8] = block[:8]
                    if role == 2 and carrier:
                        target[cursor:cursor+len(block)] = block
                        cursor += len(block)
            if carrier:
                zero = b[57344:61440]
                zero[:] = bytes(len(zero))
                left = p.DIRECTORY-n*p.RECORD_SIZE
                while left:
                    take = min(left, len(zero))
                    target[cursor:cursor+take] = zero[:take]
                    cursor += take
                    left -= take
            p.HEADER.pack_into(hdr, 0, int.from_bytes(words[4:8], "little"),
                               *p.WORDS.unpack(words[8:16]), p.MAGIC, i, slab, k, n, 1, 11, 7, 32768)
            target[cursor:cursor+len(hdr)] = hdr
            cursor += len(hdr)
            while end < len(raw):
                block[:] = raw[end:end+len(block)]
                digest.update(block)
                target[cursor:cursor+len(block)] = block
                end += len(block)
                cursor += len(block)
            if cursor != len(target):
                raise BufferError("slot length")
        return digest.digest()

    def _closed(self):
        # Offline CPython probe as in the grid ring. A captured slice,
        # cast or read-only export blocks even a one-byte resize.
        self.slab.append(self.slab.pop())

    def close_mesh(self, remapped):
        with self.owner.step(1, "closed"):
            if type(remapped) is not int or remapped != EVENT.unpack(self.records[0])[4]:
                raise BufferError("missing final mesh remap")
            self._closed()

    def scrub(self, role):
        prior = {2: "closed", 4: 3}.get(role) if type(role) is int else None
        with self.owner.step(prior, role):
            _handoff(*self.records[role-2:role+1], role)
            self._closed()
            with memoryview(self.slab)[3*PAGE:] as page:
                page[:] = ZERO
                if any(page):
                    raise ValueError("unclean handoff")

    @contextmanager
    def screen(self, role):
        prior = role-1 if type(role) is int and role in (3, 5) else None
        with self.owner.step(prior, role):
            self._closed()
            with memoryview(self.slab)[3*PAGE:] as page:
                if any(page):
                    raise ValueError("dirty page")
                yield page
            self._closed()


def _mesh(q, ring, workspace):
    """Compare every changed writer against independent signed source bytes.

    WR01 independently verifies all original W7 reads and decodes. This
    second offline ring uses the identical known stream as a byte oracle.
    Never read a mapped writer view, even to check its own digest.
    """
    indices, draws = m.roster()
    reference = src.p._pack("early", src.p.calendar("early"), indices, draws)
    pending, split = {}, sha256()

    def prefixes(frame):
        for i in src.EARLY[frame]:
            pending[i] = sha256()
            workspace.mesh(memoryview(indices[i].wide)[:src.CUT], 0, pending[i])

    for f, owned in enumerate(q.writer):
        row = q.trace.displays[f].asset
        part = row.piece
        if part:
            if f % 3 == 1:
                decoded = shake_256(bytes([part.ordinal])).digest(wr.w.GROUP)
            start = part.start-part.ordinal*wr.w.GROUP
            n = part.end-part.start
            at = max(lead.ring._begin(row), row.proof.verified)
            finish = at+cap.setup+s._us(n, cap.stage)+33*65
            with ring.write(row, 0, n, at, finish) as view:
                view[:] = memoryview(decoded)[start:start+n]
        if f == 0:
            prefixes(f)
        for i, lo, hi, begin, end in owned:
            original = b"".join((indices[i].wide, *(v.data for v in draws[i].streams),
                                 src.p.split._tail(i)))
            suffix = original[src.CUT:] if i in src.SLOTS else original
            h = pending.pop(i) if i in src.SLOTS else sha256()
            with ring.write(row, lo, hi, begin, end) as target:
                digest = workspace.finish(i, suffix, h, target)
            if digest != sha256(original).digest():
                raise ValueError("changed slot digest")
        if f == 24:
            prefixes(f)
        if ring.joined > row.ready:
            raise BufferError("late writer")
        with ring.seal(row, ring.joined) as sealed:
            for i, lo, hi, _, _ in owned:
                expected = b"".join(reference.blobs[dst][a:a+n]
                                    for dst, a, n in cold.writer._ranges(i))
                if sealed[lo:hi] != expected:
                    raise ValueError("changed mapped bytes")
                if i in src.SLOTS:
                    split.update(sealed[lo:hi])
    if pending or ring.frame != 57 or ring.joined >= q.polls[57].ready:
        raise BufferError("missing or late mesh work")
    workspace.close_mesh(ring.joined)
    return split.hexdigest()


def verify(g, q, observed, samples, **charges):
    if not s._same(observed, receipts()) or not s._same(q, plan(g, **charges)[0]):
        raise ValueError("foreign, stale or missing work receipt")
    # Recheck the original source, reader events and W7 inventory, including
    # competing cache claims. WC01 prices its own process peak in plan().
    storage = {k: charges[k] for k in ("cache", "retained") if k in charges}
    original = wr.plan(g.base, **storage)[0]
    proof = wr.verify(g.base, original, samples, **storage)
    workspace, ring = _Work(observed), lead.ring._Ring()
    split = _mesh(q, ring, workspace)
    workspace.scrub(2)
    screen = g.base.sources.route.screen
    source = ui.hud.compact.cook(0)[-1]
    window = ui._window(cold.plan(cold.permit()))
    with workspace.screen(3) as page:
        pin = ui._Pin(0, screen, window, source, live=screen)
        # The durable checkpoint in the ledger must outlive this scratch.
        page[:ui.CHECKPOINT.size] = pin.state
        if page[:ui.CHECKPOINT.size] != ui._checkpoint(screen, window):
            raise ValueError("first checkpoint")
    workspace.scrub(4)
    ring.frame = ui.AT
    row = q.trace.displays[ui.AT].asset
    with workspace.screen(5) as page:
        with ring.write(row, 0, ui.hud.SIZE, lead.LIVE+s.UI.ready, row.ready) as target:
            page[:32] = pin.write(source, target, live=screen)
        workspace.owner.check()
        with ring.seal(row, row.ready) as sealed:
            if page[:32] != screen.source or sealed != source[:len(sealed)]:
                raise ValueError("second digest")
    if ((ring.digest.hexdigest(), split) != proof or ring.mapped != 72844288
            or ring.joined != 2432400):
        raise ValueError("changed ring or deadline")
    return proof


def report():
    g = permit()
    q, out = plan(g)
    samples = tuple((d.frame, g.base.record) for d in q.trace.displays)
    return dict(out, proof=verify(g, q, receipts(), samples),
                extra_screen_source=_price(q, ui.N),
                third_bank=tuple(_price(q, n, banks=wr.HOT_BANKS+1) for n in (0, ui.N)))


class Workspace(unittest.TestCase):
    def test_peak_and_byte_replay(self):
        out = report()
        self.assertEqual(out["proof"], (
            "65a90b83e6a9a6dec8c6e691b5295b446a8ea9e98138915ffecd5defe60778ab",
            "b7c2ba3a8b504c1afa7024779824ef13b645dd81092a3cf6b3538a1da0a76345"))
        self.assertEqual((out["price"]["peak"], out["price"]["margin"]), (1604380954, 6231782))
        self.assertEqual((out["price"]["controls"], out["price"]["eligible"],
                          out["price"]["fit"], out["price"]["comfortable"]), (288, 72, 72, 0))
        self.assertEqual([(r["peak"], r["margin"], r["fit"]) for r in out["third_bank"]],
                         [(1611442458, -829722, 68), (1612261658, -1648922, 66)])
        self.assertEqual((out["used"], out["opening"], out["first"], out["margin"]),
                         (62976, 1696, 23696, 1304))
        self.assertEqual((out["handoff"], out["clean"], out["mapped"]),
                         (1912899, 2383801, 2415692))
        self.assertEqual(out["loads"], (59904782, 56042336, 56828768, 59868608))
        self.assertEqual((out["peak"], out["traffic"], out["stress"], out["stress_total"]),
                         (59910496, 1000936480, 59976032, 1001788448))

    def test_only_the_approved_dates_change(self):
        g = permit()
        base, _ = wr.plan(g.base)
        q, out = plan(g)
        self.assertEqual(out["calendar"], dict(
            lead=59904782, live=59910496, total=1000936480, first=59904782,
            mapped=72844288, decoded=235876864, prefix=1650, mandatory=1437, writer=1304))
        self.assertEqual((out["checked"], out["logged"]), (2368216, 2432469))
        self.assertEqual(73*1000000//30-out["logged"], 864)
        self.assertEqual(q.screen[0].started-out["mapped"]-cold.RECORD, 200)
        self.assertEqual((out["peak"]+2*WORK, out["stress"]+2*PAGE),
                         (60041568, 60008800))
        self.assertEqual(out["peak"]+s.MANDATORY, 60696928)
        self.assertEqual(q.writer[0], ((0, 0, 948736, 15482, 23500),))
        self.assertEqual(q.writer[1:], base.writer[1:])
        self.assertEqual((q.polls, q.screen, q.allocated), (base.polls, base.screen, base.allocated))
        self.assertEqual(q.trace._replace(displays=()), base.trace._replace(displays=()))
        for i, (d, old) in enumerate(zip(q.trace.displays, base.trace.displays)):
            changed = old.asset._replace(ready=23696) if i == 0 else old.asset
            pages = {0: 4, 57: 8, 71: 4, 72: 2}.get(i, 0)
            self.assertEqual(d, old._replace(asset=changed, charged=old.charged+pages*PAGE))
        self.assertRaises(ValueError, verify, g, base, receipts(), ())
        self.assertRaises(BufferError, wr.verify, g.base, q, ())

    def test_cost_boundary(self):
        g = permit()
        q, out = plan(g, competing=2560, extra=6231782, cache=(40*PAGE,), retained=(1,))
        self.assertEqual((out["price"]["margin"], out["free_w7_pages"]), (0, 0))
        self.assertEqual(plan(g, pressure=1604380954)[1]["price"]["margin"], 0)
        for change in (dict(competing=2561), dict(extra=6231783), dict(pressure=1604380953),
                       dict(banks=3)):
            self.assertRaises(BufferError, verify, g, q, receipts(), (), **change)
        for change in (dict(extra=True), dict(competing=-1), dict(pressure=wr.GUARD+1)):
            self.assertRaises(ValueError, plan, g, **change)
        self.assertRaises(wr.w.FullRequired, verify, g, q, receipts(), (), cache=(41*PAGE+1,))
        # The five pages are the whole difference from the WR01 reservation.
        self.assertEqual(_price(q, 5*PAGE)["peak"], wr.plan(g.base)[1]["reserved_three"]["peak"])
        baseline = _price(q, 380*PAGE)
        self.assertEqual((baseline["margin"], baseline["peak"], baseline["fit"]), (5862, 1610606874, 72))
        spill = _price(q, 381*PAGE)
        self.assertEqual((spill["margin"], spill["fit"]), (-10522, 68))
        cold_screen = _price(q, ui.N)
        self.assertEqual((cold_screen["peak"], cold_screen["margin"], cold_screen["fit"]),
                         (1605200154, 5412582, 72))

    def test_changed_owners_ranges_dates_chains_and_grants(self):
        g = permit()
        q, _ = plan(g)
        events = receipts()
        samples = tuple((f, g.base.record) for f in range(105))
        for bad in (events[:-1], events[::-1], (events[0], *events)):
            self.assertRaises(ValueError, verify, g, q, bad, samples)
        self.assertRaises(ValueError, verify, g, q, events, ())
        self.assertRaises(ValueError, plan, g._replace(record=g.record[:-1]))
        for j in (0, 4, *range(8, 96, 8), 255):
            changed = g.record[:j]+bytes([g.record[j]^1])+g.record[j+1:]
            self.assertRaises(ValueError, plan, g._replace(record=changed))
        for i, event in enumerate(events):
            for j in (*range(0, 80, 8), 255):
                changed = event[:j]+bytes([event[j]^1])+event[j+1:]
                self.assertRaises(ValueError, verify, g, q,
                                  (*events[:i], changed, *events[i+1:]), samples)

    def test_close_before_scrub_before_batched_flush(self):
        records = receipts()
        for role in (2, 4):
            close, scrub, following = records[role-2:role+1]
            _handoff(close, scrub, following, role)
            fields = list(EVENT.unpack(scrub))
            for field, value in ((3, EVENT.unpack(close)[4]), (4, fields[5]),
                                 (5, fields[5]+1), (9, bytes(32))):
                bad = EVENT.pack(*fields[:field], value, *fields[field+1:])
                self.assertRaises(BufferError, _handoff, close, bad, following, role)
            next_fields = EVENT.unpack(following)
            tied = EVENT.pack(*next_fields[:3], fields[5], *next_fields[4:])
            self.assertRaises(BufferError, _handoff, close, scrub, tied, role)
        work = _Work(records)
        self.assertRaises(BufferError, work.scrub, 2)
        self.assertRaises(BufferError, work.close_mesh, 1899067)
        work = _Work(records)
        self.assertRaises(BufferError, work.close_mesh, 1899068)
        self.assertRaises(BufferError, work.scrub, 2)

    def test_overlap_spends_both_owners(self):
        work = _Work(receipts())
        work.close_mesh(1899067)
        work.scrub(2)
        with self.assertRaisesRegex(BufferError, "invalidated"), work.screen(3):
            self.assertRaises(BufferError, work.scrub, 4)
        self.assertRaises(BufferError, work.scrub, 4)
        with self.assertRaises(BufferError), work.screen(3):
            pass

    def test_no_retry_after_escaped_view_or_wrong_owner(self):
        for length in (src.CUT, 6144):
            work = _Work(receipts())
            self.assertRaises(ValueError, work.mesh, bytes(length), 0, sha256())
            self.assertRaises(BufferError, work.close_mesh, 1899067)
        work = _Work(receipts())
        with memoryview(work.slab)[-1:]:
            self.assertRaises(BufferError, work.close_mesh, 1899067)
        self.assertRaises(BufferError, work.close_mesh, 1899067)
        self.assertRaises(BufferError, work.scrub, 2)

        def ready():
            work = _Work(receipts())
            work.close_mesh(1899067)
            work.scrub(2)
            return work

        work = ready()
        self.assertRaises(BufferError, work.mesh, bytes(src.CUT), 0, sha256())
        with self.assertRaises(BufferError), work.screen(3):
            pass
        work = ready()
        work.slab[-1] = 1
        with self.assertRaises(ValueError), work.screen(3):
            pass
        for role in (3, 5):
            work = ready()
            if role == 5:
                with work.screen(3) as first:
                    first[-1] = 1
                work.scrub(4)
            with self.assertRaises(BufferError), work.screen(role) as page:
                escaped = page[1:].toreadonly()
            escaped.release()
            with self.assertRaises(BufferError), work.screen(role):
                pass
            self.assertRaises(BufferError, work.scrub, 4)


if __name__ == "__main__":
    if sys.argv[1:] == ["--report"]:
        print(json.dumps(report(), indent=2, sort_keys=True))
    else:
        unittest.main()
