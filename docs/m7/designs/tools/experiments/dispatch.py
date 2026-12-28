"""SC1 scope-selection oracle. Compare the *same* ordered callback trace.

The previous M7 layout keeps 256 membership bits per scope. The transpose
keeps one scope word per event. Only count candidate visits, not wall time.
Mask rebuilding, filtering and callbacks are independently exercised.
"""
from random import Random


def invert(scopes):
    if len(scopes) > 32:
        raise ValueError("scope limit")
    index = [0] * 256
    for rank, (_, listeners) in enumerate(scopes):
        for event, priority, _ in listeners:
            if not 0 <= event < len(index) or not 0 <= priority < 3:
                raise ValueError("invalid event or priority")
            index[event] |= 1 << rank
    return index


class Single:
    """A 256-bit union and one 256-bit plane per scope ordinal bit."""

    def __init__(self, union, planes):
        self.union = union
        self.planes = planes

    def __getitem__(self, event):
        if not 0 <= event < 256:
            raise ValueError("event kind out of bounds")
        if not (self.union >> event & 1):
            return 0
        rank = sum((plane >> event & 1) << bit for bit, plane in enumerate(self.planes))
        return 1 << rank


def single_index(scopes):
    """Independent scalar oracle for the native tree. None selects forward."""
    if len(scopes) > 32:
        raise ValueError("scope limit")
    union = 0
    planes = [0] * (4 if len(scopes) <= 16 else 5)
    overlap = 0
    for rank, (_, declarations) in enumerate(scopes):
        bits = 0
        for event, priority, _ in declarations:
            if not 0 <= event < 256 or not 0 <= priority < 3:
                raise ValueError("invalid event or priority")
            bits |= 1 << event
        # Repeated declarations within this scope share a subscription.
        overlap |= union & bits
        union |= bits
        for bit in set_bits(rank):
            planes[bit] |= bits
    return None if overlap else Single(union, tuple(planes))


def route(scopes, events, active, index=None):
    visits = 0
    trace = []
    all_scopes = (1 << len(scopes)) - 1
    if not 0 <= active <= all_scopes:
        raise ValueError("invalid active mask")
    if index is None:
        # Rebuild outside the visit count. An unsubscribed event costs no
        # scope visits, even when the forward table is completely full.
        forward = []
        union = 0
        for _, declarations in scopes:
            bits = 0
            for kind, _, _ in declarations:
                bits |= 1 << kind
            forward.append(bits)
            union |= bits
    for sequence, (event, actor) in enumerate(events):
        if not 0 <= event < 256:
            raise ValueError("event kind out of bounds")
        if index is None:
            if not union & (1 << event):
                continue
            ranks = range(len(scopes))
        else:
            listeners = index[event]
            if not 0 <= listeners <= all_scopes:
                raise ValueError("invalid listener mask")
            mask = listeners & active
            ranks = range(len(scopes)) if mask == all_scopes else set_bits(mask)
        for rank in ranks:
            visits += 1
            if index is None and not forward[rank] & (1 << event):
                continue
            owner, declarations = scopes[rank]
            if not (active & (1 << rank)) or owner not in (None, actor):
                continue
            for kind, priority, ordinal in declarations:
                if kind == event:
                    trace.append((sequence, priority, rank, ordinal))
    # Stable priority queues are downstream of candidate enumeration.
    return visits, sorted(trace, key=lambda callback: callback[:2])


def set_bits(mask):
    while mask:
        low = mask & -mask
        yield low.bit_length() - 1
        mask ^= low


def compare(scopes, events, active):
    index = invert(scopes)
    scanned, direct = route(scopes, events, active)
    selected, observed = route(scopes, events, active, index)
    single = single_index(scopes)
    if (single is None) != any(mask & (mask - 1) for mask in index):
        raise AssertionError("incorrect single-scope fallback")
    visits, encoded = route(scopes, events, active, single)
    if visits != (scanned if single is None else selected):
        raise AssertionError("single-scope visit count diverged")
    # Independent priority-major delivery with no masks for subscriptions,
    # no sort and no merging of repeated declarations or event instances.
    reference = [(seq, tier, rank, ordinal)
                 for seq, (event, actor) in enumerate(events)
                 for tier in range(3)
                 for rank, (owner, declarations) in enumerate(scopes)
                 if active >> rank & 1 and (owner is None or owner == actor)
                 for kind, priority, ordinal in declarations
                 if kind == event and priority == tier]
    if direct != reference or observed != reference or encoded != reference:
        raise AssertionError("callback multiplicity or delivery order diverged")
    return scanned, selected


