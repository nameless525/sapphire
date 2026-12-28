"""WG01. Two immutable G2 buffers on a fresh WD01-derived calendar.

Choose one fixed partition before issue. All synthetic approvals, CPython
readbacks and reference replays are offline. No runtime or device credit.
"""
from contextlib import contextmanager
from functools import lru_cache
from hashlib import sha256
import json
import os
from pathlib import Path
from struct import Struct
import sys
from tempfile import TemporaryDirectory
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_transfer_screen as wd
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_transfer_screen as wd


wc, lead, s, PAGE = wd.wc, wd.lead, wd.s, wd.PAGE
m, p, writer = wc.m, lead.planes, lead.ring.writer
GUARD = wd.wr.GUARD
# Independent commitments to both immutable objects followed by the narrow
# list, and to the ordered 80 little-endian triples. No runtime partitioner.
ROOTS = {
    3: ("76463f5d9a4ecc5763e045a4ac23e4daa9e34d69d14c224177f3477b12f6b8e1",
        "b5401bba1d742d5dee64cda8bd28eb50857d864ad417892858d287225d289c2b"),
    5: ("ea87d8978a4379e7c6077a6890a6e0db47024219299699e6d878646d08b65489",
        "91a10d1ba2cb742573e13ac7145143ebfba9aaac1d0cf24483e7504b001f0b2f"),
}
HEADER = Struct("<4sI5Q3I3I6I6I3I3I32s32s32sI12x")
EVENT = Struct("<10Q32s144x")
DATES = ((2, 3, 115822, 119636), (0, 45, 1516329, 1520143),
         (1, 57, 1912899, 1916713))


class Grant(NamedTuple):
    package: wd.Package
    cut: int
    resident: bool
    record: bytes


def _layout(cut):
    if type(cut) is not int or cut not in ROOTS:
        raise ValueError("unapproved split")
    sizes, offsets = [p.SURFACE, p.SURFACE, p.NARROW], []
    for slab, n in enumerate(p.BATCHES):
        owner = int(slab >= cut)
        offsets.append(sizes[owner])
        sizes[owner] += p.DIRECTORY+n*p.TAIL
    if sum(sizes) != m.GRID_BYTES-4*p.SURFACE or any(n % PAGE for n in sizes):
        raise BufferError("changed physical layout")
    return tuple(sizes), tuple(offsets)


@lru_cache(maxsize=16)
def _wd_permit_cached(package):
    return wd.permit(package)


@lru_cache(maxsize=16)
def _wd_plan_cached(recipe, cache, retained):
    return wd.plan(recipe, cache=cache, retained=retained)


@lru_cache(maxsize=16)
def _wd_evidence_cached(recipe):
    return wd.evidence(recipe)


@lru_cache(maxsize=16)
def _wd_src_verify_cached(sources):
    return wd.src.verify(sources, wd.src.plan(sources)[0])


@lru_cache(maxsize=1)
def _original_early_oracle():
    """Immutable logical early packing oracle (pure constant across all cuts/tests)."""
    original = p._pack("early", p.calendar("early"), *m.roster())
    joined = p._join("early", original)
    decoded = tuple(
        p._decode(joined[p.LOCATIONS[slot][0]], original.bindings[slot], slot, original.draws[slot])
        for slot in range(len(p.LOCATIONS))
    )
    return joined, decoded


def permit(package, cut, *, resident=False):
    """A new approval binds the exact screen recipe, storage and reader."""
    sizes, offsets = _layout(cut)
    if type(resident) is not bool:
        raise ValueError("unknown descriptor source")
    recipe = _wd_permit_cached(package)
    # The pre-issue terms fix epoch, generation, layout and all dates.
    starts = (0, 366667 if cut == 3 else 1433334, 0)
    seals = (365734 if cut == 3 else 1432400, 1899067, 32400)
    switches = (1765734, 1932400, 1965734, 2432400, 3032400, 3499067)
    h = HEADER.pack(b"WG01", 1, 11, 7, cut, lead.END, 64512, 903, 904, 905,
                    *sizes, *offsets, *switches, *starts, *seals,
                    sha256(recipe.record).digest(), *map(bytes.fromhex, ROOTS[cut]), resident)
    return Grant(package, cut, resident, h)


def _check(g):
    if (type(g) is not Grant or len(g) != len(Grant._fields)
            or not s._same(g, permit(g.package, g.cut, resident=g.resident))):
        raise ValueError("foreign or changed approval")


