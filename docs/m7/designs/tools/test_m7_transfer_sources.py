"""Pay all mandatory input on a separate, unissued ML cold control.

Run with --report for synthetic byte and service bounds. No live credit.
"""
from hashlib import sha256, shake_256
import json
from pathlib import Path
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_ui_sealed as ui
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_ui_sealed as ui


cold, lead, s, cap = ui.cold, ui.lead, ui.s, ui.cap
p, m, w = cold.planes, cold.m, cold.w
CUT = 64*6144  # six whole 64 KiB leaves, SHA blocks and pages
SLOTS = tuple(range(62, 80, 2))
EARLY = {0: SLOTS[:4], 24: SLOTS[4:]}
BOOK = 30080+len(SLOTS)*256+ui.CHECKPOINT.size


class Grant(NamedTuple):
    route: cold.Grant
    checks: tuple
    mandatory: tuple
    maps: tuple
    leaf_reopen: bool
    parallel_poll: bool


def permit():
    # No old work, screen receipts, physically issued apertures or pins.
    route = cold.permit()._replace(screen=ui._grant(0))
    checks = tuple((slot, f, 48+i, CUT) for i, slot in enumerate(SLOTS)
                   for f, slots in EARLY.items() if slot in slots)
    # Before first use, after dates 0 and 1, then after date 2 through 72.
    maps = tuple((601, 1, 11, 0, n*s.MIB) for n in (3, 3, 3, 4))
    return Grant(route, checks, (701, 1, 11, s.MANDATORY), maps, True, True)


def _ready(f, poll):
    """Separate poll owner. Only the two new frame maps overlap ancillary fill."""
    if not f:
        return poll.ready+ui.MANDATORY_READ+s._us(3*s.MIB, cap.stage)-s._us(m.STAGE, cap.stage)
    if f not in (1, 2):
        return poll.ready+ui.MANDATORY_READ
    start = w.ceil_div(f*1000000, 30)+2*cap.remap
    frame, small = m.MANDATORY[0], m.MANDATORY[-1]
    def fill(n):
        return cap.setup+s._us(n, cap.source)+s._us(n, cap.stage)
    return start+max(fill(small), cap.remap+s._us(frame, cap.stage))+fill(frame)


def _schedule(g):
    base = cold.plan(cold.permit())
    q = cold._calendar(g.route)
    screen, before, active = ui.plan(base)
    if (not s._same(g.route.screen, screen) or not s._same(q._replace(screen=base.screen), base)
            or BOOK > lead.BOOK or CUT % w.LEAF or CUT % 6144):
        raise BufferError("changed placement, polls or ledger")
    window = ui._window(base)
    loads, work, deadlines, rows, polls = [], [], [], [], []
    writers = list(q.writer)
    if any(d.asset and d.asset.mapping > g.maps[min(3, d.frame)][-1] for d in q.trace.displays):
        raise BufferError("mapping exceeds paid prefix")
    # Initial map and first four source checks share time, never an object.
    # Keep a distinct polling lane. The slot writer joins both dependencies.
    first_map = cap.remap+s._us(g.maps[0][-1], cap.stage)
    cost = cap.setup+s._us(CUT, cap.source)
    shift = max(first_map, len(EARLY[0])*cost) - (
        cap.remap+s._us(m.STAGE, cap.stage))
    writers[0] = tuple((i, lo, hi, a+shift, b+shift) for i, lo, hi, a, b in writers[0])
    for d, poll, other in zip(q.trace.displays, q.polls, g.route.lead.other):
        f, a = d.frame, d.asset
        n = len(EARLY.get(f, ()))
        delta = before if f == 71 else active if f == 72 else 0
        if 48 <= f <= 56:
            # Read the checkpoint before checking the suffix. Keep the full
            # original writer windows and decoded charge, including the prefix.
            if (a.first != SLOTS[f-48] or a.count != 2 or a.first in p.CARRIERS["early"]
                    or s._us(lead.BOOK, cap.source)+s._us(m.g.WIDE-CUT, cap.source)
                    > s._us(m.g.WIDE, cap.source)):
                raise BufferError("wrong suffix or late resumption")
            delta -= CUT
        if f == 0:
            a = a._replace(ready=a.ready+shift)
            delta -= s.MIB
        elif f == 2:
            delta += s.MIB
            extend = a.remapped-a.fence-cap.remap-s._us(s.MIB, cap.stage)
        elif f == 24:
            a = a._replace(ready=a.ready+n*cost)
        ready = window.closed if f == 71 else _ready(f, poll)
        deadlines.append(poll.submit-ready)
        charged = d.charged+s.MANDATORY+n*CUT+delta
        loads.append(other+charged)
        rows.append(d._replace(charged=charged, asset=a))
        # The final asset MiB clears after the date-2 fence on owner 601.
        cleared = poll.cleared+(g.maps[-1][0],) if f == 2 else poll.cleared
        polls.append(poll._replace(ready=ready, cleared=cleared))
        work.append((a.decoded if a else 0)+n*CUT+(ui.N if f == 71 else 0))
    # Price an independent 768 KiB immutable mandatory input too. The
    # sealed UI uses the original rounded backing through publication.
    price = lead._price(q.trace.old, 3, ui.PAGE+s.MANDATORY)
    ticket = q._replace(trace=q.trace._replace(displays=tuple(rows)),
                        polls=tuple(polls), writer=tuple(writers))
    metrics = cold._margins(g.route, ticket)
    if (len(loads) != 105 or max(loads) > s.LIMIT or max(work) > w.GROUP
            or min(extend, *deadlines, metrics["prefix"], metrics["writer"]) < 0
            or price["margin"] < 0 or price["fit"] != 72):
        raise BufferError("cost or timing")
    return ticket, dict(metrics, mesh=max(loads[48:57]), screen=loads[71:73], work=sum(work),
                        extend=extend, peak=price["peak"])


