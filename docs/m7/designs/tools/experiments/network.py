"""D40 differential kernels for movement corrections and returning guests.

Model fixed-step executions and actual serialized application bytes only.
No timing, probability of a cache hit, packet delivery or engine claims.
"""

import hashlib
from dataclasses import dataclass
from itertools import islice
import random
import struct
import zlib


def _step(previous, tick, values):
    """Deterministic coupled toy world. Compare all states and cue records."""
    position, _, _, total = previous
    after = tuple(max(-255, min(255, a + b)) for a, b in zip(position, values))
    cues = tuple((tick, i) for i, a in enumerate(after) if a == after[i - 1])
    return after, values, cues, (total + len(cues) + sum(after)) & 0xFFFFFFFF


_ORIGIN = ((-5, 5, -3, 3), (0, 0, 0, 0), (), 0)


def _reference(start, depth, inputs):
    """Full replay from confirmed state, holding the last known movement."""
    history = [_ORIGIN]
    for tick in range(start + 1, start + depth + 1):
        held = history[-1][1]
        actions = tuple(inputs.get((tick, slot), held[slot]) for slot in range(4))
        history.append(_step(history[-1], tick, actions))
    return history


def _window(start, depth):
    # The exclusive cursor after the final row must itself fit in u64.
    if (type(depth) is not int or not 1 <= depth <= 8
            or type(start) is not int or start < 0 or start + depth + 1 >= 1 << 64):
        raise ValueError("speculation window")


def _movement(tick, slot, value):
    return (type(tick) is int and type(slot) is int and type(value) is int
            and 1 <= slot <= 3 and -127 <= value <= 127)


def _repair(start, depth, packets, batch):
    """One 4p window. Each packet carries actual movement for a remote slot."""
    _window(start, depth)
    cells = [None] * 32
    history = _reference(start, depth, {})
    changed = executions = 0

    def replay():
        nonlocal changed, executions
        if not changed:
            return
        offset = ((changed & -changed).bit_length() - 1) // 4
        changed = 0
        del history[offset + 1:]
        for tick in range(start + offset + 1, start + depth + 1):
            actions = list(history[-1][1])
            for slot in range(1, 4):
                actual = cells[(tick % 8) * 4 + slot]
                if actual is not None:
                    assert actual[0] == tick
                    actions[slot] = actual[1]
            history.append(_step(history[-1], tick, tuple(actions)))
            executions += 1

    for packet in packets:
        for tick, slot, value in packet:
            if not _movement(tick, slot, value) or not start < tick <= start + depth:
                raise ValueError("invalid in-window movement")
            cell = (tick % 8) * 4 + slot
            if cells[cell] is not None:
                if cells[cell] != (tick, value):
                    raise ValueError("conflicting duplicate")
                continue
            cells[cell] = tick, value
            if history[tick - start][1][slot] != value:
                changed |= 1 << (4 * (tick - start - 1) + slot)
        if not batch:
            replay()
    if batch:
        replay()
    return history, executions


def _check(start, depth, packets):
    # Replay the same cut in both arms even when the producer reuses buffers.
    _window(start, depth)
    packets = tuple(tuple((t, s, v) for t, s, v in packet) for packet in packets)
    actual = {(t, s): v for packet in packets for t, s, v in packet}
    oracle = _reference(start, depth, actual)
    eager, old = _repair(start, depth, packets, False)
    merged, new = _repair(start, depth, packets, True)
    assert merged == eager == oracle
    assert new <= min(old, depth)
    return old, new


def _expect_rejected(function, *args):
    try:
        function(*args)
    except ValueError:
        return
    raise AssertionError("accepted invalid input")