def evidence(g):
    """Synthetic successful observations. The existing descriptor needs a
    prior immutable lease on these precise bytes in the paid routing object.
    Never infer that lease from later content, or prewrite a close receipt.
    """
    _check(g)
    prior = (902, 1, 11, 64512, 64768, 0, lead.END, False, g.record) if g.resident else None
    fields = HEADER.unpack(g.record)
    chain = [g.record]
    for owner, f, start, finish in DATES:
        chain.append(EVENT.pack(903+owner, 1, 11, fields[10+owner], fields[28+owner],
                                f, start, finish, lead.END, 1, sha256(chain[-1]).digest()))
    return prior, tuple(chain), _wd_evidence_cached(_wd_permit_cached(g.package))


def _lifetime(q, cut):
    """Require whole-object retirement of writes before ANY logical reader.

    q.allocated retains the six logical starts for comparison. The physical
    schedule must fully fund all three objects at the earlier dates below.
    """
    spans = [[] for _ in range(6)]
    for display in q.trace.displays[:m.FRAMES]:
        a = display.asset
        for slot in range(a.first, a.first+a.count):
            spans[s.SLABS[slot]].append((lead.ring._begin(a), a.remapped))
    if tuple(min(row)[0] for row in spans) != q.allocated:
        raise BufferError("changed allocation date")
    starts = (q.allocated[0], q.allocated[cut], q.allocated[0])
    seals = (max(t for row in spans[:cut] for _, t in row),
             max(t for row in spans[cut:] for _, t in row), spans[0][0][1])
    visible = q.trace.switches
    first = (min(visible[:cut]), min(visible[cut:]), min(visible))
    if (any(not a < b < c <= lead.END for a, b, c in zip(starts, seals, first))
            or any(old.released <= lead.END for old in q.trace.old)
            or len(q.trace.old) != 80):
        raise BufferError("active writer at switch or unpriced release")
    return starts, seals, first


def _price(q, cut, *, alignment=PAGE, extra=0, pressure=GUARD, banks=wc.wr.HOT_BANKS):
    """Rebuild every placement. Hold all 80 old slots at every allocation."""
    if (type(alignment) is not int or alignment < PAGE or alignment & (alignment-1)
            or type(extra) is not int or not 0 <= extra < 2**64
            or type(pressure) is not int or not 0 <= pressure <= GUARD):
        raise ValueError("invalid charge")
    sizes, _ = _layout(cut)
    charged = tuple(wd.w.ceil_div(n, alignment)*alignment for n in sizes)
    floor = lead.grid.floor.charges(banks)
    recipe = m.r.Route("grid", (80, 80, 6), "window", "fixed", pins=2)
    cost = m.r.JOINT+m.RAW+floor["total_addition"]+2*PAGE+3*s.MANDATORY+extra
    rows = m.priced_rows(recipe, extra=cost, pressure=pressure)
    # Reverse the former six private-plane destinations once. Add the
    # complete physical allocations, including future directories, up front.
    prior = p.NARROW+80*m.STRIDE+6*p.SURFACE
    base = tuple(r._replace(peak=r.peak+(2-r.old)*floor["native_output"]
                            +80*m.g.SLOT-prior) for r in rows)

    def at(n):
        placements = tuple(r._replace(peak=r.peak+n) for r in base)
        if (len(placements) != 288 or sum(r.tier_ok and r.geometry_ok for r in placements) != 72
                or any(r.fits for r in placements if not (r.tier_ok and r.geometry_ok))):
            raise BufferError("changed eligibility")
        return m.r.summary(placements)

    control = at(m.GRID_BYTES)
    if control != wc._price(q, extra, pressure, banks):
        raise BufferError("unmatched WD01 placement")
    return dict(control=control, first=at(charged[0]+charged[2]), loading=at(sum(charged)),
                rounded=charged, padding=sum(charged)-sum(sizes))