def plan(g):
    if not s._same(g, permit()):
        raise ValueError("foreign or already issued source rights")
    return _schedule(g)


def _rows(digest, source, start, templates, narrow=None):
    """Check only complete rows of this exact disjoint immutable range.

    Copy each row once to local scratch. Both SHA and comparison consume it.
    Only slot zero emits narrow indices. Never retain a source view.
    """
    pos, used = 0, 0
    for size, first, step, seam in templates:
        for y in range(128):
            if start <= pos < start+len(source):
                row = bytes(source[used:used+size])
                expected = seam if y == 127 else first+y*step
                if row != expected.to_bytes(size, "little"):
                    raise ValueError("wrong wide row")
                digest.update(row)
                if narrow is not None:
                    lo, hi = pos//2, (pos+size)//2
                    narrow[lo:hi:2], narrow[lo+1:hi:2] = row[::4], row[1::4]
                used += size
            pos += size
    if pos != m.g.WIDE or used != len(source):
        raise ValueError("incomplete raw range")


def _consume(slot, frame, state, suffix, target, templates):
    """Finish one raw SHA and write GVP1 from these bytes alone.

    The offline signed roster certifies constant shading/Z and XY=UV.
    Check every plane against that approval by digest before sealing.
    """
    start = CUT if slot in SLOTS else 0
    if (type(suffix) is not bytes or len(suffix) != m.g.SLOT-start
            or not s._same(state[:5], (slot, 1, 11, frame, start))):
        raise ValueError("wrong source or checkpoint")
    h = state[5]
    end = m.g.WIDE-start
    _rows(h, memoryview(suffix)[:end], start, templates, target if not slot else None)
    cursor = 0 if slot else p.NARROW
    slab, i = p.LOCATIONS[slot]
    carrier = slot == p.CARRIERS["early"][slab]
    # Stream the planes in order. Only the first 8 B of position and
    # shading survive locally. No late read of position, UV or prefix.
    words = []
    for role in range(3):
        for j in range(0, p.SURFACE, 4096):
            block = suffix[end:end+4096]
            end += len(block)
            h.update(block)
            if not j:
                words.append(block[:8])
            if role == 2 and carrier:
                target[cursor:cursor+len(block)] = block
                cursor += len(block)
    n = p.BATCHES[slab]
    if carrier:
        length = p.DIRECTORY-n*p.RECORD_SIZE
        target[cursor:cursor+length] = bytes(length)
        cursor += length
    header = p.HEADER.pack(int.from_bytes(words[0][4:], "little"), *p.WORDS.unpack(words[1]),
                           p.MAGIC, slot, slab, i, n, 1, 11, 7, 32768)
    target[cursor:cursor+p.RECORD_SIZE] = header
    cursor += p.RECORD_SIZE
    for j in range(0, p.TAIL, 4096):
        block = suffix[end+j:end+j+4096]
        h.update(block)
        target[cursor+j:cursor+j+4096] = block
    return h.digest()