def route_batched(scopes, events, active, index, *, commutative=True):
    """Batched SoA event-ring slice dispatch (QueryBuffer64 / EventRouter64).

    - Pure/commutative scopes (commutative=True, e.g., stateless telemetry, UI,
      predicate observers): coalesce all events in a tick batch into one scope
      crossing per touched active scope (1 crossing per touched scope).
    - Stateful/ordered handlers with cross-scope causality (commutative=False):
      strictly preserve event-major execution order via inverted index[event]
      without reordering across scopes.
    """
    if not commutative:
        return route(scopes, events, active, index)
    all_scopes = (1 << len(scopes)) - 1
    if not 0 <= active <= all_scopes:
        raise ValueError("invalid active mask")
    by_kind = {}
    touched = 0
    for sequence, (event, actor) in enumerate(events):
        if not 0 <= event < 256:
            raise ValueError("event kind out of bounds")
        listeners = index[event]
        if not 0 <= listeners <= all_scopes:
            raise ValueError("invalid listener mask")
        mask = listeners & active
        if mask:
            touched |= mask
            by_kind.setdefault(event, []).append((sequence, actor))
    visits = 0
    trace = []
    for rank in set_bits(touched):
        visits += 1
        owner, declarations = scopes[rank]
        # Visit declarations in original order for each matching event in the slice.
        for kind, priority, ordinal in declarations:
            batch = by_kind.get(kind)
            if not batch:
                continue
            for sequence, actor in batch:
                if owner in (None, actor):
                    trace.append((sequence, priority, rank, ordinal))
    # Stable sort by (sequence, priority); rank is already ascending and
    # declarations are emitted in declaration order within each rank.
    return visits, sorted(trace, key=lambda callback: callback[:2])


def compare_batched(scopes, events, active):
    scanned, selected = compare(scopes, events, active)
    index = invert(scopes)
    batched_visits, batched_trace = route_batched(scopes, events, active, index, commutative=True)
    ordered_visits, ordered_trace = route_batched(scopes, events, active, index, commutative=False)
    _, direct = route(scopes, events, active)
    if batched_trace != direct or ordered_trace != direct or ordered_visits != selected:
        raise AssertionError("batched or ordered event-major callback delivery diverged")
    return scanned, batched_visits