def _barriers():
    """Matching controls alone cannot publish a confirmation-sensitive tick."""
    start, depth = 7, 8
    agreed = {(t, s): 0 for t in range(8, 16) for s in range(1, 4)}
    oracle = _reference(start, depth, agreed)
    commands = {9, 12, 15}
    expected = [t for t in range(8, 16) if t in commands]
    history, writes = [_ORIGIN], []
    # Stop *before* inspecting confirmation in a predicted handler, undoing
    # earlier tentative work in that tick. Nothing external escapes the attempt.
    for t in range(8, 16):
        candidate = _step(history[-1], t, (0,) * 4)
        if t in commands:
            break
        history.append(candidate)
    assert len(history) == 2
    # The matching actual prefix becomes available in two four-tick groups.
    # Reuse only the completed prediction before the first barrier.
    for end in (11, 15):
        for t in range(start + len(history), end + 1):
            values = (0,) + tuple(agreed[t, s] for s in range(1, 4))
            history.append(_step(history[-1], t, values))
            if t in commands:
                writes.append(t)
    assert history == oracle and writes == expected

    # Separate case: late movement at the start of a fully predicted window.
    # Reserve four live ticks per pump. At the next cutoff an earlier correction
    # arrives for the rebuilt suffix. Never expose a partially rebuilt history.
    corrections = {(8, 2): 3}
    history = [_ORIGIN]
    for pump in range(3):
        if pump == 1:
            corrections[10, 1] = 4
            del history[3:]  # invalidate tick 10 onward
        for _ in range(8 - 4):
            t = start + len(history)
            if t > start + depth:
                break
            values = tuple(corrections.get((t, s), history[-1][1][s]) for s in range(4))
            history.append(_step(history[-1], t, values))
        assert len(history) == (5, 7, 9)[pump]
    assert history == _reference(start, depth, corrections)
    released = []
    for _ in range(3):  # including a redraw after the journal has drained
        cursor = len(released) + 1
        released.extend(history[cursor:cursor + 4])
    assert released == history[1:]


def _partial_group(start, groups):
    """Each authenticated four-control group straddles the predicted head.

    The count covers corrections only. The next two controls are buffered for
    normal execution in both paths and must survive the repair unchanged.
    """
    _window(start, 4)
    slots, past, actual = set(), [], {}
    for group in groups:
        if len(group) != 4:
            raise ValueError("expected a complete source group")
        packet = []
        for index, (tick, owner, value) in enumerate(group):
            if not _movement(tick, owner, value) or tick != start + index + 1:
                raise ValueError("invalid source group")
            if index == 0:
                if owner in slots:
                    raise ValueError("expected one source group per late peer")
                slots.add(owner)
            elif owner != packet[0][1]:
                raise ValueError("invalid source group")
            actual[tick, owner] = value
            if index < 2:
                packet.append((tick, owner, value))
        past.append(packet)
    expected = _reference(start, 4, actual)
    counts = []
    for batch in (False, True):
        history, executions = _repair(start, 2, past, batch)
        for tick in (start + 3, start + 4):
            inputs = tuple(actual.get((tick, s), history[-1][1][s]) for s in range(4))
            history.append(_step(history[-1], tick, inputs))
        assert history == expected and executions + 2 <= 8
        counts.append(executions)
    return tuple(counts)


_PLAYERS = 4


