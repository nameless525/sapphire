"""Two fixed ML split-copy trials on one mapped buffer and one issuing queue.

All times in us on a shared clock. Source pins, approvals and successful
receipts here are example inputs. Neither the modeled service times nor a
match with a synthetic trace establish device performance or real authority.
"""
import json
from pathlib import Path
import sys
from typing import NamedTuple, Optional

if __package__:
    from . import m7_transfer as m, test_m7_split_payload as payload
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_transfer as m
    import test_m7_split_payload as payload


w, v, g, MIB = m.w, m.v, m.g, m.MIB
HI0, LIMIT = 52_700_000, 60_000_000
MANDATORY = m.MANDATORY[0]+m.MANDATORY[-1]
SLABS = tuple(j for j, count in enumerate(m.BATCHES) for _ in range(count))
UI = m.Screen(24, "fresh", 800_000, 830_400)


class Permit(NamedTuple):
    kind: str
    epoch: int
    generation: int
    starts: tuple       # approved whole-slab allocation cuts
    carriers: tuple     # source slot of each proven identical plane
    portions: tuple     # ordered destination partitions per group
    screen: m.Screen
    charge_ui: bool
    source_access: bool  # all slots on their actual dates with <=3 pairs
    private_writes: bool
    concurrent_floors: bool
    banks: tuple


class Proof(NamedTuple):
    ordinal: int
    stored_hash: bytes
    output_hash: bytes
    pinned: int
    reread: int
    verified: int       # complete private output, both workers joined


class Frame(NamedTuple):
    frame: int
    epoch: int
    generation: int
    first: int
    count: int
    mesh: int
    ui: int
    decoded: int
    piece: Optional[payload.Piece]
    proof: Optional[Proof]
    ready: int
    submitted: int
    fence: int
    remapped: int
    success: bool

    @property
    def mapping(self):
        return self.mesh + self.ui + (self.piece.end-self.piece.start if self.piece else 0)


def _same(a, b):
    """Reject Python's numeric aliases, mutable views and malformed subrecords."""
    if type(a) is not type(b):
        return False
    if isinstance(b, tuple):
        return len(a) == len(b) and all(_same(x, y) for x, y in zip(a, b))
    return a == b


def permit(kind):
    """Synthetic signed inputs, independent of the replay. No automatic promotion."""
    if type(kind) is not str or kind not in ("early", "fixed"):
        raise ValueError("unknown split calendar")
    starts, _ = m.boundaries(m.timeline())
    early = kind == "early"
    if early:
        starts = (0, 166_667, 300_000, 366_667, *starts[4:])
    carriers = (0, 8, 13, 15, 34, 58) if early else (0, 7, 13, 14, 34, 58)
    parts = payload.pieces(payload.HALVES if early else payload.SHIFTED)
    return Permit(kind, 1, 11, starts, carriers, parts, UI, early, True, True, True, payload.SCRATCH)


def _us(n, rate):
    return w.ceil_div(n*1_000_000, rate)


def _pipeline(packet, service, ordinal, penalty):
    """Authenticate fresh leaves in order. Never overwrite an in-use gather bank."""
    start = ordinal*w.PERIOD
    pinned = start+service.setup_us+_us(packet.stored, service.read)
    reader = decoder = pinned
    banks = [0, 0]
    consumed = fetched = 0
    for i, (size, decoded) in enumerate(packet.sizes):
        consumed += size
        end = min(w.ceil_div(consumed, w.LEAF)*w.LEAF, packet.stored)
        new = end-fetched
        if not (0 < new <= w.LEAF and i*w.LEAF == fetched):
            raise ValueError("not one additional authenticated leaf per frame")
        reader = max(reader, banks[i % 2])+_us(max(new, size), 256*MIB)+penalty
        decoder = max(decoder, reader)+_us(decoded, service.decode)+penalty
        banks[i % 2] = decoder
        fetched = end
    if consumed != fetched or fetched != packet.stored:
        raise ValueError("incomplete reread")
    return Proof(ordinal, packet.stored_hash, packet.output_hash, pinned, reader, decoder)