def _closures(q, seals, first):
    # Each new dispatch pays setup, completion poll, a full ledger pair,
    # routing page pair and 20 us to check the terminal evidence.
    duration = (wd.cap.setup+wd.cap.remap+wc.cold.RECORD
                +2*s._us(PAGE, wd.cap.source)+20)
    margins = []
    for owner, f, start, end in DATES:
        poll, row = q.polls[f], q.trace.displays[f].asset
        ready = row.ready if row else wc.EVENT.unpack(wc.receipts()[1])[5]
        limit = min(poll.submit, row.proof.pinned) if row else poll.submit
        if (max(ready, poll.ready) != start or start+duration != end
                or not seals[owner] < start < end < first[owner] or end > limit
                or q.polls[f-1].retired >= start):
            raise BufferError("late or unproven close")
        margins.append(limit-end)
    return tuple(margins)


def plan(g, *, competing=0, cache=(), retained=(), banks=wc.wr.HOT_BANKS, **charges):
    _check(g)
    wc.wr._admit_banks(banks)
    if type(competing) is not int or not 0 <= competing < 2**64:
        raise ValueError("invalid routing claim")
    recipe = _wd_permit_cached(g.package)
    base, old = (_wd_plan_cached(recipe, cache, retained)
                 if isinstance(cache, tuple) and isinstance(retained, tuple)
                 else wd.plan(recipe, cache=cache, retained=retained))
    starts, seals, first = _lifetime(base, g.cut)
    used = old["used"]+len(g.record)+len(DATES)*EVENT.size
    if (old["used"] != 64512 or len(g.record) != 256 or used+competing > wc.META
            or HEADER.unpack(g.record)[19:31] != (*base.trace.switches, *starts, *seals)):
        raise BufferError("unfunded or changed approval dates")
    # Initialize the approval and read it back in WC02's opening dispatch.
    # Charge a full page each way. Only the independently leased resident
    # descriptor omits initialization. Preserve all prefix work, submissions,
    # deadlines and every later writer appointment.
    pages = 1 if g.resident else 2
    delta = pages*s._us(PAGE, wd.cap.source)
    d = base.trace.displays[0]
    a = d.asset._replace(ready=d.asset.ready+delta)
    rows = list(base.trace.displays)
    rows[0] = d._replace(asset=a, charged=d.charged+pages*PAGE)
    close_cost = 2*(PAGE+lead.BOOK)
    for _, f, _, _ in DATES:
        rows[f] = rows[f]._replace(charged=rows[f].charged+close_cost)
    writers = tuple((i, lo, hi, begin+delta, end+delta)
                    for i, lo, hi, begin, end in base.writer[0])
    trace = base.trace._replace(displays=tuple(rows))
    q = base._replace(trace=trace, writer=(writers, *base.writer[1:]))
    route = recipe.sources.route
    margins = _closures(q, seals, first)
    calendar = wc.cold._margins(route, q)
    added = pages*PAGE+len(DATES)*close_cost
    stressed = tuple(d.charged+n+2*lead.BOOK*(d.frame in (*wd.src.EARLY, *range(48, 57), 71, 72))
                     for d, n in zip(rows, route.lead.other))
    price = _price(q, g.cut, banks=banks, **charges)
    if (calendar["writer"] < 0 or max(calendar["lead"], calendar["live"]) > s.LIMIT
            or calendar["total"] != old["calendar"]["total"]+added
            or price["loading"]["fit"] != 72):
        raise BufferError("late or unfunded offer")
    return q, dict(price=price, starts=starts, seals=seals, first_switch=first,
                   switches=trace.switches, used=used, calendar=calendar,
                   closures=DATES, margins=margins, stress=max(stressed),
                   stress_fits=max(stressed) <= s.LIMIT,
                   stress_total=sum(stressed)-sum(route.lead.other))