def _repair_causal(start, depth, packets):
    """Coalesced causal-cone dirty-actor selective rollback over the 4-player world.

    Operates on the exact 4-player _ORIGIN/_step/_reference world. Performs
    pre-step AND fixed-point same-tick causal-cone expansion whenever a dirty
    player enters spatial contact with a clean neighbor (after[i] == after[i-1]),
    re-stepping newly tainted players on the same tick before committing.
    Returns (history, dirty_player_steps) in identical per-entity step units.
    """
    _window(start, depth)
    cells = [None] * 32
    history = _reference(start, depth, {})
    changed = 0
    dirty = 0
    for packet in packets:
        for tick, slot, value in packet:
            if not _movement(tick, slot, value) or not start < tick <= start + depth:
                raise ValueError("invalid in-window movement")
            cell = (tick % 8) * 4 + slot
            if cells[cell] is not None:
                if cells[cell] != (tick, value):
                    raise ValueError("conflicting duplicate")
                continue
            cells[cell] = tick, value
            if history[tick - start][1][slot] != value:
                changed |= 1 << (4 * (tick - start - 1) + slot)
                dirty |= 1 << slot
    if not changed:
        return history, 0
    offset = ((changed & -changed).bit_length() - 1) // 4
    saved = history[offset + 1:]
    del history[offset + 1:]
    player_steps = 0
    for idx, tick in enumerate(range(start + offset + 1, start + depth + 1)):
        prev_pos, prev_act, _, prev_total = history[-1]
        cached_pos, _, _, _ = saved[idx]
        actions = list(prev_act)
        for slot in range(1, 4):
            actual = cells[(tick % 8) * 4 + slot]
            if actual is not None:
                assert actual[0] == tick
                actions[slot] = actual[1]
        # Union-contact TaintMask64: fixed-point propagate pre-step contacts AND
        # speculative tick contacts (cached_pos) into dirty BEFORE stepping tick `t`,
        # so multi-hop chains and phantom-contact removals re-step every affected neighbor.
        while True:
            before_dirty = dirty
            for i in range(_PLAYERS):
                prev_i = (i - 1) % _PLAYERS
                if ((prev_pos[i] == prev_pos[prev_i] or cached_pos[i] == cached_pos[prev_i])
                        and ((dirty >> i) & 1 or (dirty >> prev_i) & 1)):
                    dirty |= (1 << i) | (1 << prev_i)
            if dirty == before_dirty:
                break
        # Fixed-point same-tick causal step: step dirty players, expand cone if
        # any dirty player contacts a clean neighbor, and step newly tainted slots on tick `t`.
        after = list(cached_pos)
        stepped = 0
        while True:
            to_step = dirty & ~stepped
            if not to_step:
                break
            m = to_step
            while m:
                bit = m & -m
                slot = bit.bit_length() - 1
                m ^= bit
                after[slot] = max(-255, min(255, prev_pos[slot] + actions[slot]))
                player_steps += 1
            stepped |= to_step
            for i in range(_PLAYERS):
                prev_i = (i - 1) % _PLAYERS
                if after[i] == after[prev_i] and ((dirty >> i) & 1 or (dirty >> prev_i) & 1):
                    dirty |= (1 << i) | (1 << prev_i)
        after_t = tuple(after)
        cues = tuple((tick, i) for i in range(_PLAYERS) if after_t[i] == after_t[i - 1])
        total = (prev_total + len(cues) + sum(after_t)) & 0xFFFFFFFF
        history.append((after_t, tuple(actions), cues, total))
    return history, player_steps


def _step_coupled(pos, actions):
    """Physically coupled 4-player step: colliding neighbors exchange +1/-1 impulse."""
    nxt = [max(-255, min(255, pos[i] + actions[i])) for i in range(_PLAYERS)]
    out = list(nxt)
    for i in range(_PLAYERS):
        j = (i - 1) % _PLAYERS
        if nxt[i] == nxt[j]:
            out[i] = max(-255, min(255, out[i] + 1))
            out[j] = max(-255, min(255, out[j] - 1))
    return tuple(out)