def verify(g, q):
    """Offline source preparation, one pass per disjoint raw range, readback.

    Materialize real suffix-only inputs. Neither the signed reference nor
    the early source is available to the resumed writer.
    """
    if not s._same(q, plan(g)[0]):
        raise BufferError("changed cold schedule")
    indices, draws = m.roster()
    reference = p._pack("early", p.calendar("early"), indices, draws)
    labels, prefixes, suffixes = [], {}, {}
    for i, (index, draw) in enumerate(zip(indices, draws)):
        raw = b"".join((index.wide, *(x.data for x in draw.streams), p.split._tail(i)))
        labels.append((draw.record, sha256(raw).digest()))
        start = CUT if i in SLOTS else 0
        if start:
            prefixes[i] = raw[:start]
        suffixes[i] = raw[start:]
    del indices, draws, raw
    # All of this source is distinct from the five staging buffers.
    mandatory = shake_256(b"mandatory-source").digest(s.MANDATORY)
    frames = [bytearray(n) for n in m.MANDATORY]
    ring = lead.ring._Ring()
    dst = tuple(bytearray(n) for n in p.EXTENTS)
    templates = tuple(m.t._row_templates())
    pending, raw_hash, split_hash, stream = {}, sha256(), sha256(), sha256()
    for d in q.trace.displays:
        f, a = d.frame, d.asset
        frame, small = frames[f % 3], frames[-1]
        frame[:], small[:] = memoryview(mandatory)[:len(frame)], memoryview(mandatory)[len(frame):]
        if frame+small != mandatory:  # offline readback only
            raise ValueError("mandatory source")
        if f == ui.AT:
            ring.frame = f
            ui.verify(g.route.screen, ring, a, events=q.screen)
        if f >= m.FRAMES:
            continue
        owned = q.writer[f]
        if a.piece:
            piece = a.piece
            if f % 3 == 1:
                packet, body, expected = m.codec.cook(piece.ordinal)
                decoded = s.payload.replay(packet, body)
                if decoded != expected or packet.output_hash != a.proof.output_hash:
                    raise ValueError("W7 group")
            pos, n = piece.start-piece.ordinal*w.GROUP, piece.end-piece.start
            at = max(lead.ring._begin(a), a.proof.verified)
            with ring.write(a, 0, n, at, at+cap.setup+s._us(n, cap.stage)+33*65) as dst_view:
                dst_view[:] = memoryview(decoded)[pos:pos+n]
        # Date zero before the slot. Date 24 after the slot.
        if f == 0:
            for slot in EARLY[f]:
                _save(slot, prefixes.pop(slot), pending, templates)
        for i, lo, hi, begin, end in owned:
            state = pending.pop(i) if i in SLOTS else (i, 1, 11, f, 0, sha256())
            with ring.write(a, lo, hi, begin, end) as dst_view:
                digest = _consume(i, f, state, suffixes.pop(i), dst_view, templates)
            record, approved = labels[i]
            if digest != approved:
                raise ValueError("discard private slot")
            raw_hash.update(bytes([i])+record+digest)
        if f == 24:
            for slot in EARLY[f]:
                _save(slot, prefixes.pop(slot), pending, templates)
        with ring.seal(a, ring.joined) as sealed:
            if a.piece:
                stream.update(sealed[:n])
            for i, lo, hi, _, _ in owned:
                if i in SLOTS:
                    split_hash.update(sealed[lo:hi])
            cold.writer._copy(sealed, owned, dst, f, [])
    if (pending or prefixes or suffixes or raw_hash.hexdigest() != g.route.lead.raw
            or stream.hexdigest() != g.route.lead.stream or dst != reference.blobs
            or ring.mapped != 72844288 or ring.joined != 2432400):
        raise ValueError("changed source, mapping or destination")
    return ring.digest.hexdigest(), split_hash.hexdigest()