def _columnar_receipt_ring():
    """D1/D7/D18: ColumnarReceiptRing (EventRingSoA) 8 B index vs 64 B ReceiptEpochHeader64 bump ring.

    The baseline keeps its headers inside the 4 KiB ring. The candidate needs its own ring of
    256 live 8 B headers (2,048 B) beside the payload bytes. A full header ring blocks admission
    just as full payload bytes do. ColumnarReceiptRingV2 supersedes this v1 comparator.
    """
    ring_cap = 4096
    header_cap = 256
    n_receipts = 2048
    payloads = [((i * 7) & 15, bytes(((i + j) & 255 for j in range(16 + ((i * 29) % 177)))))
                for i in range(n_receipts)]

    # Baseline: 64 B inline ReceiptEpochHeader64 per receipt + WRAP_PAD header whenever record crosses ring end.
    bump_head = 0
    bump_header_lines = 0
    for _, data in payloads:
        need = 64 + ((len(data) + 63) & ~63)
        if bump_head + need > ring_cap:
            bump_header_lines += 1  # WRAP_PAD header cache line
            bump_head = 0
        bump_header_lines += 1  # 64 B ReceiptEpochHeader64 cache line
        bump_head = (bump_head + need) % ring_cap

    # Candidate: EventRingSoA separates fixed 8 B columnar headers (kind:u16, len:u16, off:u32)
    # from contiguous byte ring with exact modular wrap (0 WRAP_PAD deadlocks, 8 headers/cache line).
    def _replay(payloads):
        soa_headers = []
        ring = bytearray(ring_cap)
        write_pos = 0
        read_pos = 0
        used = peak = 0
        out_oracle = []
        for kind, data in payloads:
            n = len(data)
            while used + n > ring_cap or len(soa_headers) - read_pos == header_cap:
                r_kind, r_len, r_off = soa_headers[read_pos]
                read_pos += 1
                if r_off + r_len <= ring_cap:
                    chunk = bytes(ring[r_off:r_off + r_len])
                else:
                    first = ring_cap - r_off
                    chunk = bytes(ring[r_off:]) + bytes(ring[:r_len - first])
                out_oracle.append((r_kind, chunk))
                used -= r_len
            off = write_pos
            if off + n <= ring_cap:
                ring[off:off + n] = data
            else:
                first = ring_cap - off
                ring[off:] = data[:first]
                ring[:n - first] = data[first:]
            write_pos = (off + n) % ring_cap
            used += n
            soa_headers.append((kind, n, off))
            peak = max(peak, len(soa_headers) - read_pos)
        while read_pos < len(soa_headers):
            r_kind, r_len, r_off = soa_headers[read_pos]
            read_pos += 1
            if r_off + r_len <= ring_cap:
                chunk = bytes(ring[r_off:r_off + r_len])
            else:
                first = ring_cap - r_off
                chunk = bytes(ring[r_off:]) + bytes(ring[:r_len - first])
            out_oracle.append((r_kind, chunk))
            used -= r_len
        assert used == 0 and out_oracle == payloads, "ColumnarReceiptRing FIFO parity failed"
        return len(soa_headers), peak

    header_count, peak = _replay(payloads)
    assert peak < header_cap
    # Smaller receipts fill the header ring first: 8 B receipts could hold 512 in the byte ring.
    assert _replay([(i & 15, bytes([i & 255]) * 8) for i in range(1024)]) == (1024, header_cap)
    assert _replay([(i & 15, bytes([i & 255]) * 16) for i in range(1024)]) == (1024, header_cap)
    soa_header_lines = (header_count * 8 + 63) // 64
    assert soa_header_lines < bump_header_lines
    return dict(name="ColumnarReceiptRing SoA", unit="header cache lines",
                baseline=bump_header_lines, optimized=soa_header_lines,
                fixture="64 B inline ReceiptEpochHeader64 + WRAP_PAD vs 8 B EventRingSoA columnar index "
                        "(2,048 mixed 16–192 B receipts in 4 KiB ring, 0 WRAP_PAD deadlocks, exact FIFO). "
                        "The index needs its own 2,048 B ring of 256 headers.")


def run():
    rng = Random(740)
    rows = []
    for count in (16, 32):
        for fanout in (1, count // 4, count):
            scopes = [(None, [(i, 0, i) for i in range(14) if (rank - i) % count < fanout])
                      for rank in range(count)]
            a, b = compare_batched(scopes, [(event, 3) for event in range(14)], (1 << count) - 1)
            expected_visits = min(count, 14 + fanout - 1)
            if b != expected_visits:
                raise AssertionError(f"unexpected batched visits: {b} != {expected_visits}")
            rows.append(dict(name=f"SC1 dispatch {count} scopes, {fanout} subscribed",
                             unit="scope visits", baseline=a, optimized=b,
                             fixture="14 events, per-scope masks vs pure/commutative batched SoA event-ring slice dispatch "
                                     "(1 crossing per touched scope; stateful ordered handlers fall back to event-major bitmask dispatch)."))
        # Rebind, deactivate, replay, duplicate handlers and high bit kinds.
        scopes = [(None, []) for _ in range(count)]
        for iteration in range(112):
            rank = rng.randrange(count)
            before = list(scopes)
            scopes[rank] = (rng.choice([None, 0, 1, 2]), [
                (rng.choice([0, 63, 127, 191, 255]), rng.randrange(3), i) for i in range(9)])
            active = rng.randrange(1 << count)
            events = [(rng.choice([0, 63, 127, 191, 255, 5]), rng.randrange(3)) for _ in range(16)]
            compare_batched(scopes, events, active)
            if iteration % 3 == 0:
                scopes = before
                compare_batched(scopes, events, active)
        for invalid in (-1, 256):
            try:
                compare_batched(scopes, [(invalid, 0)], 0)
            except ValueError:
                continue
            raise AssertionError("bad event admitted")
    rows.append(_columnar_receipt_ring())
    return rows


if __name__ == "__main__":
    print(run())