def _count(frame, kind):
    if frame >= 3*w.GROUPS:
        return 2
    if kind == "early":
        if frame == 10:
            return 0
        if frame == 24:
            return 1
    elif frame in (5, 11):
        return 0
    return 2 if frame % 3 == 0 else 1


def plan(grant, *, transfer=None, source_releases=None, penalty=0):
    """Unmodified, independently stored positions and normals."""
    return _calendar(grant, transfer=transfer, source_releases=source_releases, penalty=penalty,
                     packed=False)


def _calendar(grant, *, transfer, source_releases, penalty, packed):
    """Reconstruct bounds independently of submitted success receipts.

    One cold pass and one double-buffered reread per verified group. A
    separate setup per slot, portion and screen. Only mesh input can overlap
    a portion's staging. All writes into the single mapping are serialized.
    """
    if type(grant) is not Permit or not grant or not _same(grant, permit(grant.kind)):
        raise ValueError("unapproved split recipe")
    if type(penalty) is not int or not 0 <= penalty < 2**64:
        raise ValueError("bad per-frame overhead")
    first = tuple(a.end-a.start for a, _ in grant.portions)
    payload._preflight(first, grant.portions, transfer, source_releases, grant.banks)
    packets, cuts, service, _ = m.stream_fixture() if transfer is None else transfer
    if cuts != m.stream_fixture()[1] or service != w.Service():
        raise ValueError("changed fixed cuts or service")
    # The serial worker cutoff in SourceRelease is a terminal upper bound,
    # never the proof used to authorize the earlier copy.
    releases = m.source_examples() if source_releases is None else source_releases
    proofs = tuple(_pipeline(p, service, i, penalty) for i, p in enumerate(packets))
    for evidence, terminal in zip(proofs, releases):
        if evidence.reread > terminal.io or evidence.verified > terminal.worker:
            raise BufferError("verification beyond source bounds")
    screen, = m.screen_plan((grant.screen,))
    capacity = m.Capacity()
    starts, ends = [None]*len(m.BATCHES), [0]*len(m.BATCHES)
    frames = []
    cursor = outstanding = 0
    for f in range(m.FRAMES):
        begin = w.ceil_div(f*1_000_000, 30)
        if outstanding > begin:
            raise BufferError("prior mapping remains live")
        ordinal, phase = divmod(f, 3)
        count = _count(f, grant.kind)
        proof = piece = None
        stream = mesh = ui = 0
        ready = staged = begin
        submitted = begin+25_000
        fence = submitted+capacity.submit+capacity.fence
        remapped = fence+capacity.remap
        if ordinal < w.GROUPS:
            cut, proof = cuts[ordinal], proofs[ordinal]
            if phase:
                piece = grant.portions[ordinal][phase-1]
                stream = piece.end-piece.start
                ready = max(begin, proof.verified)
                staged = ready+capacity.setup+_us(stream, capacity.stage)
                if phase == 2:
                    submitted, fence, remapped = cut.submitted, cut.fence, cut.remapped
        for slot in range(cursor, cursor+count):
            slab = SLABS[slot]
            if starts[slab] is None:
                starts[slab] = begin
            ends[slab] = remapped
            if packed:
                # GVP1 charges each slot's own typed constants on its date,
                # plus the surface and all unused records on the carrier.
                size = m.r.TAIL+m.GRID_RECORD
                if slot == grant.carriers[slab]:
                    size += v.IMAGE+w.PAGE-m.GRID_RECORD*m.BATCHES[slab]
            else:
                size = m.STRIDE + (v.IMAGE if slot == grant.carriers[slab] else 0)
            if not slot:
                size += g.NARROW
            mesh += size
            ready += capacity.setup+_us(g.SLOT, capacity.source)
            ready = max(ready, staged)+_us(size, capacity.stage)
        ready = max(ready, staged)
        if f == screen.frame:
            ui = screen.end-screen.start
            ready = max(ready, grant.screen.ready)+capacity.setup+_us(ui, capacity.stage)
            if not submitted+capacity.submit <= grant.screen.last_reader <= fence:
                raise BufferError("late screen reader")
        if not phase and proof and ready > proof.pinned:
            raise BufferError("mesh worker still busy at reread")
        decoded = count*g.SLOT+stream+(ui if grant.charge_ui else 0)
        if (decoded > w.GROUP or mesh+stream+ui > m.STAGE
                or any(n % 256 for n in (mesh, stream, ui))):
            raise BufferError("decoded or mapped extent")
        if (ready > submitted or submitted+capacity.submit+capacity.fence > fence
                or fence+capacity.remap > remapped or remapped*30 > (f+1)*1_000_000):
            raise BufferError(f"missed split copy on display {f}, writer slack {submitted-ready} us")
        frames.append(Frame(f, grant.epoch, grant.generation, cursor, count, mesh, ui, decoded,
                            piece, proof, ready, submitted, fence, remapped, True))
        cursor += count
        outstanding = remapped
    _, deadlines = m.boundaries(m.timeline())
    required = m.GRID_BYTES if packed else 46_776_320
    if (tuple(starts) != grant.starts or any(x > y for x, y in zip(ends, deadlines))
            or cursor != g.SLOTS or sum(f.mesh for f in frames) != required
            or sum(f.mapping for f in frames) != required+w.LOGICAL+screen.end-screen.start):
        raise BufferError("missed slab or incomplete transfer")
    return tuple(frames)