class _Ring(lead.ring._Ring):
    """Observe the actual sealed WC02 writes. Freeze each destination once."""
    def __init__(self, q, cut, records):
        super().__init__()
        self.q, self.cut = q, cut
        self.starts, self.seals, _ = _lifetime(q, cut)
        self.sizes, self.offsets = _layout(cut)
        self.objects = [None]*3
        self.spans = [[], [], []]
        self.skipped = []
        self.bindings = []
        self.records, self.closed = records, []
        # Only the last 1,024 routing bytes belong to this approval. Never
        # use an unfilled receipt slot as scratch or publish it in advance.
        self.tail = bytearray(wc.META-64512)
        self.tail[:HEADER.size] = records[0]

    def close(self, frame):
        for index, (owner, date, start, end) in enumerate(DATES):
            if frame == date:
                if len(self.closed) != index or owner in self.closed:
                    raise BufferError("duplicate or out-of-order close")
                obj = self.objects[owner]
                pos = HEADER.size+index*EVENT.size
                prior = self.tail[pos-EVENT.size:pos]
                if type(obj) is not bytes or len(obj) != self.sizes[owner]:
                    raise BufferError("missing immutable destination")
                record = EVENT.pack(903+owner, 1, 11, len(obj), self.seals[owner], frame,
                                    start, end, lead.END, 1, sha256(prior).digest())
                if record != self.records[index+1]:
                    raise BufferError("changed close evidence")
                self.tail[pos:pos+EVENT.size] = record
                self.closed.append(owner)

    @contextmanager
    def seal(self, row, ready):
        with super().seal(row, ready) as sealed:
            yield sealed  # WC02 first checks every staged span, even omitted copies
            if row.frame < m.FRAMES:
                self.close(row.frame)
                self._copy(row, sealed)
        for owner, end in enumerate(self.seals):
            if end == row.remapped:
                cursor = 0
                for start, stop in sorted(self.spans[owner]):
                    if start != cursor:
                        raise BufferError("destination hole or overlap")
                    cursor = stop
                if cursor != self.sizes[owner]:
                    raise BufferError("incomplete destination")
                self.objects[owner] = bytes(self.objects[owner])

    def _copy(self, row, sealed):
        if not sealed.readonly or not s._same(row, self.q.trace.displays[row.frame].asset):
            raise BufferError("unsealed or substituted staging")
        for owner, date in enumerate(self.starts):
            if date == lead.ring._begin(row):
                if self.objects[owner] is not None:
                    raise BufferError("duplicate allocation")
                self.objects[owner] = bytearray(self.sizes[owner])
        for slot, cursor, end, _, _ in self.q.writer[row.frame]:
            slab, local = p.LOCATIONS[slot]
            owner = int(slab >= self.cut)
            directory = self.offsets[slab]
            c = directory+local*p.RECORD_SIZE
            self.bindings.append((owner, p.BASES.pack(p.TAG | c, c+4, 0)))
            for dest, pos, n in writer._ranges(slot):
                target = 2 if dest == 6 else owner
                obj = self.objects[target]
                if (type(obj) is not bytearray or row.remapped > self.seals[target]
                        or cursor+n > end or end > len(sealed)):
                    raise BufferError("late or unowned copy")
                data = sealed[cursor:cursor+n]
                if dest != 6 and not pos and slab not in (0, self.cut):
                    # Independent offline evidence only. A live reader must
                    # have signed equality and recheck all original hashes.
                    if n != p.SURFACE or data != obj[:p.SURFACE]:
                        raise ValueError("changed omitted carrier")
                    self.skipped.append((row.frame, slot, cursor, cursor+n))
                else:
                    off = pos if dest == 6 or not pos else directory+pos-p.SURFACE
                    if not 0 <= off < off+n <= len(obj) or (cursor | off | n) % 256:
                        raise BufferError("bad destination span")
                    obj[off:off+n] = data
                    self.spans[target].append((off, off+n))
                cursor += n
            if cursor != end:
                raise BufferError("incomplete aperture")


def _readback(cut, objects, bindings):
    """Reconstruct the six logical slabs and independently follow physical bases."""
    sizes, offsets = _layout(cut)
    if (type(objects) is not tuple or len(objects) != 3
            or any(type(b) is not bytes or len(b) != n for b, n in zip(objects, sizes))
            or type(bindings) is not tuple or len(bindings) != 80):
        raise ValueError("missing or mutable physical image")
    logical = []
    for slab, directory in enumerate(offsets):
        obj = objects[int(slab >= cut)]
        end = directory+p.DIRECTORY+p.TAIL*p.BATCHES[slab]
        logical.append(obj[:p.SURFACE]+obj[directory:end])
    digest = sha256()
    for slot, (slab, local) in enumerate(p.LOCATIONS):
        binding = bindings[slot]
        if (type(binding) is not tuple or len(binding) != 2
                or type(binding[0]) is not int or binding[0] != int(slab >= cut)
                or type(binding[1]) is not bytes or len(binding[1]) != p.BASES.size):
            raise ValueError("wrong physical owner")
        owner, packed = binding
        a, b, surface = p.BASES.unpack(packed)
        c = offsets[slab]+local*p.RECORD_SIZE
        if (a, b, surface) != (p.TAG | c, c+4, 0) or not c < c+p.RECORD_SIZE <= sizes[owner]:
            raise ValueError("bad relocated base")
        digest.update(packed)
    # This independent oracle uses the original logical packing order only.
    # Its calendar is never a source of writer or publication permissions.
    joined_early, decoded_early = _original_early_oracle()
    if (*logical, objects[2]) != joined_early:
        raise ValueError("changed logical surface, record, tail or index")
    for slot, (owner, packed) in enumerate(bindings):
        obj = objects[owner]
        a, b, surface = p.BASES.unpack(packed)
        # Same two constant loads and vertex plane at byte zero. Full equality
        # of decoder inputs covers every vertex and LOD, including padding.
        actual = (int.from_bytes(obj[a & ~p.TAG:b], "little"),
                  p.WORDS.unpack_from(obj, b), obj[surface:surface+p.SURFACE])
        if actual != decoded_early[slot]:
            raise ValueError("changed tagged fetch")
    roots = sha256(b"".join(objects)).hexdigest(), digest.hexdigest()
    if roots != ROOTS[cut] or sha256(b"".join(logical)).digest() != lead.grid.SLAB_DIGEST:
        raise ValueError("unapproved destination")
    return roots