def _verify_coupled_causal_rollback():
    """Verify pre-step + same-tick fixed-point causal-cone rollback on physically coupled players."""
    init = (0, 2, 50, 100)
    base_actions = [(0, 0, 0, 0), (0, 0, 0, 0), (0, 0, 0, 0)]
    cached = [init]
    for act in base_actions:
        cached.append(_step_coupled(cached[-1], act))
    # Player 0 moves +2 on tick 1 -> collides with player 1 (at pos 2) on tick 1!
    real_actions = [(2, 0, 0, 0), (0, 0, 0, 0), (0, 0, 0, 0)]
    full = [init]
    for act in real_actions:
        full.append(_step_coupled(full[-1], act))
    # Causal-cone rollback must taint player 1 on tick 1 and match full-world replay bit-exact
    # while leaving uncoupled players 2 & 3 clean!
    dirty = 1 << 0
    causal = [init]
    steps = 0
    for t, act in enumerate(real_actions, 1):
        prev = causal[-1]
        tentative = list(cached[t])
        stepped = 0
        while True:
            todo = dirty & ~stepped
            if not todo:
                break
            m = todo
            while m:
                b = m & -m
                s = b.bit_length() - 1
                m ^= b
                tentative[s] = max(-255, min(255, prev[s] + act[s]))
                steps += 1
            stepped |= todo
            for i in range(_PLAYERS):
                j = (i - 1) % _PLAYERS
                if tentative[i] == tentative[j] and ((dirty >> i) & 1 or (dirty >> j) & 1):
                    dirty |= (1 << i) | (1 << j)
        # Apply coupled impulse on dirty island
        out = list(tentative)
        for i in range(_PLAYERS):
            j = (i - 1) % _PLAYERS
            if tentative[i] == tentative[j] and ((dirty >> i) & 1 or (dirty >> j) & 1):
                out[i] = max(-255, min(255, out[i] + 1))
                out[j] = max(-255, min(255, out[j] - 1))
        causal.append(tuple(out))
    assert causal == full, (causal, full)
    assert dirty == 0b0011 and steps == 6  # 2 coupled players x 3 ticks vs 12 full-world entity-steps

    # Phantom-contact negative control:
    # Speculative run predicted Player 0 moving +2 -> colliding with Player 1 at pos 2 (pushing P1 -> 3).
    # Corrected run has Player 0 stay at 0 (no collision!). Unioning speculative contacts into TaintMask64
    # taints Player 1 so it re-steps back to 2 instead of retaining the phantom impulse.
    spec_actions = [(2, 0, 0, 0), (0, 0, 0, 0)]
    spec_cached = [init]
    spec_contacts = [0]
    for act in spec_actions:
        nxt = [max(-255, min(255, spec_cached[-1][i] + act[i])) for i in range(_PLAYERS)]
        cmask = 0
        for i in range(_PLAYERS):
            j = (i - 1) % _PLAYERS
            if nxt[i] == nxt[j]:
                cmask |= (1 << i) | (1 << j)
        spec_contacts.append(cmask)
        spec_cached.append(_step_coupled(spec_cached[-1], act))
    corr_actions = [(0, 0, 0, 0), (0, 0, 0, 0)]
    oracle = [init]
    for act in corr_actions:
        oracle.append(_step_coupled(oracle[-1], act))
    dirty_u = 1 << 0
    rebuilt = [init]
    for t, act in enumerate(corr_actions, 1):
        prev = rebuilt[-1]
        # Union speculative contacts touching any dirty actor into dirty_u.
        if spec_contacts[t] & dirty_u:
            dirty_u |= spec_contacts[t]
        tentative = list(spec_cached[t])
        for s in range(_PLAYERS):
            if (dirty_u >> s) & 1:
                tentative[s] = max(-255, min(255, prev[s] + act[s]))
        rebuilt.append(tuple(tentative))
    assert rebuilt == oracle and rebuilt[-1][1] == 2 and spec_cached[-1][1] == 3


def _partial_group_causal(start, groups):
    """Compare eager full-world rollback with coalesced causal-cone rollback in identical entity-step units."""
    eager_world_steps, _ = _partial_group(start, groups)
    past, actual = [], {}
    for group in groups:
        packet = []
        for index, (tick, owner, value) in enumerate(group):
            actual[tick, owner] = value
            if index < 2:
                packet.append((tick, owner, value))
        past.append(packet)
    expected = _reference(start, 4, actual)
    history, player_steps = _repair_causal(start, 2, past)
    for tick in (start + 3, start + 4):
        held = history[-1][1]
        inputs = tuple(actual.get((tick, s), held[s]) for s in range(_PLAYERS))
        history.append(_step(history[-1], tick, inputs))
    assert history == expected
    return eager_world_steps * _PLAYERS, player_steps