def _save(slot, prefix, pending, templates):
    if type(prefix) is not bytes or len(prefix) != CUT or slot not in SLOTS or slot in pending:
        raise ValueError("unexpected source extent")
    h = sha256()
    _rows(h, prefix, 0, templates)
    # Only private SHA chaining state at a block boundary and the approved
    # source lease survive. No slot bytes, view or worker bank spans the gap.
    pending[slot] = (slot, 1, 11, 48+SLOTS.index(slot), CUT, h)


class Sources(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.g = permit()
        cls.q, cls.report = plan(cls.g)

    def test_full_replay(self):
        self.assertEqual(self.report, dict(
            lead=59839246, first=59839246, live=59910496, mesh=59910496,
            screen=[56763232, 59835840], total=1000641568, prefix=1650,
            mandatory=1437, writer=2364, extend=1046, peak=1609984282,
            mapped=72844288, decoded=235876864, work=240235008))
        self.assertEqual(verify(self.g, self.q), (
            "65a90b83e6a9a6dec8c6e691b5295b446a8ea9e98138915ffecd5defe60778ab",
            "b7c2ba3a8b504c1afa7024779824ef13b645dd81092a3cf6b3538a1da0a76345"))
        self.assertEqual((BOOK, CUT, CUT % w.LEAF), (32512, 393216, 0))
        self.assertEqual([x.cleared for x in self.q.polls[:3]], [(601, 602, 605), (603,), (604, 601)])
        self.assertEqual((self.q.trace.displays[0].asset.ready, self.q.trace.displays[24].asset.ready),
                         (22000, 821369))
        self.assertEqual(lead._price(self.q.trace.old, 1, ui.PAGE+s.MANDATORY)["peak"], 1595861274)
        self.assertEqual(self.report["total"]-918033440, 105*s.MANDATORY+2*ui.PAGE)

    def test_authority_and_missed_appointments(self):
        g = self.g
        self.assertRaises(ValueError, cold.plan, g.route)
        for change in (dict(checks=g.checks[::-1]), dict(leaf_reopen=False),
                       dict(route=g.route._replace(screen=cold.permit().screen)),
                       dict(route=g.route._replace(lead=g.route.lead._replace(unissued=False))),
                       dict(mandatory=(601, 1, 11, s.MANDATORY)), dict(parallel_poll=False),
                       dict(maps=g.maps[1:]), dict(maps=(g.maps[-1],)*4),
                       dict(maps=(*g.maps[:3], (602, 1, 11, 0, m.STAGE)))):
            self.assertRaises(ValueError, plan, g._replace(**change))
        base = cold.plan(cold.permit())
        self.assertRaises(BufferError, verify, g, base)
        self.assertEqual(base.polls[2].submit-base.polls[2].ready-ui.MANDATORY_READ, -699)
        self.assertEqual(self.report["lead"]+s.MIB-s.LIMIT, 887822)
        self.assertEqual(self.report["mesh"]+CUT-s.LIMIT, 303712)
        for banks, margin in ((2, 6117094), (3, -944410)):
            self.assertEqual(lead._price(self.q.trace.old, banks, ui.PAGE+3*s.MANDATORY)["margin"], margin)
        # Another external ledger pair on all 13 checkpoint dates.
        active = (*EARLY, *range(48, 57), 71, 72)
        extra = [d.charged+g.route.lead.other[d.frame]+2*lead.BOOK*(d.frame in active)
                 for d in self.q.trace.displays]
        self.assertEqual((sum(extra)-sum(g.route.lead.other), max(extra)), (1001493536, 59976032))
        self.assertEqual((s.LIMIT-max(extra))//w.PAGE, 1)
        # One prefix per noncarrier pair, full-slot debit on completion.
        # Every larger whole-row, whole-leaf cut would overfill the only
        # two early dates with spare decoded capacity.
        larger = next(i for i in range(CUT+w.LEAF, m.g.WIDE, w.LEAF) if i % 6144 == 0)
        spare = sum(w.GROUP-d.asset.decoded for d in base.trace.displays[:48])
        self.assertEqual((larger, spare), (589824, 4194304))
        self.assertGreater(larger*len(SLOTS), spare)

    def test_relaxing_row_alignment_cannot_buy_a_leaf_under_serial_book_stress(self):
        # A relaxation permits a split *within* a wide row, retaining
        # whole-leaf authentication and the same 62 early placements.
        base = cold.plan(cold.permit())
        free = {d.frame: (w.GROUP-d.asset.decoded)//w.LEAF
                for d in base.trace.displays[:48] if d.asset.decoded < w.GROUP}
        self.assertEqual(free, {0: 32, 24: 32})
        raw = {d.charged+self.g.route.lead.other[d.frame]+CUT
               for d in self.q.trace.displays[48:57]}
        self.assertEqual(raw, {60303712})
        available = (lead.BOOK-30080-ui.CHECKPOINT.size)//256
        self.assertEqual(available, 10)
        # Eight leaves each already exceed aggregate capacity. For a
        # minimum of seven, dropping any surplus is always favorable.
        self.assertGreater(8*len(SLOTS), sum(free.values()))
        # Merge slices per date and pair, ignore poll dependencies and
        # minimize the first date's serial service, even granting seven
        # leaves on every pair with no added partial-row processing cost.
        states = {(0, 0): 0}
        for _ in SLOTS:
            best = {}
            for (used, checkpoints), cost in states.items():
                for n in range(8):
                    key = used+n, checkpoints+(n > 0)+(n < 7)
                    if key[0] > free[0] or key[1] > available:
                        continue
                    trial = cost + (cap.setup+s._us(n*w.LEAF, cap.source) if n else 0)
                    best[key] = min(trial, best.get(key, trial))
            states = best
        fastest = min((cost, used, checkpoints) for (used, checkpoints), cost in states.items()
                      if 7*len(SLOTS)-used <= free[24])
        self.assertEqual(fastest, (13558, 31, 10))
        first = self.q.trace.displays[0].asset
        earliest = (cold.OPEN+fastest[0]+cap.setup+s._us(m.g.SLOT, cap.source)
                    +s._us(first.mesh, cap.stage)+cold.RECORD)
        self.assertEqual((earliest, earliest+cold.RECORD-first.submitted), (24870, 66))
        self.assertEqual((raw.pop()-7*w.LEAF, self.report["mesh"]), (59844960, 59910496))
        # The existing cut keeps its serial margin, including the second
        # ledger transfer, even at the shortest original writer window.
        self.assertGreater(self.report["writer"], cold.RECORD)

    def test_three_hot_banks_cannot_hold_three_mandatory_sources(self):
        self.assertEqual(s.MANDATORY, 48*w.PAGE)
        # Two more independent sources need 96 pages. Three banks leave room for 38.
        expected = {0: (628454, 72), 38: (5862, 72), 39: (-10522, 68),
                    48: (-157978, 68), 96: (-944410, 68)}
        for pages, row in expected.items():
            quote = lead._price(self.q.trace.old, 3, ui.PAGE+s.MANDATORY+pages*w.PAGE)
            self.assertEqual((quote["margin"], quote["fit"]), row)

    def test_neither_missing_prefix_nor_stale_hash_can_supply_a_slot(self):
        templates = tuple(m.t._row_templates())
        indices, draws = m.roster()
        raw = b"".join((indices[62].wide, *(x.data for x in draws[62].streams), p.split._tail(62)))
        states = {}
        for bad in (raw[:CUT-1], b"\xff"+raw[1:CUT], raw[:CUT-1]+b"\xff"):
            self.assertRaises(ValueError, _save, 62, bad, states, templates)
        _save(62, raw[:CUT], states, templates)
        good = states[62]
        dst = bytearray(33024)
        for state in ((64, *good[1:]), (62, 2, *good[2:]), (62, 1, 10, *good[3:]),
                      (*good[:3], 49, *good[4:]), (*good[:4], 0, good[5])):
            self.assertRaises(ValueError, _consume, 62, 48, state, raw[CUT:], dst, templates)
        for bad in (raw, raw[CUT+1:], b"\xff"+raw[CUT+1:]):
            self.assertRaises(ValueError, _consume, 62, 48, good, bad, dst, templates)
        self.assertNotEqual(_consume(62, 48, (*good[:5], sha256()), raw[CUT:], dst, templates),
                            sha256(raw).digest())


if __name__ == "__main__":
    if sys.argv[1:] == ["--report"]:
        grant = permit()
        ticket, report = plan(grant)
        print(json.dumps(dict(report, proof=verify(grant, ticket))))
    else:
        unittest.main()