def verify(g, q, observed, **charges):
    """Exercise the actual mesh, cold file and reader paths on this offer."""
    approved, out = plan(g, **charges)
    if not s._same(q, approved) or not s._same(observed, evidence(g)):
        raise ValueError("changed calendar or descriptor")
    # Use the signed WD01 recipe as a byte oracle. Its downstream events and
    # appointments, including the final mesh close, must all be unchanged.
    recipe = _wd_permit_cached(g.package)
    base = _wd_plan_cached(recipe, (), ())[0]
    load = wd._Load(recipe, base, observed[2])
    ring = _Ring(q, g.cut, observed[1])
    split = wc._mesh(q, ring, load.work)
    load.work.scrub(2)
    ring.close(57)
    if ring.closed != [2, 0, 1] or ring.tail != b"".join(observed[1]):
        raise BufferError("missing destination closure")
    roots = _readback(g.cut, tuple(ring.objects), tuple(ring.bindings))
    load.load(g.package, live=recipe)
    final = load.finish(load.work, ring, live=recipe, events=q.screen)
    proof = ring.digest.hexdigest(), split
    if proof != _wd_src_verify_cached(recipe.sources):
        raise ValueError("changed raw staging")
    return dict(out, proof=proof, final=final, roots=roots, copies=tuple(map(len, ring.spans)),
                skipped=tuple(ring.skipped), directories=ring.offsets, sizes=ring.sizes)


