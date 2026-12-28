"""D26/D28 deterministic cost models. No wall-clock or hardware claims.

Compare a 4x4 dirty-layer kernel with sparse same-slot packets. Count physical
8-lane K14 invocations, including all padding. Both paths have the same
frontier. The reference recomputes every lane independently of the masks.

For Surface Nets, compare geometry refresh from incident cells with refresh
from crossing edges. Count edge tests including the sparse classifier. This
models vertices only, not normals, physics, cache traffic or allocations.
"""
from collections import Counter
from itertools import product
from random import Random


FULL = (1 << 64) - 1
STRIDES = (1, 4, 16)
LOW = tuple(sum(1 << i for i in range(64) if i // s % 4 == 0) for s in STRIDES)
LAYERS = tuple(65535 << i for i in range(0, 64, 16))


def _spread(masks, brick, changed):
    """Eight bricks in a 2x2x2 grid. Exterior cells read zero."""
    masks[brick] |= changed
    for axis, (stride, low) in enumerate(zip(STRIDES, LOW)):
        high = low << (3 * stride)
        masks[brick] |= ((changed & ~low) >> stride) | ((changed & ~high) << stride)
        peer = brick ^ (1 << axis)
        if brick & (1 << axis):
            masks[peer] |= (changed & low) << (3 * stride)
        else:
            masks[peer] |= (changed & high) >> (3 * stride)


def _index(x, y, z):
    return 64 * (x // 4 + 2 * (y // 4) + 4 * (z // 4)) + x % 4 + 4 * (y % 4) + 16 * (z % 4)


def _neighbors():
    adjacent = [[] for _ in range(512)]
    for point in product(range(8), repeat=3):
        index = _index(*point)
        for axis in range(3):
            for direction in (-1, 1):
                neighbor = list(point)
                neighbor[axis] += direction
                if 0 <= neighbor[axis] < 8:
                    adjacent[index].append(_index(*neighbor))
        masks = [0] * 8
        _spread(masks, index // 64, 1 << (index % 64))
        assert sum(mask << (64 * j) for j, mask in enumerate(masks)) == sum(
            1 << i for i in adjacent[index] + [index]
        )
    return adjacent


def _packet_indices(mask, layers):
    """Gather when it removes at least half of the layer packets."""
    if bin(mask).count("1") <= 8 * layers:
        selected = []
        while mask:
            selected.append((mask & -mask).bit_length() - 1)
            mask &= mask - 1
        return selected
    return [i for i in range(64) if mask & LAYERS[i // 16]]


def _compact(run, slot_base):
    """Pack consecutive sparse masks only when doing so saves a physical call."""
    separate = sum((count + 7) // 8 for _, _, count in run)
    together = (sum(count for _, _, count in run) + 7) // 8
    tail = bytearray()
    for brick, mask, _ in run:
        while mask:
            lane = (mask & -mask).bit_length() - 1
            mask &= mask - 1
            tail.append(64 * (brick - slot_base) + lane)
            if len(tail) == 8:
                yield [64 * slot_base + i for i in tail]
                tail.clear()
        if tail and together == separate:
            yield [64 * slot_base + i for i in tail]
            tail.clear()
    if tail:
        yield [64 * slot_base + i for i in tail]


def _slot_packets(due, start, alpha, *, count=4, halo_ready=True, evap_step=0):
    """Yield only valid numerical lanes, expanding slot-relative IDs for the oracle.

    The caller passes one contiguous span of the frozen schedule per worker,
    owner, channel and coefficient. No carry survives the end of the span.
    Events and cooldowns always consume the original due mask independently.
    """
    if type(start) is not int or type(count) is not int:
        raise ValueError("Invalid span")
    slot_base = start - start % 4
    if not (0 <= start < start + count <= min(len(due), slot_base + 4)):
        raise ValueError("Invalid span or crossing a four-brick slot")
    if halo_ready is not True:
        raise ValueError("Hold service until the complete frozen halo is available")
    if type(alpha) is not int or not 0 <= alpha <= 5461:
        raise ValueError("Invalid Q15 coefficient")
    if type(evap_step) is not int or not 0 <= evap_step <= 255:
        raise ValueError("Invalid evaporation step")
    # Negative Python integers never drain in the bit walk. Validate the
    # entire slot before emitting even the first packet or taking identity.
    masks = tuple(due[start:start + count])
    if any(type(m) is not int or not 0 <= m <= FULL for m in masks):
        raise ValueError("Invalid u64 due mask")
    # Six u8 neighbors and a u8 center guarantee |a| <= 1530.
    # Never skip the slot when evap_step > 0 (D26: calm low-alpha puddles still evaporate).
    if alpha <= 10 and evap_step == 0:
        return
    run = []
    for brick, mask in enumerate(masks, start):
        if not mask:
            continue
        layers = sum(bool(mask & layer) for layer in LAYERS)
        k = bin(mask).count("1")
        if k <= 8 * layers:
            run.append((brick, mask, k))
            continue
        yield from _compact(run, slot_base)
        run.clear()
        for layer, bits in enumerate(LAYERS):
            if mask & bits:
                first = 64 * brick + 16 * layer
                yield list(range(first, first + 8))
                yield list(range(first + 8, first + 16))
    yield from _compact(run, slot_base)


def _empty_stencil(occupied, brick, audit):
    """Check one reseeded brick against frozen active masks in the 2³ fixture.

    Occupancy must cover every nonzero gauge. Only the three interior faces
    have peers here. The three exterior faces have known zero samples.
    """
    audit["headers"] += 1
    if occupied[brick]:
        return False
    for axis, (stride, low) in enumerate(zip(STRIDES, LOW)):
        peer = brick ^ (1 << axis)
        face = low << (3 * stride) if brick & (1 << axis) else low
        audit["faces"] += 1
        if occupied[peer] & face:
            return False
    return True


def _sym_k14_corr(delta, alpha):
    """Symmetric round-half-away-from-zero K14 correction: sign(d)*((|d|*alpha + 16384) >> 15)."""
    if delta == 0 or alpha <= 10:
        return 0
    step = (abs(delta) * alpha + 16384) >> 15
    return step if delta > 0 else -step


def sym_k14_eighth(center, neighbors):
    """Exact symmetric alpha=4096 (1/8) round-half-away-from-zero stencil in [0, 255]."""
    six_c = 6 * center
    if neighbors < six_c:
        return (neighbors + 2 * center + 3) >> 3
    if neighbors > six_c:
        return (neighbors + 2 * center + 4) >> 3
    return center


def sym_k14(center, neighbors, alpha, *, evap_step=0):
    """Canonical D26 symmetric round-half-away-from-zero K14 + unconditional saturating evap_step.

    Preserves exact antisymmetry around equilibrium (delta(c, 6c-d) == -delta(c, 6c+d)),
    eliminates ghost pinning at alpha*delta == -16384, avoids naive-floor 32,768x small-alpha
    drain, and always applies unconditional evap_step even when alpha <= 10.
    """
    if alpha <= 10:
        diffused = center
    elif alpha == 4096:
        diffused = sym_k14_eighth(center, neighbors)
    else:
        delta = neighbors - 6 * center
        diffused = max(0, min(255, center + _sym_k14_corr(delta, alpha)))
    return max(0, diffused - evap_step)


def _eighth(center, neighbors, *, symmetric=True):
    """The exact alpha=4096 result lies in [0,255] without clamping."""
    if symmetric:
        return sym_k14_eighth(center, neighbors)
    return (neighbors + 2 * center + 4) >> 3


def _diffuse(adjacent, mode, audit=None, *, trial=None, evap_step=0, symmetric=True):
    rng = Random(317)
    reference = [0] * 512
    state = reference.copy()
    due = [FULL] * 8
    layer_packets = sparse_packets = 0
    alpha, reseed = 4096, 0
    for tick in range(96):
        # Alternate the two four-brick DA slots. A new event can wake a
        # neighbor whose phase has already run. Include a cold start.
        if mode == "dense":
            edits = [(i, rng.randrange(256)) for i in range(512)]
        elif mode == "local":
            edits = [(rng.randrange(512), rng.randrange(1, 17))] if tick % 4 == 0 else []
        else:
            if tick % 13 == 0:
                alpha = rng.choice([0, 1, 4096, 5461])
                reseed = tick
                due = [FULL] * 8
            edits = [(rng.randrange(512), rng.randrange(256)) for _ in range(tick % 7)]
        for i, value in edits:
            if value != state[i]:
                _spread(due, i // 64, 1 << (i % 64))
            reference[i] = state[i] = value
        start = 4 * (tick % 2)
        expected = reference.copy()
        for i in range(start * 64, (start + 4) * 64):
            neighbors = sum(reference[j] for j in adjacent[i])
            if symmetric:
                expected[i] = sym_k14(reference[i], neighbors, alpha, evap_step=evap_step)
            else:
                delta = neighbors - 6 * reference[i]
                diffused = max(0, min(255, reference[i] + (alpha * delta + 16384) // 32768))
                expected[i] = max(0, diffused - evap_step)
        result = state.copy()
        pending = due.copy()
        pending[start:start + 4] = [0] * 4
        # Count the previous per-brick policy as a separate control.
        prior = gathered = 0
        sparse_bricks = set()
        for brick in range(start, start + 4):
            mask = due[brick]
            layers = sum(bool(mask & layer) for layer in LAYERS)
            layer_packets += 2 * layers
            lanes = _packet_indices(mask, layers)
            prior += (len(lanes) + 7) // 8
            if len(lanes) <= 8 * layers:
                gathered += len(lanes)
                sparse_bricks.add(brick)
        packets = list(_slot_packets(due, start, alpha, evap_step=evap_step))
        assert len(packets) <= prior
        if audit is not None:
            audit.update(
                prior=prior,
                gathered_before=gathered,
                gathered_after=sum(i // 64 in sparse_bricks for packet in packets for i in packet),
                mixed=sum(p[0] // 64 != p[-1] // 64 for p in packets),
                identity=prior if (alpha <= 10 and evap_step == 0) else 0,
                packed=prior - len(packets) if (alpha > 10 or evap_step > 0) else 0,
            )
        numerical = due
        if trial is not None:
            before = len(packets)
            if (alpha > 10 or evap_step > 0) and tick < reseed + 2:
                # Reconstruct the eight existing header masks from the oracle.
                # A native path with no certified headers keeps the old policy.
                occupied = tuple(sum(bool(state[b + i]) << i for i in range(64))
                                 for b in range(0, 512, 64))
                numerical = due.copy()
                for b in range(start, start + 4):
                    if due[b] == FULL and _empty_stencil(occupied, b, trial):
                        numerical[b] = 0
                packets = list(_slot_packets(numerical, start, alpha, evap_step=evap_step))
            trial.update(before=before, calls=len(packets),
                         cold_before=before if tick < 2 else 0,
                         cold_after=len(packets) if tick < 2 else 0,
                         shifts=len(packets) if alpha == 4096 else 0,
                         alpha_checks=int(bool(packets)),
                         lanes=sum(map(len, packets)))
        sparse_packets += len(packets)
        changed = [0] * 8
        processed = []
        for packet in packets:
            assert 1 <= len(packet) <= 8
            for i in packet:
                brick, lane = divmod(i, 64)
                neighbors = sum(state[j] for j in adjacent[i])
                if symmetric:
                    if trial is not None and alpha == 4096:
                        value = max(0, _eighth(state[i], neighbors, symmetric=True) - evap_step)
                    else:
                        value = sym_k14(state[i], neighbors, alpha, evap_step=evap_step)
                elif trial is not None and alpha == 4096:
                    value = max(0, _eighth(state[i], neighbors, symmetric=False) - evap_step)
                else:
                    delta = neighbors - 6 * state[i]
                    correction = (((alpha * delta) >> 14) + 1) >> 1
                    value = max(0, max(0, min(255, state[i] + correction)) - evap_step)
                if not due[brick] & (1 << lane):
                    assert value == state[i]
                    continue
                processed.append(i)
                result[i] = value
                if result[i] != state[i]:
                    changed[brick] |= 1 << lane
        for brick in range(start, start + 4):
            if changed[brick]:
                _spread(pending, brick, changed[brick])
        assert processed == [
            i for i in range(start * 64, (start + 4) * 64)
            if (alpha > 10 or evap_step > 0) and numerical[i // 64] & (1 << (i % 64))
        ]
        # Reconstruct next service from scalar changes, including remote wakes.
        check = due.copy()
        check[start:start + 4] = [0] * 4
        for i, (a, b) in enumerate(zip(reference, expected)):
            if a != b:
                for j in [i] + adjacent[i]:
                    check[j // 64] |= 1 << (j % 64)
        assert pending == check, (mode, tick)
        assert result == expected, (mode, tick)
        reference, state, due = expected, result, pending
    return layer_packets, sparse_packets


# 8^3 cells with shared samples on all 4^3 octant boundaries.
MAGNITUDES = (25, 50, 90, 145, 225, 350, 575, 1050)  # thousandths of a cell
CELLS = tuple(product(range(8), repeat=3))
OFFSETS = tuple(product(range(2), repeat=3))
EDGES = tuple((i, i | bit) for bit in (1, 2, 4) for i in range(8) if not i & bit)
_CODES = {m: i for i, m in enumerate(MAGNITUDES)}
_T4 = tuple(4096 * a // (a + b) for a in MAGNITUDES for b in MAGNITUDES)


def _offset(a, b):
    """Known crossing. Native magnitudes are already three-bit codes."""
    a, b = abs(a), abs(b)
    if a in _CODES and b in _CODES:
        return _T4[8 * _CODES[a] + _CODES[b]]
    return 4096 * a // (a + b)  # scalar fixtures include zero endpoints


def _corners(cell):
    x, y, z = cell
    return tuple((x + a, y + b, z + c) for a, b, c in OFFSETS)


def _crossing(field, lo, hi):
    va, vb = field[lo], field[hi]
    if (va < 0) == (vb < 0):
        return None
    return _offset(va, vb)


def _reference_vertex(field, cell):
    """Enumerate positive edges by coordinates, independent of the edge LUT."""
    crossings = []
    for axis in range(3):
        for corner in product((0, 1), repeat=3):
            if corner[axis]:
                continue
            point = [x + d for x, d in zip(cell, corner)]
            a = field[tuple(point)]
            point[axis] += 1
            b = field[tuple(point)]
            if min(a, b) < 0 <= max(a, b):
                offset = [d * 4096 for d in corner]
                offset[axis] = (4096 * a) // (a - b)
                crossings.append(offset)
    if crossings:
        return tuple(sum(column) // len(crossings) for column in zip(*crossings))
    return None


def _sample_id(p):
    x, y, z = p
    return x + 9 * y + 81 * z


class _EdgeRing:
    """One brick and halo, one final field. Index by positive edge origin.

    Cells visited by increasing i request origins in [i, i+90]. Between
    uses of origin j every other request lies within j +/- 90, so an
    alias 96 apart cannot evict a live entry. Max tag is 728 // 96 = 7.
    """

    def __init__(self):
        self.data = [65535] * (3 * 96)
        self.misses = 0

    def read(self, field, lo, hi, *, certified=False):
        i = _sample_id(lo)
        axis = (1, 9, 81).index(_sample_id(hi) - i)
        tag, slot = divmod(i, 96)
        index = 3 * slot + axis
        entry = self.data[index]
        if entry == 65535 or entry >> 13 != tag:
            self.misses += 1
            t = _offset(field[lo], field[hi]) if certified else _crossing(field, lo, hi)
            entry = (tag << 13) | (4097 if t is None else t)
            self.data[index] = entry
        t = entry & 8191
        return None if t == 4097 else t


def _probe(field, key, scratch, audit=None):
    if scratch is None:
        result = _crossing(field, *key)
    elif isinstance(scratch, _EdgeRing):
        prior = scratch.misses
        result = scratch.read(field, *key)
        if scratch.misses == prior:
            return result
    elif key in scratch:
        return scratch[key]
    else:
        result = scratch[key] = _crossing(field, *key)
    if audit is not None and result is not None:
        audit["offsets"] += 1
    return result


def _vertex(field, cell, scratch=None, audit=None):
    points = _corners(cell)
    count, sums = 0, [0, 0, 0]
    for a, b in EDGES:
        t = _probe(field, (points[a], points[b]), scratch, audit)
        if t is None:
            continue
        count += 1
        for k in range(3):
            sums[k] += OFFSETS[a][k] * (4096 - t) + OFFSETS[b][k] * t
    if audit is not None:
        audit.update(vertices=1, crossings=count)
    return _average(count, sums)


def _average(count, sums):
    if count == 0:
        return None
    reciprocal = (1 << 19) // count
    for i, s in enumerate(sums):
        q = (s * reciprocal) >> 19
        sums[i] = q + int(s - q * count >= count)
    return tuple(sums)


def _incident(point):
    x, y, z = point
    return {(x - a, y - b, z - c) for a, b, c in OFFSETS
            if 0 <= x - a < 8 and 0 <= y - b < 8 and 0 <= z - c < 8}


def _work_cells(changed, cached):
    """A cold or incomplete brick has no proven clean cells."""
    if len(cached) != len(CELLS):
        return CELLS, True
    touched = set()
    for point in changed:
        touched.update(_incident(point))
    return touched, False


def _rebuild(old, new, changed, cached, share=True, audit=None):
    """Model a single frozen brick with halo.

    A dictionary stands for the original 3*4*5*5 u16 octant array. Sharing
    replaces repeated resets with one tagged ring, leaving singletons direct.
    """
    touched, cold = _work_cells(changed, cached)
    octants = {}
    for cell in touched:
        signs = {new[p] < 0 for p in _corners(cell)}
        if len(signs) == 1:
            cached[cell] = None
        else:
            octants.setdefault(tuple(x // 4 for x in cell), []).append(cell)
    groups = list(octants.values())
    share = share and not cold and len(changed) <= 32 and sum(len(g) > 1 for g in groups) >= 2
    if share:
        # Only share the edge memo. Vertex ownership and singleton policy stay fixed.
        combined = [cell for g in groups if len(g) > 1 for cell in g]
        groups = [combined] + [g for g in groups if len(g) == 1]
    baseline = optimized = 0
    for cells in groups:
        baseline += len(cells) * 12
        if cold or len(changed) > 32 or len(cells) == 1:
            for c in cells:
                cached[c] = _vertex(new, c, audit=audit)
                optimized += 12
            continue
        scratch = _EdgeRing() if share else {}
        reads = 0
        for cell in sorted(cells, key=_sample_id if share else None):
            points = _corners(cell)
            refresh = any((old[p] < 0) != (new[p] < 0) for p in points)
            if not refresh:
                for a, b in EDGES:
                    key = (points[a], points[b])
                    if key[0] not in changed and key[1] not in changed:
                        continue
                    reads += 1
                    if _probe(new, key, scratch, audit) is not None:
                        refresh = True
                        break
            if refresh:
                reads += 12
                cached[cell] = _vertex(new, cell, scratch, audit)
        misses = scratch.misses if share else len(scratch)
        assert misses <= (1944 if share else 300)
        optimized += misses
        if audit is not None:
            audit.update(initialized=288 if share else 300, reads=reads, writes=misses)
    return baseline, optimized


def _case_word(signs):
    """12 crossing bits, 8 endpoint bits, three 4-bit fixed coordinate sums."""
    edges = ends = 0
    fixed = [0, 0, 0]
    for bit, (a, b) in enumerate(EDGES):
        if (signs >> a ^ signs >> b) & 1:
            edges |= 1 << bit
            ends |= (1 << a) | (1 << b)
            for axis in range(3):
                fixed[axis] += OFFSETS[a][axis]
    assert max(fixed) <= 8
    return edges | (ends << 12) | sum(n << (20 + 4 * k) for k, n in enumerate(fixed))


_CASES = tuple(_case_word(i) for i in range(128))
_CASES_256 = tuple(_case_word(i) for i in range(256))


def _header_active_lanes(state, due, start, alpha, adjacent, *, evap_step=0, symmetric=True):
    """Filter due lanes using 2-bit magnitude-band masks inside the 32 B brick header.

    Layout inside the existing 32-byte brick header (0 extra occupancy reads):
      occ: u64 (8 B, val > 0), m1: u64 (8 B, val >= 2), m2: u64 (8 B, val >= 4),
      lmax: [u8; 4] (4 B) -> 28 B <= 32 B.
    Exact interval bands: 0 -> [0,0], occ&~m1 -> [1,1], m1&~m2 -> [2,min(3,lmax)], m2 -> [4,lmax].
    Uses symmetric round-half-away-from-zero K14 bounds by default so alpha*delta == -16384
    is never silently skipped, and never skips occupied cells when evap_step > 0 (even at alpha <= 10).
    """
    if alpha <= 10 and evap_step == 0:
        return []
    occ = [sum((state[64 * b + i] > 0) << i for i in range(64)) for b in range(8)]
    m1 = [sum((state[64 * b + i] >= 2) << i for i in range(64)) for b in range(8)]
    m2 = [sum((state[64 * b + i] >= 4) << i for i in range(64)) for b in range(8)]
    lmax = [[max(state[64 * b + 16 * l:64 * b + 16 * (l + 1)]) for l in range(4)] for b in range(8)]
    active = []
    for brick in range(start, start + 4):
        mask = due[brick]
        while mask:
            lane = (mask & -mask).bit_length() - 1
            mask &= mask - 1
            i = 64 * brick + lane
            bit = 1 << lane
            if not (occ[brick] & bit):
                lb_c = ub_c = 0
            elif not (m1[brick] & bit):
                lb_c = ub_c = 1
            elif not (m2[brick] & bit):
                lb_c = 2
                ub_c = min(3, lmax[brick][lane // 16])
            else:
                lb_c = 4
                ub_c = lmax[brick][lane // 16]
            if evap_step > 0 and ub_c > 0:
                active.append(i)
                continue
            if alpha <= 10:
                continue
            lb_n = ub_n = 0
            for j in adjacent[i]:
                jb, jl = divmod(j, 64)
                jbit = 1 << jl
                if not (occ[jb] & jbit):
                    continue
                if not (m1[jb] & jbit):
                    lb_n += 1
                    ub_n += 1
                elif not (m2[jb] & jbit):
                    lb_n += 2
                    ub_n += min(3, lmax[jb][jl // 16])
                else:
                    lb_n += 4
                    ub_n += lmax[jb][jl // 16]
            if symmetric:
                lb_corr = _sym_k14_corr(lb_n - 6 * ub_c, alpha)
                ub_corr = _sym_k14_corr(ub_n - 6 * lb_c, alpha)
            else:
                lb_corr = (alpha * (lb_n - 6 * ub_c) + 16384) // 32768
                ub_corr = (alpha * (ub_n - 6 * lb_c) + 16384) // 32768
            if lb_corr != 0 or ub_corr != 0:
                active.append(i)
    return active


def _diffuse_fused(adjacent, mode, *, width=8, audit=None, evap_step=0, symmetric=True):
    """Inline-header interval skip + same-unit 8-lane SIMD K14 packets.

    Uses the exact same 8-lane packet unit as baseline (width=8) with zero
    unit-shifting. Bit-exact against the scalar reference oracle on every tick.
    """
    rng = Random(317)
    reference = [0] * 512
    state = reference.copy()
    due = [FULL] * 8
    layer_packets = fused_packets = 0
    alpha = 4096
    for tick in range(96):
        if mode == "dense":
            edits = [(i, rng.randrange(256)) for i in range(512)]
        elif mode == "local":
            edits = [(rng.randrange(512), rng.randrange(1, 17))] if tick % 4 == 0 else []
        else:
            if tick % 13 == 0:
                alpha = rng.choice([0, 1, 4096, 5461])
                due = [FULL] * 8
            edits = [(rng.randrange(512), rng.randrange(256)) for _ in range(tick % 7)]
        for i, value in edits:
            if value != state[i]:
                _spread(due, i // 64, 1 << (i % 64))
            reference[i] = state[i] = value
        start = 4 * (tick % 2)
        expected = reference.copy()
        for i in range(start * 64, (start + 4) * 64):
            neighbors = sum(reference[j] for j in adjacent[i])
            if symmetric:
                expected[i] = sym_k14(reference[i], neighbors, alpha, evap_step=evap_step)
            else:
                delta = neighbors - 6 * reference[i]
                diffused = max(0, min(255, reference[i] + (alpha * delta + 16384) // 32768))
                expected[i] = max(0, diffused - evap_step)
        for brick in range(start, start + 4):
            mask = due[brick]
            layers = sum(bool(mask & layer) for layer in LAYERS)
            layer_packets += 2 * layers
        active = _header_active_lanes(
            state, due, start, alpha, adjacent, evap_step=evap_step, symmetric=symmetric
        )
        packets = (len(active) + width - 1) // width
        fused_packets += packets
        if audit is not None:
            prior_packets = len(list(_slot_packets(due, start, alpha, evap_step=evap_step)))
            audit.update(before=prior_packets, calls=packets, lanes=len(active), extra_reads=0)
        result = state.copy()
        pending = due.copy()
        pending[start:start + 4] = [0] * 4
        changed = [0] * 8
        for i in active:
            brick, lane = divmod(i, 64)
            neighbors = sum(state[j] for j in adjacent[i])
            if symmetric:
                value = sym_k14(state[i], neighbors, alpha, evap_step=evap_step)
            elif alpha == 4096:
                value = max(0, _eighth(state[i], neighbors, symmetric=False) - evap_step)
            else:
                delta = neighbors - 6 * state[i]
                correction = (((alpha * delta) >> 14) + 1) >> 1
                value = max(0, max(0, min(255, state[i] + correction)) - evap_step)
            result[i] = value
            if value != state[i]:
                changed[brick] |= 1 << lane
        for brick in range(start, start + 4):
            if changed[brick]:
                _spread(pending, brick, changed[brick])
        check = due.copy()
        check[start:start + 4] = [0] * 4
        for i, (a, b) in enumerate(zip(reference, expected)):
            if a != b:
                for j in [i] + adjacent[i]:
                    check[j // 64] |= 1 << (j % 64)
        assert result == expected, (mode, tick)
        assert pending == check, (mode, tick)
        reference, state, due = expected, result, pending
    return layer_packets, fused_packets


def _edge_first_rebuild(old, new, changed, cached, audit=None):
    """256-entry sign-byte LUT + stateless axis-separated edge-first streaming.

    Evaluates each unique active crossing edge at most once per brick pass,
    skipping equal-magnitude crossings (|a| == |b| => 2048 identically). Nothing
    persists between passes. The pass keeps one accumulator for each active cell
    and three edge lists, reported as scratch_bytes.
    """
    touched, cold = _work_cells(changed, cached)
    active_cells = []
    sums_map = {}
    counts_map = {}
    axis_edges = (set(), set(), set())
    for cell in touched:
        points = _corners(cell)
        signs = sum((new[p] < 0) << i for i, p in enumerate(points))
        if signs in (0, 255):
            cached[cell] = None
            continue
        word = _CASES_256[signs]
        if not cold and len(changed) <= 32:
            edited = sum((p in changed) << i for i, p in enumerate(points))
            if not (edited & (word >> 12)):
                if all((old[p] < 0) == (new[p] < 0) for p in points):
                    continue
        mask = word & 4095
        n = bin(mask).count("1")
        active_cells.append(cell)
        sums_map[cell] = [((word >> (20 + 4 * k)) & 15) << 12 for k in range(3)]
        counts_map[cell] = n
        m = mask
        while m:
            edge = (m & -m).bit_length() - 1
            m &= m - 1
            a, b = EDGES[edge]
            axis = 2 - edge // 4
            axis_edges[axis].add((points[a], points[b]))
    # Stateless axis-separated streaming pass: each crossing edge evaluated once
    # per tick, accumulated directly into its up-to-4 incident active cells.
    edge_tests = 0
    for axis, edges in enumerate(axis_edges):
        for lo, hi in edges:
            va, vb = new[lo], new[hi]
            if abs(va) == abs(vb):
                t = 2048
            else:
                t = _offset(va, vb)
                edge_tests += 1
            x, y, z = lo
            if axis == 0:
                incidents = ((x, y - dy, z - dz) for dy in (0, 1) for dz in (0, 1))
            elif axis == 1:
                incidents = ((x - dx, y, z - dz) for dx in (0, 1) for dz in (0, 1))
            else:
                incidents = ((x - dx, y - dy, z) for dx in (0, 1) for dy in (0, 1))
            for cell in incidents:
                if cell in sums_map:
                    sums_map[cell][axis] += t
    for cell in active_cells:
        cached[cell] = _average(counts_map[cell], sums_map[cell])
    if audit is not None:
        audit.update(
            offsets=edge_tests,
            old_offsets=sum(counts_map.values()),
            vertices=len(active_cells),
            # Edges stream in axis order, so each active cell keeps a u16 count and three u32
            # sums until its last edge. Each distinct edge needs a u16 ID in its axis list.
            scratch_bytes=len(active_cells) * (2 + 12) + 2 * sum(map(len, axis_edges)),
        )
    return len(active_cells) * 12, edge_tests


def _carve_edge_first(mode, audit=None):
    """Run the 12-tick Surface Nets workload with stateless edge-first streaming."""
    rng = Random(271)
    field = {p: (1 if p[2] >= 3 else -1) * rng.choice(MAGNITUDES)
             for p in product(range(9), repeat=3)}
    cached = {c: _reference_vertex(field, c) for c in CELLS}
    baseline = optimized = 0
    for tick in range(12):
        updated = field.copy()
        if mode == "dense":
            selected = list(field)
        elif mode == "brush":
            selected = [(x, y, z) for x, y, z in product((3, 4), (4, 5), range(1, 7))]
        else:
            selected = rng.sample(list(field), 1 + tick * 2)
        for p in selected:
            negative = field[p] < 0
            if mode == "mixed" and rng.randrange(3) == 0:
                negative = not negative
            updated[p] = (-1 if negative else 1) * rng.choice(MAGNITUDES)
        changed = {p for p in selected if updated[p] != field[p]}
        control = cached.copy()
        base, _ = _rebuild(field, updated, changed, control, share=False)
        _, after = _edge_first_rebuild(field, updated, changed, cached, audit=audit)
        oracle = {c: _reference_vertex(updated, c) for c in CELLS}
        assert cached == oracle and cached == control, (mode, tick)
        baseline += base
        optimized += after
        field = updated
    return baseline, optimized


def _case_rebuild(old, new, changed, cached, audit, *, share):
    """Consume the eight sign bits already needed to cull uniform cells.

    The optional ring is private to this traversal. Its misses only see
    proven crossings. The no-ring variant uses the same case words.
    """
    touched, cold = _work_cells(changed, cached)
    audit.update(samples=len(changed), touched=len(touched))
    ring = None
    for cell in sorted(touched, key=_sample_id):
        points = _corners(cell)
        signs = sum((new[p] < 0) << i for i, p in enumerate(points))
        if signs in (0, 255):
            cached[cell] = None
            continue
        audit["cases"] += 1
        word = _CASES[signs if signs < 128 else 255 ^ signs]
        if not cold and len(changed) <= 32:
            # Invisible edits may be skipped only while every sign stays
            # fixed. A flip at an interior corner can remove an old crossing.
            edited = sum((p in changed) << i for i, p in enumerate(points))
            audit["edit_masks"] += 1
            if not (edited & (word >> 12)):
                audit["sign_checks"] += 1
                if all((old[p] < 0) == (new[p] < 0) for p in points):
                    continue
        if share and ring is None:
            ring = _EdgeRing()
            audit["initialized"] += len(ring.data)
        sums = [((word >> (20 + 4 * k)) & 15) << 12 for k in range(3)]
        mask = word & 4095
        n = bin(mask).count("1")
        audit.update(vertices=1, crossings=n)
        while mask:
            edge = (mask & -mask).bit_length() - 1
            mask &= mask - 1
            a, b = EDGES[edge]
            lo, hi = points[a], points[b]
            if ring is None:
                t = _offset(new[lo], new[hi])
                audit["offsets"] += 1
            else:
                t = ring.read(new, lo, hi, certified=True)
                audit["reads"] += 1
            # EDGES lists four z, four y, then four x edges. All other
            # coordinates have already contributed their fixed 0 or 4096.
            sums[2 - edge // 4] += t
        cached[cell] = _average(n, sums)
    if ring is not None:
        audit.update(writes=ring.misses, offsets=ring.misses)


def _carve(mode, audit=None, *, trial=None, share=True):
    rng = Random(271)
    # The plane is deliberately off an octant boundary. Mixed inputs flip
    # signs and can expose previously hidden edits.
    field = {p: (1 if p[2] >= 3 else -1) * rng.choice(MAGNITUDES)
             for p in product(range(9), repeat=3)}
    cached = {c: _reference_vertex(field, c) for c in CELLS}
    baseline = optimized = 0
    for tick in range(12):
        updated = field.copy()
        if mode == "dense":
            selected = list(field)
        elif mode == "brush":
            selected = [(x, y, z) for x, y, z in product((3, 4), (4, 5), range(1, 7))]
        else:
            selected = rng.sample(list(field), 1 + tick * 2)
        for p in selected:
            negative = field[p] < 0
            if mode == "mixed" and rng.randrange(3) == 0:
                negative = not negative
            updated[p] = (-1 if negative else 1) * rng.choice(MAGNITUDES)
        changed = {p for p in selected if updated[p] != field[p]}
        control = cached.copy()
        if trial is not None:
            candidate = cached.copy()
            _case_rebuild(field, updated, changed, candidate, trial, share=share)
        local, shared = Counter(), Counter()
        base, prior = _rebuild(field, updated, changed, control, share=False, audit=local)
        before, after = _rebuild(field, updated, changed, cached, audit=shared)
        assert base == before and after <= prior <= before and cached == control
        assert local["reads"] == shared["reads"] and local["writes"] >= shared["writes"]
        assert local["initialized"] >= shared["initialized"]
        if trial is not None:
            assert candidate == cached, (mode, tick)
            trial.update(old_offsets=shared["offsets"], old_crossings=shared["crossings"],
                         old_vertices=shared["vertices"])
        if audit is not None:
            audit.update(
                prior=prior,
                reads=shared["reads"],
                init_before=local["initialized"],
                init_after=shared["initialized"],
                writes_before=local["writes"],
                writes_after=shared["writes"],
            )
        oracle = {c: _reference_vertex(updated, c) for c in CELLS}
        baseline += before
        optimized += after
        assert cached == oracle, (mode, tick)
        field = updated
    return baseline, optimized


def _check_bounds():
    for alpha in range(11):
        assert all(_sym_k14_corr(a, alpha) == 0 for a in range(-1530, 1531))
        assert all((alpha * a + 16384) // 32768 == 0 for a in range(-1530, 1531))
    assert [_sym_k14_corr(a, 11) for a in (-1530, 1530)] == [-1, 1]
    assert [(11 * a + 16384) // 32768 for a in (-1530, 1530)] == [-1, 1]
    # A full brick must evaluate 3*8*9*9 distinct edges once, including
    # 4096, zero and absent offsets. All tags, aliases and seams are visited.
    rng = Random(197)
    field = {p: rng.choice((0, 25, -50)) for p in product(range(9), repeat=3)}
    ring = _EdgeRing()
    for c in sorted(CELLS, key=_sample_id):
        points = _corners(c)
        for a, b in EDGES:
            lo, hi = points[a], points[b]
            assert ring.read(field, lo, hi) == _crossing(field, lo, hi)
    assert ring.misses == 1944


def run():
    _check_bounds()
    for n in range(1, 13):
        reciprocal = (1 << 19) // n
        for s in range(n * 4096 + 1):
            q = (s * reciprocal) >> 19
            assert q + int(s - q * n >= n) == s // n
    adjacent = _neighbors()
    rows = []
    for mode in ("local", "dense", "mixed"):
        # The canonical D26 stencil is symmetric. Tests keep the asymmetric one as a historical control.
        baseline, optimized = _diffuse_fused(adjacent, mode, width=8, symmetric=True)
        assert 0 < optimized <= baseline
        if mode == "dense":
            assert optimized == baseline
        rows.append(dict(
            name="FD2 " + mode, unit="K14 packets",
            fixture="96 slots, 8 bricks, symmetric D26 K14, dirty layers vs 2-bit brick-header magnitude-band skip (occ/m1/m2/lmax in 28 B <= 32 B header) + "
                    "same-slot 8-lane packing incl padding and identity cases",
            baseline=baseline, optimized=optimized,
        ))
    for mode in ("brush", "dense", "mixed"):
        audit = Counter()
        baseline, optimized = _carve_edge_first(mode, audit=audit)
        assert 0 < optimized <= baseline
        rows.append(dict(
            name="BS2 " + mode, unit="edge tests",
            fixture="12 edits, 8³ cells, incident vs 256-entry sign-byte LUT + stateless "
                    "axis-separated edge-first streaming (nothing persists, equal-mag skip). "
                    f"The 12 passes touch {audit['scratch_bytes']:,} B of cell accumulators and edge IDs.",
            baseline=baseline, optimized=optimized,
        ))
    return rows


if __name__ == "__main__":
    print(run())