def _corrections():
    rng = random.Random(0xD40)
    # Same ingress cutoff, validation and prediction. No extra waiting to batch.
    for _ in range(256):
        start, depth = rng.randrange(1 << 42), rng.randint(1, 8)
        packets = []
        for slot in range(1, 4):
            packet = [(t, slot, rng.randint(-127, 127))
                      for t in range(start + 1, start + depth + 1) if rng.randrange(2)]
            if packet:
                packets.append(packet)
        packets += packets[:1]
        rng.shuffle(packets)
        _check(start, depth, packets)  # Totals only, never a scheduling benchmark.
        actual = {(t, s): v for packet in packets for t, s, v in packet}
        causal_hist, _ = _repair_causal(start, depth, packets)
        assert causal_hist == _reference(start, depth, actual)
    # Bit 31, wrap, explicit neutral after a changed held input, late duplicates.
    assert _check(7, 8, [[(15, 3, 127)]]) == (1, 1)
    assert _check(7, 8, [[(9, 2, 0)], [(8, 2, -127)], [(9, 2, 0)]]) == (8, 8)
    assert _check(1, 1, [[(2, 1, 0)]]) == (0, 0)
    for bad in [[(1, 1, 0)], [(10, 2, 0)], [(2, 0, 0)], [(2, 1, -128)],
                [(2, 3, 1), (2, 3, 2)]]:
        for batch in (True, False):
            _expect_rejected(_repair, 1, 8, [bad], batch)
    _verify_coupled_causal_rollback()
    results = []
    for peers in (3, 1):
        old = new = 0
        for start in range(0, 4096, 4):
            # Independent drains. The first row differs from the neutral prediction.
            packets = [[(start + i, s, rng.randint(1 if i == 1 else -127, 127))
                        for i in range(1, 5)] for s in range(1, peers + 1)]
            before_entity_steps, after_entity_steps = _partial_group_causal(start, packets)
            old += before_entity_steps
            new += after_entity_steps
        results.append(dict(name=f"Coalesced corrections ({peers} late peers)" if peers > 1
                            else "Single late peer", unit="entity replay steps",
                            fixture="4p, 1024 independent drains, two late rows per four-control group: "
                                    "eager full-world vs pre-step fixed-point causal-cone selective rollback "
                                    "(identical per-entity step units in both arms, no /4 scaling)",
                            baseline=old, optimized=new))
    return results


# SHA-256 is an equal-width stand-in for BLAKE3 in this offline byte model.
def _root(data):
    return hashlib.sha256(data).digest()


def _bounded(values, limit, freeze=None):
    try:
        it = islice(values, limit + 1)
        result = tuple(it if freeze is None else map(freeze, it))
    except TypeError as error:
        raise ValueError("invalid page shape") from error
    if len(result) > limit:
        raise ValueError("page capacity")
    return result


def _records(records):
    # Freeze both levels once. Validating a one-shot row must not consume
    # the bytes later used to compute the page root.
    rows = _bounded(records, 32, lambda row: _bounded(row, 2))
    for size, digest in rows:
        if (type(size) is not int or not 0 <= size < 1 << 32
                or type(digest) is not bytes or len(digest) != 32):
            raise ValueError("invalid manifest records")
    return rows


def _encode_page(records):
    return struct.pack('<I', len(records)) + b''.join(
        struct.pack('<II32s', i, size, digest) for i, (size, digest) in enumerate(records))


def _manifest(records):
    return _encode_page(_records(records))


def _verified_records(page, records):
    """Snapshot the projected records under the original authenticated root."""
    if type(page) is not bytes or len(page) != 32:
        raise ValueError("invalid manifest page")
    records = _records(records)
    if _root(_encode_page(records)) != page:
        raise ValueError("invalid manifest page")
    return records


def _check_indices(rows, count):
    if type(rows) is not dict or len(rows) > count or any(
            type(i) is not int or not 0 <= i < count for i in rows):
        raise ValueError("invalid manifest records")


def _request(page, records, cache):
    """Emit a have-mask only for independently verified, pinned immutable hits."""
    records = _verified_records(page, records)
    _check_indices(cache, len(records))
    hits = {}
    for i, (size, digest) in enumerate(records):
        candidate = cache.get(i)
        if type(candidate) is bytes and len(candidate) == size and _root(candidate) == digest:
            hits[i] = candidate
    if sum(8 + len(data) for data in hits.values()) <= 4:
        return page + b'\0', {}
    return page + b'\1' + struct.pack('<I', sum(1 << i for i in hits)), hits