def _report_for_package(package):
    # Pre-warm pure shared caches once before executing both cuts and modes.
    recipe = _wd_permit_cached(package)
    _wd_plan_cached(recipe, (), ())
    _wd_evidence_cached(recipe)
    _original_early_oracle()
    _wd_src_verify_cached(recipe.sources)
    jobs = []
    for cut in ROOTS:
        g = permit(package, cut)
        q = plan(g)[0]
        r = permit(package, cut, resident=True)
        rq = plan(r)[0]
        jobs.append((cut, g, q, r, rq))

    use_fork = (
        not os.environ.get("SAPPHIRE_WORKER_NESTED")
        and os.name == "posix"
        and hasattr(os, "fork")
        and (os.cpu_count() or 1) >= 4
    )
    if use_fork:
        import threading
        use_fork = threading.active_count() == 1

    if use_fork:
        import pickle
        work_items = []
        for cut, g, q, r, rq in jobs:
            work_items.append((cut, False, g, q))
            work_items.append((cut, True, r, rq))
        children = []
        outputs = {}
        try:
            for idx, (cut, is_res, grant, sched) in enumerate(work_items[1:], 1):
                r_fd, w_fd = os.pipe()
                try:
                    pid = os.fork()
                except BaseException:
                    os.close(r_fd)
                    os.close(w_fd)
                    raise
                if pid == 0:
                    os.close(r_fd)
                    for _, _, _, prev_r in children:
                        os.close(prev_r)
                    try:
                        try:
                            res = verify(grant, sched, evidence(grant))
                            payload = pickle.dumps((True, res), protocol=pickle.HIGHEST_PROTOCOL)
                        except BaseException as exc:
                            payload = pickle.dumps((False, exc), protocol=pickle.HIGHEST_PROTOCOL)
                        view = memoryview(payload)
                        while view:
                            written = os.write(w_fd, view)
                            view = view[written:]
                    except BaseException:
                        pass
                    finally:
                        os.close(w_fd)
                        os._exit(0)
                os.close(w_fd)
                children.append((cut, is_res, pid, r_fd))
            c0, res0, g0, q0 = work_items[0]
            outputs[(c0, res0)] = verify(g0, q0, evidence(g0))
            first_err = None
            for i, (cut, is_res, pid, r_fd) in enumerate(children):
                chunks = []
                try:
                    while True:
                        part = os.read(r_fd, 65536)
                        if not part:
                            break
                        chunks.append(part)
                finally:
                    os.close(r_fd)
                    children[i] = (cut, is_res, pid, None)
                    os.waitpid(pid, 0)
                    children[i] = (cut, is_res, None, None)
                raw_payload = b"".join(chunks)
                if first_err is None:
                    if not raw_payload:
                        first_err = RuntimeError(f"fork worker exited without payload for {(cut, is_res)}")
                    else:
                        ok, val = pickle.loads(raw_payload)
                        if ok:
                            outputs[(cut, is_res)] = val
                        else:
                            first_err = val
            if first_err is not None:
                raise first_err
        finally:
            for _, _, _, r_fd in children:
                if r_fd is not None:
                    try:
                        os.close(r_fd)
                    except OSError:
                        pass
            for _, _, pid, _ in children:
                if pid is not None:
                    try:
                        os.waitpid(pid, 0)
                    except ChildProcessError:
                        pass
        result = {}
        for cut, _, q, _, _ in jobs:
            entry = outputs[(cut, False)]
            entry["resident"] = outputs[(cut, True)]
            entry["held"] = {n*PAGE: _price(q, cut, alignment=n*PAGE, extra=wd.N)["loading"]
                             for n in (1, 4, 8, 16, 32)}
            result[cut] = entry
        return result

    result = {}
    for cut, g, q, r, rq in jobs:
        result[cut] = verify(g, q, evidence(g))
        result[cut]["resident"] = verify(r, rq, evidence(r))
        result[cut]["held"] = {n*PAGE: _price(q, cut, alignment=n*PAGE, extra=wd.N)["loading"]
                               for n in (1, 4, 8, 16, 32)}
    return result


def report(package=None):
    if package is not None:
        return _report_for_package(package)
    with TemporaryDirectory() as folder:
        return _report_for_package(wd._cook(folder))