def traffic(frames, *, other=HI0, mandatory=MANDATORY):
    """Separate adverse controls. Only add bytes disjoint from all other terms."""
    if (type(other) is not int or not 0 <= other < 2**64
            or type(mandatory) is not int or not m.MANDATORY[0]+6*1024 <= mandatory <= MANDATORY):
        raise ValueError("invalid transfer traffic")
    base = [other+2*(mandatory+f.mapping) for f in frames]
    cold = [p.stored for p in m.stream_fixture()[0]]
    disk = [cold[f.frame//3] if f.frame < 3*w.GROUPS and not f.frame % 3 else 0 for f in frames]
    raw = [g.SLOT*f.count for f in frames]

    def stats(*charges):
        loads = tuple(map(sum, zip(base, *charges)))
        return dict(peak=max(loads), total=sum(loads), missed=sum(n > LIMIT for n in loads))
    ui = [f.ui for f in frames]
    writes = [f.mapping for f in frames]
    return dict(copies=stats(), plus_cold=stats(disk), plus_raw=stats(raw),
                plus_cold_raw_ui=stats(disk, raw, ui), plus_staging_fill=stats(writes),
                plus_all_sources_and_fills=stats(disk, raw, ui, writes, [mandatory]*len(frames)))


def disjoint_bound(frames, *, other=HI0, mandatory=MANDATORY):
    """Further sensitivity on already authenticated split rows.

    In addition to every source and fill in traffic(), count a second
    external packet read, private decode writes and the staging source
    reads. This stress model assigns normal traffic to the submitting
    display. Give the two workers the freedom to share the first two dates
    however they like. A prefix average still bounds the worst display.
    """
    meter = traffic(frames, other=other, mandatory=mandatory)
    if len(frames) != m.FRAMES:
        raise ValueError("incomplete split traffic")
    packets = m.stream_fixture()[0]
    normal, pieces = [], []
    for index, row in enumerate(frames):
        group, phase = divmod(index, 3)
        if row.frame != index:
            raise ValueError("external traffic out of order")
        known = (other + 3*(mandatory+row.mapping) + g.SLOT*row.count + row.ui)
        if group < w.GROUPS and phase == 0:
            known += packets[group].stored
        normal.append(known)
        pieces.append(0 if row.piece is None else row.piece.end-row.piece.start)
    if (sum(normal) != meter["plus_all_sources_and_fills"]["total"]
            or sum(pieces) != w.LOGICAL):
        raise ValueError("changed source accounting")
    periods, pairs = [], []
    for i, packet in enumerate(packets):
        k = 3*i
        b = frames[k+1]
        if (pieces[k] or pieces[k+1] <= 0 or pieces[k+1]+pieces[k+2] != w.GROUP
                or not i*w.PERIOD <= b.proof.pinned < b.proof.verified
                < b.ready < b.submitted < (k+2)*1_000_000//30):
            raise ValueError("missing two-date verification deadline")
        second_pass = packet.stored+w.GROUP
        pair = sum(normal[k:k+2])+pieces[k+1]+second_pass
        pairs.append(pair)
        periods.append(pair+normal[k+2]+pieces[k+2])
    total = sum(periods)+sum(normal[3*w.GROUPS:])
    prefix = w.ceil_div(max(pairs), 2)
    return dict(total=total, over=total-m.FRAMES*LIMIT, worst_period=max(periods),
                period_floor=w.ceil_div(max(periods), 3), worst_pair=max(pairs),
                pair_floor=prefix, maximum_equal_other=other+LIMIT-prefix)

def assess(grant, receipts, releases, *, source_releases, drains=(), penalty=0, extra=0,
           pressure=m.r.ml.GUARD, other=HI0, mandatory=MANDATORY, transfer=None,
           reserve_outputs=0):
    """Validate a complete replay of the selected experiment, never a shortcut.

    An earlier piece cannot release a slot or publish anything. Both pieces
    require successful completion before the original group's publication.
    On failure this offline gate returns no quote, including no credits.
    """
    if source_releases is None:
        raise BufferError("no terminal source evidence")
    want = plan(grant, transfer=transfer, source_releases=source_releases, penalty=penalty)
    return _assess(grant, receipts, want, releases, drains=drains, extra=extra, pressure=pressure,
                   other=other, mandatory=mandatory, reserve_outputs=reserve_outputs, packed=False)


def _assess(grant, receipts, want, releases, *, drains, extra, pressure, other, mandatory,
            reserve_outputs, packed):
    if not _same(receipts, want):
        raise BufferError("unverified worker, copy or retirement")
    stats = traffic(receipts, other=other, mandatory=mandatory)
    if stats["copies"]["missed"]:
        raise BufferError("external traffic")
    # Earlier physical allocation may add live bytes. Even if the transfer
    # finishes early, retain each original switch and every old reader.
    _, deadlines = m.boundaries(m.timeline())
    mesh = sum(f.mesh for f in receipts)
    priced = m._price_live(m.BATCHES, grant.starts, deadlines, mesh, releases,
                           drains=drains, extra=extra, pressure=pressure,
                           reserve_outputs=reserve_outputs, packed=packed)
    stress = disjoint_bound(receipts, other=other, mandatory=mandatory)
    return dict(priced, traffic=stats, fully_disjoint=stress, starts=grant.starts, deadlines=deadlines,
                peak_mapping=max(f.mapping for f in receipts),
                mapped=sum(f.mapping for f in receipts),
                asset_debit=sum(f.decoded for f in receipts),
                service_us=tuple(receipts[0].proof[3:]),
                minimum_writer_slack_us=min(f.submitted-f.ready for f in receipts))


def compare(*, extra=0, pressure=m.r.ml.GUARD):
    """Synthetic bounds only. Call the separate byte proofs on the same fixture."""
    original = m.timeline()
    old = m.example_releases(original)
    proof = m.source_examples()
    result = {}
    for kind in ("early", "fixed"):
        grant = permit(kind)
        result[kind] = assess(grant, plan(grant), old, source_releases=proof,
                              extra=extra, pressure=pressure)
    return result


if __name__ == "__main__":
    print(json.dumps(compare(), indent=2, sort_keys=True))