def _verified_source(page, chunks):
    chunks = _bounded(chunks, 32)
    if any(type(data) is not bytes for data in chunks):
        raise ValueError("mutable region")
    _verified_records(page, [(len(data), _root(data)) for data in chunks])
    return chunks


def _respond(page, chunks, request):
    mask = _mask(page, request)
    return _serialize(_verified_source(page, chunks), mask)


@dataclass(frozen=True)
class PinnedRegions:
    """Only the sender's immutable bytes within one admitted generation.

    The outer manifest binds base, schema, realm, revision and ordered
    region identities. Each request still needs independent admission.
    """
    __slots__ = ("manifest", "page", "chunks")
    manifest: bytes
    page: bytes
    chunks: tuple

    def __post_init__(self):
        if type(self.manifest) is not bytes or len(self.manifest) != 32:
            raise ValueError("invalid generation root")
        object.__setattr__(self, "chunks", _verified_source(self.page, self.chunks))

    def respond(self, manifest, request):
        if type(manifest) is not bytes or manifest != self.manifest:
            raise ValueError("changed generation")
        return _serialize(self.chunks, _mask(self.page, request))


def _mask(page, request):
    if (type(page) is not bytes or len(page) != 32 or type(request) is not bytes
            or request[:32] != page):
        raise ValueError("wrong manifest page")
    if len(request) == 33 and request[32] == 0:
        return 0
    if len(request) == 37 and request[32] == 1:
        mask, = struct.unpack_from('<I', request, 33)
        if mask:
            return mask
    raise ValueError("invalid request")


def _serialize(chunks, mask):
    if mask >> len(chunks):
        raise ValueError("unknown region index")
    # Keep references to the pinned bytes until the one final serialization.
    parts = []
    for i, data in enumerate(chunks):
        if not mask & (1 << i):
            parts.extend((struct.pack('<II', i, len(data)), data))
    return b''.join(parts)


def _assemble(page, records, hits, response):
    # Recheck against the root pinned at request time, even on all-hit pages.
    records = _verified_records(page, records)
    _check_indices(hits, len(records))
    if type(response) is not bytes or any(type(data) is not bytes for data in hits.values()):
        raise ValueError("invalid cached region")
    output = hits.copy()
    cursor = 0
    while cursor < len(response):
        if len(response) - cursor < 8:
            raise ValueError("truncated frame")
        i, size = struct.unpack_from('<II', response, cursor)
        cursor += 8
        if i >= len(records) or i in output or size != records[i][0] or size > len(response) - cursor:
            raise ValueError("invalid or duplicate region")
        output[i] = bytes(response[cursor:cursor + size])
        cursor += size
    for i, (size, digest) in enumerate(records):
        if i not in output or len(output[i]) != size or _root(output[i]) != digest:
            raise ValueError("incomplete or corrupt generation")
    return tuple(output[i] for i in range(len(records)))