class CoalescedGrid(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        directory = TemporaryDirectory()
        cls.addClassCleanup(directory.cleanup)
        cls.g = permit(wd._cook(directory.name), 3)
        cls.q, cls.out = plan(cls.g)

    def test_both_partitions_and_descriptor_sources(self):
        for cut, out in report(self.g.package).items():
            self.assertEqual(out["sizes"], ((770048, 2473984, 638976) if cut == 3 else
                                            (2179072, 1064960, 638976)))
            self.assertEqual(out["copies"], (32, 136, 1) if cut == 3 else (118, 50, 1))
            self.assertEqual(sum(out["sizes"]), 3883008)
            self.assertEqual(out["roots"], ROOTS[cut])
            self.assertEqual(out["proof"], (
                "65a90b83e6a9a6dec8c6e691b5295b446a8ea9e98138915ffecd5defe60778ab",
                "b7c2ba3a8b504c1afa7024779824ef13b645dd81092a3cf6b3538a1da0a76345"))
            self.assertEqual(out["final"], "1c50547949a03f246c9c374e3eeb4b51a6c92ad05cb9e2e1c8f34fd245b6c74f")
            self.assertEqual(tuple((f, i) for f, i, _, _ in out["skipped"]),
                             ((6, 8), (10, 13), (27, 34), (45, 58)) if cut == 3 else
                             ((6, 8), (10, 13), (12, 15), (27, 34)))
            cold = out["calendar"]
            self.assertEqual(cold, dict(lead=59937550, first=59937550, live=59910496,
                                        total=1007260704, mapped=72844288, decoded=235876864,
                                        prefix=1650, mandatory=1437, writer=1206))
            resident = out["resident"]
            for field in ("roots", "copies", "proof", "final", "switches", "skipped", "price"):
                self.assertEqual(resident[field], out[field])
            self.assertEqual(resident["calendar"], dict(cold, lead=59921166, first=59921166,
                                                         total=1007244320, writer=1255))
            self.assertEqual((out["stress"]-s.LIMIT, out["stress_total"]), (3086, 1008112672))
            self.assertEqual((s.LIMIT-resident["stress"], resident["stress_total"]), (13298, 1008096288))
            self.assertFalse(out["stress_fits"])
            self.assertTrue(resident["stress_fits"])
            self.assertLess(resident["calendar"]["writer"], wd.cap.setup)
            self.assertGreater(resident["calendar"]["first"]+out["sizes"][0], s.LIMIT)
            self.assertEqual(out["margins"], (4097, 3590, 5287))
            self.assertEqual(out["used"], wc.META)
            price = out["price"]
            self.assertEqual(price["first"]["peak"], 1600858394 if cut == 3 else 1602267418)
            self.assertEqual(price["control"]["peak"], 1604380954)
            self.assertEqual(price["loading"]["peak"], 1603332378)
            self.assertEqual(price["loading"]["margin"], 7280358)
            for row in (price["first"], price["loading"], price["control"]):
                self.assertEqual((row["controls"], row["eligible"], row["fit"], row["comfortable"]),
                                 (288, 72, 72, 0))
            self.assertEqual(tuple(v["margin"] for v in out["held"].values()),
                             (6461158, 6412006, 6412006, 6149862, 5625574) if cut == 3 else
                             (6461158, 6346470, 6280934, 5887718, 5101286))
            self.assertEqual(tuple(v["fit"] for v in out["held"].values()), (72,)*5)
            # A third bank alone still fits. With the independent screen it does not.
            for extra, row in ((0, (1610393882, 218854, 72)), (wd.N, (1611213082, -600346, 68))):
                third = _price(self.q, cut, extra=extra, banks=3)
                self.assertEqual(third["first"]["peak"]-extra, 1607919898 if cut == 3 else 1609328922)
                self.assertEqual(tuple(third["loading"][k] for k in ("peak", "margin", "fit")), row)

    def test_authority_and_chained_closures(self):
        g, q = self.g, self.q
        old = wd.permit(g.package)
        resident = permit(g.package, 3, resident=True)
        other = permit(g.package, 5)
        for foreign in (old, g._replace(cut=True), g._replace(cut=4), g._replace(cut=5),
                        g._replace(record=bytearray(g.record)), g._replace(record=old.record),
                        g._replace(resident=True), g._replace(record=p._edit(g.record, 255))):
            self.assertRaises(ValueError, plan, foreign)
        self.assertRaises(ValueError, wd.plan, g)
        prior, chain, downstream = evidence(g)
        for bad in (wd.evidence(old), evidence(other), evidence(resident),
                    (prior, chain[:-1], downstream), (prior, chain[::-1], downstream),
                    (prior, chain, p._replace(downstream, 3, downstream[3][::-1]))):
            self.assertRaises(ValueError, verify, g, q, bad)
        for i, raw in enumerate(chain):
            self.assertRaises(ValueError, verify, g, q,
                              (prior, p._replace(chain, i, p._edit(raw, 40)), downstream))
        rq = plan(resident)[0]
        lease, records, downstream = evidence(resident)
        for wrong in (None, p._replace(lease, 6, lead.END-1), p._replace(lease, 7, True)):
            self.assertRaises(ValueError, verify, resident, rq, (wrong, records, downstream))
        self.assertRaises(ValueError, verify, g, rq, evidence(g))
        self.assertRaises(ValueError, verify, g, wd.plan(old)[0], evidence(g))

    def test_full_backing_boundaries(self):
        g = self.g
        for charges in (dict(competing=1), dict(cache=(41*PAGE+1,)), dict(extra=7280359),
                        dict(pressure=1603332377), dict(extra=wd.N+6149863, alignment=16*PAGE),
                        dict(banks=3)):
            self.assertRaises(BufferError, plan, g, **charges)
        for charges in (dict(competing=True), dict(extra=-1), dict(alignment=3*PAGE),
                        dict(pressure=GUARD+1)):
            self.assertRaises(ValueError, plan, g, **charges)
        q, out = plan(g, extra=wd.N+6149862, alignment=16*PAGE, cache=(40*PAGE,), retained=(1,))
        self.assertEqual(out["price"]["loading"]["margin"], 0)
        self.assertEqual(q, self.q)
        self.assertRaises(BufferError, plan, permit(g.package, 5), extra=wd.N+6149862,
                          alignment=16*PAGE)
        self.assertEqual(wd.plan(wd.permit(g.package), extra=wd.N+5412582)[1]["price"]["margin"], 0)
        self.assertRaises(BufferError, wd.plan, wd.permit(g.package), extra=wd.N+5412583)

    def test_original_switches_and_strict_closure(self):
        q, out = self.q, self.out
        base = wd.plan(wd.permit(self.g.package))[0]
        self.assertEqual(q.writer[1:], base.writer[1:])
        self.assertEqual(q.writer[0][0][-2:], (15580, 23598))
        self.assertEqual(q.trace._replace(displays=base.trace.displays), base.trace)
        self.assertEqual(q._replace(trace=base.trace, writer=base.writer), base)
        for f, (d, old) in enumerate(zip(q.trace.displays, base.trace.displays)):
            debit = 2*PAGE if f == 0 else 98304 if f in (3, 45, 57) else 0
            asset = old.asset if f else old.asset._replace(ready=23794)
            self.assertEqual(d, old._replace(charged=old.charged+debit, asset=asset))
        self.assertEqual(out["seals"][1]-out["switches"][0], 133333)
        self.assertEqual(out["seals"], (365734, 1899067, 32400))
        for owner, f, start, finish in DATES:
            polls = p._replace(q.polls, f, q.polls[f]._replace(submit=finish-1))
            self.assertRaises(BufferError, _closures, q._replace(polls=polls),
                              out["seals"], out["first_switch"])
            self.assertRaises(BufferError, _closures, q, p._replace(out["seals"], owner, start),
                              out["first_switch"])
            self.assertRaises(BufferError, _closures, q, out["seals"],
                              p._replace(out["first_switch"], owner, finish))
        for t in (out["seals"][0], out["seals"][0]-1):
            trace = q.trace._replace(switches=p._replace(q.trace.switches, 0, t))
            self.assertRaises(BufferError, _lifetime, q._replace(trace=trace), 3)

    def test_skipped_copy_still_checked_and_no_late_write(self):
        ring = _Ring(self.q, 3, evidence(self.g)[1])
        row = self.q.trace.displays[6].asset
        ring.objects[0] = bytearray(ring.sizes[0])
        self.assertRaises(BufferError, ring._copy, row, memoryview(bytearray(row.mapping)))
        with memoryview(p._edit(bytes(row.mapping), 33024)) as bad:
            self.assertRaisesRegex(ValueError, "omitted carrier", ring._copy, row, bad)
        self.assertRaises(BufferError, ring.close, 45)
        ring.objects[2] = bytes(p.NARROW)
        ring.close(3)
        self.assertRaises(BufferError, ring.close, 3)
        self.assertRaises(BufferError, ring.close, 45)
        ring.objects[0] = bytes(ring.objects[0])
        with memoryview(bytes(row.mapping)) as view:
            self.assertRaisesRegex(BufferError, "late or unowned", ring._copy, row, view)

    def test_aliases_need_exact_bases_and_immutable_backing(self):
        sizes, offsets = _layout(3)
        objects = tuple(map(bytes, sizes))
        bindings = []
        for slab, local in p.LOCATIONS:
            c = offsets[slab]+local*p.RECORD_SIZE
            bindings.append((int(slab >= 3), p.BASES.pack(c | p.TAG, c+4, 0)))
        bindings = tuple(bindings)
        for obj in (bytearray(objects[0]), memoryview(objects[0]), objects[0][:-1]):
            self.assertRaises(ValueError, _readback, 3, p._replace(objects, 0, obj), bindings)
        for i in (0, 7, 13, 14, 32, 56, 79):
            owner, triple = bindings[i]
            for bad in ((not owner, triple), (1-owner, triple), (owner, bytearray(triple)),
                        *((owner, p._edit(triple, pos)) for pos in (0, 3, 4, 8, 11))):
                self.assertRaises(ValueError, _readback, 3, objects, p._replace(bindings, i, bad))
        self.assertRaisesRegex(ValueError, "changed logical", _readback, 3, objects, bindings)


if __name__ == "__main__":
    if sys.argv[1:] == ["--report"]:
        print(json.dumps(report(), indent=2, sort_keys=True))
    else:
        unittest.main()