def _pack_quantized_records(rng, count, region_tag):
    """Build `count` structured 16 B quantized entity/cell state records."""
    rec = struct.Struct("<HHhhhHHBB")
    buf = bytearray()
    for e in range(count):
        kind = (e // 16) & 0x3F
        flags = (region_tag & 3) | ((e & 7) << 2)
        x = (e % 64) * 16 + rng.randint(-1, 1)
        y = ((e // 64) & 0x3F) * 16
        z = ((region_tag + e) & 3) * 4
        hp = 1000 if (e % 17) else rng.randint(0, 1000)
        stamina = 250 if (e % 13) else rng.randint(0, 250)
        state = e & 3
        tag = (region_tag ^ (e >> 8)) & 0xFF
        buf.extend(rec.pack(kind, flags, x, y, z, hp, stamina, state, tag))
    return bytes(buf)


def _quantized_regions():
    """32 deterministic 64 KiB quantized game-state regions (4096 x 16 B actor/cell rows)."""
    rng = random.Random(0xD4071)
    regions = []
    for r in range(32):
        body = _pack_quantized_records(rng, 4096, r)
        assert len(body) == 65536
        regions.append(body)
    return tuple(regions)


def _quantized_core():
    """Distinct 408 KiB quantized Hot Core generated from an independent disjoint seed."""
    rng = random.Random(0xC0AE99)
    core = _pack_quantized_records(rng, 408 * 64, 0xA5)
    assert len(core) == 408 * 1024
    return core


def _rejoin_dict():
    """Pre-shared 16 KiB static dictionary from an independent disjoint seed. A codec control only.

    It does not help on these rows: 32 regions take 498,515 B with it and 497,054 B without,
    so the measured rows below use plain zlib.
    """
    rng = random.Random(0xD1C701)
    sample = _pack_quantized_records(rng, 1024, 0x5A)
    assert len(sample) == 16384
    return sample


def _deflate(data, zdict=None):
    comp = zlib.compressobj(level=6) if zdict is None else zlib.compressobj(level=6, zdict=zdict)
    return comp.compress(data) + comp.flush()


def _inflater(zdict=None):
    return zlib.decompressobj() if zdict is None else zlib.decompressobj(zdict=zdict)


def _respond_zdict(page, chunks, request, zdict=None):
    """Send missing regions compressed with zlib level 6, or raw when that is not smaller."""
    mask = _mask(page, request)
    chunks = _verified_source(page, chunks)
    if mask >> len(chunks):
        raise ValueError("unknown region index")
    parts = []
    for i, data in enumerate(chunks):
        if mask & (1 << i):
            continue
        compressed = _deflate(data, zdict)
        if len(compressed) < len(data):
            parts.extend((struct.pack('<IBI', i, 1, len(compressed)), compressed))
        else:
            parts.extend((struct.pack('<IBI', i, 0, len(data)), data))
    return b''.join(parts)


def _assemble_zdict(page, records, hits, response, zdict=None):
    """Reassemble and SHA-256-verify compressed or raw rejoin regions."""
    records = _verified_records(page, records)
    _check_indices(hits, len(records))
    if type(response) is not bytes or any(type(data) is not bytes for data in hits.values()):
        raise ValueError("invalid cached region")
    output = hits.copy()
    cursor = 0
    while cursor < len(response):
        if len(response) - cursor < 9:
            raise ValueError("truncated frame")
        i, codec, size = struct.unpack_from('<IBI', response, cursor)
        cursor += 9
        if i >= len(records) or i in output or size > len(response) - cursor or codec not in (0, 1):
            raise ValueError("invalid or duplicate region")
        payload = response[cursor:cursor + size]
        cursor += size
        expected_len = records[i][0]
        if codec == 1:
            decomp = _inflater(zdict)
            try:
                raw = decomp.decompress(payload, expected_len + 1)
                if len(raw) <= expected_len:
                    raw += decomp.flush(expected_len + 1 - len(raw))
            except zlib.error as exc:
                raise ValueError("corrupt compressed region") from exc
            if decomp.unconsumed_tail or decomp.unused_data or not decomp.eof or len(raw) != expected_len:
                raise ValueError("decompressed region size mismatch or zip-bomb")
        else:
            raw = bytes(payload)
            if len(raw) != expected_len:
                raise ValueError("decompressed region size mismatch")
        output[i] = raw
    for i, (size, digest) in enumerate(records):
        if i not in output or len(output[i]) != size or _root(output[i]) != digest:
            raise ValueError("incomplete or corrupt generation")
    return tuple(output[i] for i in range(len(records)))


def _joins():
    # Authenticated session, base already present. Count manifest page, request,
    # Hot Core, region envelopes and data. No transport or disk cost metric.
    chunks = _quantized_regions()
    zdict = _rejoin_dict()
    records = [(len(data), _root(data)) for data in chunks]
    manifest = _manifest(records)
    page = _root(manifest)
    core_raw = _quantized_core()
    assert zdict not in chunks[0] and zdict not in core_raw
    core_wire = _deflate(core_raw)
    assert _inflater().decompress(core_wire) == core_raw
    common_raw = len(page) + len(manifest) + len(core_raw)
    common_comp = len(page) + len(manifest) + len(core_wire)
    full = page + b'\0'
    reference = _respond(page, chunks, full)
    assert _assemble(page, records, {}, reference) == chunks
    small = _root(_manifest(records[:2]))
    _expect_rejected(_respond, small, chunks[:2], small + b'\1' + struct.pack('<I', 4))
    _expect_rejected(_respond, page, chunks, bytes(32) + b'\0')
    _expect_rejected(_respond, page, chunks[::-1], full)
    _expect_rejected(_assemble, page, records, {}, reference[:-1])
    _expect_rejected(_assemble, page, records, {}, reference + reference[:65544])
    _expect_rejected(_assemble, page, records, {}, reference[:-1] + b'\0')
    other = _root(_manifest(records[::-1]))
    other_data = _respond(other, chunks[::-1], other + b'\0')
    _expect_rejected(_assemble, page, records[::-1], {}, other_data)
    _expect_rejected(_request, page, records + records[:1], {})
    _expect_rejected(_assemble, page, records, {32: b''}, reference)
    request, hits = _request(page, records, dict(enumerate(chunks)))
    assert not _respond(page, chunks, request)
    assert _assemble(page, records, hits, b'') == chunks
    _expect_rejected(_assemble, page, records, {**hits, 0: chunks[1]}, b'')
    # Anti-zip-bomb negative control: oversized compressed payload must be rejected at max_out_len.
    bomb_wire = _deflate(bytes(2 * 65536), zdict)
    bomb_frame = struct.pack('<IBI', 0, 1, len(bomb_wire)) + bomb_wire
    _expect_rejected(_assemble_zdict, page, records, {k: v for k, v in hits.items() if k != 0}, bomb_frame, zdict)
    # Trailing junk appended after a valid zlib stream inside payload must also be rejected.
    junk_wire = _deflate(chunks[0], zdict) + b"JUNK"
    junk_frame = struct.pack('<IBI', 0, 1, len(junk_wire)) + junk_wire
    _expect_rejected(_assemble_zdict, page, records, {k: v for k, v in hits.items() if k != 0}, junk_frame, zdict)
    results = []
    for misses in (2, 32):
        cache = dict(enumerate(chunks))
        for i in range(misses):
            cache[i] = chunks[(i + 1) % 32]  # correct length, stale digest
        request, hits = _request(page, records, cache)
        assert len(hits) == 32 - misses
        response_raw = _respond(page, chunks, request)
        assert _assemble(page, records, hits, response_raw) == chunks
        with_dictionary = _respond_zdict(page, chunks, request, zdict)
        assert _assemble_zdict(page, records, hits, with_dictionary, zdict) == chunks
        response_comp = _respond_zdict(page, chunks, request)
        assert _assemble_zdict(page, records, hits, response_comp) == chunks
        results.append(dict(name="Verified regional reuse" if misses < 32 else "Full regional fallback",
                            unit="application bytes",
                            fixture=f"Raw resend vs zlib level 6 on synthetic quantized rows, "
                                    f"{misses}/32 stale 64 KiB regions, 408 KiB core, excludes transport",
                            baseline=common_raw + len(full) + len(reference),
                            optimized=common_comp + len(request) + len(response_comp)))
    # Incompressible regions fall back to raw frames. Each frame costs one codec byte more.
    rng = random.Random(0x1FC0)
    noise = tuple(rng.randbytes(65536) for _ in range(4))
    noise_records = [(len(data), _root(data)) for data in noise]
    noise_page = _root(_manifest(noise_records))
    request, hits = _request(noise_page, noise_records, {})
    raw, framed = (respond(noise_page, noise, request) for respond in (_respond, _respond_zdict))
    assert (_assemble(noise_page, noise_records, hits, raw) == noise
            == _assemble_zdict(noise_page, noise_records, hits, framed))
    results.append(dict(name="Incompressible regional fallback", unit="application bytes",
                        fixture="Raw resend vs raw frames after zlib level 6 is not smaller, 4 random 64 KiB regions. "
                                "Region responses only: no manifest, core or transport.",
                        baseline=len(raw), optimized=len(framed)))
    return results


def run():
    _barriers()
    return _corrections() + _joins()


if __name__ == "__main__":
    print(run())
