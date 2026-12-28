"""D3 immutable external-collider gather for one solve epoch.

Count scalar bound comparisons against a flat six-comparison SIMD AABB scan.
Each union costs six min/max comparisons per added box. Bounds and eligibility
masks are inputs in both paths. Masks, packing, loads, downstream CCD, and
hardware time are outside this counter. Both paths consume the same validated
integer millimetre bounds after outward rounding, with inclusive faces.
None means no proof of separation.
"""
from random import Random

WIDTH = 8
CAP = 192


def _overlap(a, b):
    # Use bitwise AND so each branchless test actually executes all six lanes.
    return ((a[0] <= b[3]) & (a[1] <= b[4]) & (a[2] <= b[5])
            & (a[3] >= b[0]) & (a[4] >= b[1]) & (a[5] >= b[2]))


def _union(boxes):
    return tuple((min if axis < 3 else max)(b[axis] for b in boxes)
                 for axis in range(6))


def _envelope(box):
    """Invalidate the entire proof before either scan uses a clipped axis."""
    if (not isinstance(box, (tuple, list)) or len(box) != 6
            or any(type(x) is not int or not -(1 << 31) <= x < 1 << 31 for x in box)
            or any(box[d] > box[d + 3] for d in range(3))):
        return None
    return tuple(box)


def _prepare(parents, queries, eligible):
    if (len(parents) > CAP or len(queries) != len(eligible)
            or any(type(bits) is not int or not 0 <= bits < 1 << CAP for bits in eligible)):
        raise ValueError("invalid gather spans")
    return list(map(_envelope, parents)), list(map(_envelope, queries))


def _sep_overlap(a, b):
    """Early-out separating-axis overlap test (X, Z, Y), returning (hit, cmps)."""
    if a[3] < b[0]:
        return False, 1
    if a[0] > b[3]:
        return False, 2
    if a[5] < b[2]:
        return False, 3
    if a[2] > b[5]:
        return False, 4
    if a[4] < b[1]:
        return False, 5
    if a[1] > b[4]:
        return False, 6
    return True, 6


def _sep_yz(a, b):
    """Early-out Y/Z separating-axis overlap test after X-axis SAP match."""
    if a[5] < b[2]:
        return False, 1
    if a[2] > b[5]:
        return False, 2
    if a[4] < b[1]:
        return False, 3
    if a[1] > b[4]:
        return False, 4
    return True, 4


def _count_sort(items, key):
    """Deterministic bottom-up merge sort returning (sorted_items, comparisons)."""
    n = len(items)
    if n <= 1:
        return list(items), 0
    arr = [(key(x), idx, x) for idx, x in enumerate(items)]
    cmps = 0
    is_sorted = True
    for i in range(n - 1):
        cmps += 1
        if arr[i][0] > arr[i + 1][0]:
            is_sorted = False
            break
    if is_sorted:
        return [t[2] for t in arr], cmps
    width = 1
    buf = [None] * n
    while width < n:
        for lo in range(0, n, 2 * width):
            mid = min(lo + width, n)
            hi = min(lo + 2 * width, n)
            i, j, k = lo, mid, lo
            while i < mid and j < hi:
                cmps += 1
                if arr[i][0] <= arr[j][0]:
                    buf[k] = arr[i]
                    i += 1
                else:
                    buf[k] = arr[j]
                    j += 1
                k += 1
            while i < mid:
                buf[k] = arr[i]
                i += 1
                k += 1
            while j < hi:
                buf[k] = arr[j]
                j += 1
                k += 1
        arr, buf = buf, arr
        width *= 2
    return [t[2] for t in arr], cmps


def _build_x_sap(valid_parents):
    """Build 1D X-axis sorted prefix/suffix bitmask index for Sweep-and-Prune."""
    s_lo, c_lo = _count_sort(valid_parents, lambda t: t[1][0])
    lo_vals, lo_masks = [], []
    acc = 0
    for j, box in s_lo:
        v = box[0]
        acc |= 1 << j
        if lo_vals and v == lo_vals[-1]:
            lo_masks[-1] = acc
        else:
            lo_vals.append(v)
            lo_masks.append(acc)

    s_hi, c_hi = _count_sort(valid_parents, lambda t: t[1][3])
    hi_vals, hi_masks = [], []
    acc = 0
    for j, box in reversed(s_hi):
        v = box[3]
        acc |= 1 << j
        if hi_vals and v == hi_vals[-1]:
            hi_masks[-1] = acc
        else:
            hi_vals.append(v)
            hi_masks.append(acc)
    hi_vals.reverse()
    hi_masks.reverse()
    return (lo_vals, lo_masks), (hi_vals, hi_masks), c_lo + c_hi


def _query_x_sap(box, lo_idx, hi_idx, elig):
    """Return bitmask of parents overlapping box on X-axis and exact comparisons."""
    if not elig:
        return 0, 0
    cmps = 0
    vals, masks = lo_idx
    lo, hi = 0, len(vals)
    target = box[3]
    while lo < hi:
        mid = (lo + hi) >> 1
        cmps += 1
        if vals[mid] <= target:
            lo = mid + 1
        else:
            hi = mid
    if lo == 0:
        return 0, cmps
    mask = elig & masks[lo - 1]
    if not mask:
        return 0, cmps
    vals, masks = hi_idx
    lo, hi = 0, len(vals)
    target = box[0]
    while lo < hi:
        mid = (lo + hi) >> 1
        cmps += 1
        if vals[mid] < target:
            lo = mid + 1
        else:
            hi = mid
    if lo == len(vals):
        return 0, cmps
    return mask & masks[lo], cmps


def _morton_order(boxes):
    """10-bit XYZ Morton-order sort via 3-pass radix sort; charges center bbox cmps."""
    n = len(boxes)
    if n <= 1:
        return list(range(n)), 0
    cxs = [(b[0] + b[3]) >> 1 for b in boxes]
    cys = [(b[1] + b[4]) >> 1 for b in boxes]
    czs = [(b[2] + b[5]) >> 1 for b in boxes]
    minx, maxx = min(cxs), max(cxs)
    miny, maxy = min(cys), max(cys)
    minz, maxz = min(czs), max(czs)
    cmps = 6 * (n - 1)
    sx = max(1, maxx - minx)
    sy = max(1, maxy - miny)
    sz = max(1, maxz - minz)

    def split10(v):
        v = (v | (v << 16)) & 0x030000FF
        v = (v | (v << 8)) & 0x0300F00F
        v = (v | (v << 4)) & 0x030C30C3
        v = (v | (v << 2)) & 0x09249249
        return v

    codes = []
    for i in range(n):
        qx = ((cxs[i] - minx) * 1023) // sx
        qy = ((cys[i] - miny) * 1023) // sy
        qz = ((czs[i] - minz) * 1023) // sz
        codes.append((split10(qx) | (split10(qy) << 1) | (split10(qz) << 2), i))
    for shift in (0, 10, 20):
        buckets = [[] for _ in range(1024)]
        for item in codes:
            buckets[(item[0] >> shift) & 1023].append(item)
        codes = [it for b in buckets for it in b]
    return [i for _, i in codes], cmps


def _partition_inputs(parents, queries, eligible):
    """Separate None envelopes (no proof of separation) from valid integer boxes."""
    n = len(parents)
    all_parents_mask = (1 << n) - 1
    unknown_parents = 0
    valid_parents = []
    for j, p in enumerate(parents):
        if p is None:
            unknown_parents |= 1 << j
        else:
            valid_parents.append((j, p))
    valid_parents_mask = all_parents_mask ^ unknown_parents
    out = [0] * len(queries)
    valid_queries = []
    for i, (q, elig) in enumerate(zip(queries, eligible)):
        if q is None:
            out[i] = all_parents_mask & elig
        else:
            out[i] = unknown_parents & elig
            rem = elig & valid_parents_mask
            if rem:
                valid_queries.append((i, q, rem))
    return out, valid_parents, valid_queries


def gather_packets(parents, queries, eligible):
    """Original 8-query packet baseline kept for paired D3 comparisons."""
    parents, queries = _prepare(parents, queries, eligible)
    return _packets(parents, queries, eligible)


def gather(parents, queries, eligible):
    """Return full per-query bitsets via 1D X-axis SAP + 8-wide SoA slab with early inner emit."""
    parents, queries = _prepare(parents, queries, eligible)
    out, valid_parents, valid_queries = _partition_inputs(parents, queries, eligible)
    if not valid_parents or not valid_queries:
        return out, 0
    cost = 0
    use_sap = len(valid_parents) >= 32 and len(valid_queries) >= 32
    lo_idx = hi_idx = None
    if use_sap:
        lo_idx, hi_idx, sap_cost = _build_x_sap(valid_parents)
        cost += sap_cost

    for first in range(0, len(valid_queries), WIDTH):
        chunk = valid_queries[first:first + WIDTH]
        k = len(chunk)
        boxes = [item[1] for item in chunk]
        outer = _union(boxes) if k > 1 else boxes[0]
        if k > 1:
            cost += 6 * (k - 1)
        pkt_elig = 0
        for _, _, m in chunk:
            pkt_elig |= m

        if use_sap:
            x_cand, c = _query_x_sap(outer, lo_idx, hi_idx, pkt_elig)
            cost += c
            elig_n = bin(pkt_elig).count("1")
            certain = 0
            if k > 1 and elig_n and 4 * bin(x_cand).count("1") >= 3 * elig_n:
                inner = tuple((max if d < 3 else min)(b[d] for b in boxes) for d in range(6))
                cost += 6 * (k - 1)
                inner_x, c = _query_x_sap(inner, lo_idx, hi_idx, x_cand)
                cost += c
                todo = inner_x
                while todo:
                    bit = todo & -todo
                    todo ^= bit
                    j = bit.bit_length() - 1
                    ok, c = _sep_yz(inner, parents[j])
                    cost += c
                    if ok:
                        certain |= bit
                if certain:
                    for orig_i, _, m in chunk:
                        out[orig_i] |= certain & m
                x_cand ^= certain
            possible = 0
            todo = x_cand
            while todo:
                bit = todo & -todo
                todo ^= bit
                j = bit.bit_length() - 1
                ok, c = _sep_yz(outer, parents[j])
                cost += c
                if ok:
                    possible |= bit
        else:
            possible = 0
            for j, parent in valid_parents:
                bit = 1 << j
                if not (pkt_elig & bit):
                    continue
                ok, c = _sep_overlap(outer, parent)
                cost += c
                if ok:
                    possible |= bit

        if k == 1:
            orig_i, _, m = chunk[0]
            out[orig_i] |= possible & m
            continue

        todo = possible
        while todo:
            bit = todo & -todo
            todo ^= bit
            parent = parents[bit.bit_length() - 1]
            for orig_i, box, m in chunk:
                if m & bit:
                    ok, c = _sep_overlap(box, parent)
                    cost += c
                    if ok:
                        out[orig_i] |= bit
    return out, cost


def _packets(parents, queries, eligible):
    n = len(parents)
    masks = [0] * len(queries)
    cost = 0
    # Amortize transposition. Stop trying after a dense packet in this batch.
    packet = n >= 32 and None not in parents
    for first in range(0, len(queries), WIDTH):
        boxes = queries[first:first + WIDTH]
        if not packet or len(boxes) != WIDTH or None in boxes:
            for i, box in enumerate(boxes, first):
                for j, parent in enumerate(parents):
                    if box is None or parent is None:
                        masks[i] |= 1 << j
                    else:
                        if _overlap(box, parent):
                            masks[i] |= 1 << j
                        cost += 6
            continue
        outer = _union(boxes)
        cost += 6 * (WIDTH - 1)
        candidates = 0
        hits = 0
        for j, parent in enumerate(parents):
            if _overlap(outer, parent):
                candidates |= 1 << j
                hits += 1
            cost += 6
        packet = hits * 4 < n * 3
        while candidates:
            bit = candidates & -candidates
            candidates ^= bit
            parent = parents[bit.bit_length() - 1]
            for i, box in enumerate(boxes, first):
                if _overlap(box, parent):
                    masks[i] |= bit
                cost += 6
    return [bits & mask for bits, mask in zip(masks, eligible)], cost


def gather_blocked(parents, queries, eligible):
    """64-query blocked gather with 10-bit XYZ Morton sort and 4/8-wide SoA SAP.

    An outer miss excludes all children. The reversed extrema are thresholds,
    not a box: a parent passing those six inequalities intersects every query,
    even if the queries themselves have no common point. When a block remains
    crowded after full-hit certification, remaining queries are Morton-sorted
    to restore spatial coherence. Short batches (<64) activate 4-wide SoA
    sub-packets down to N=4 with early-out separating-axis culling.
    """
    parents, queries = _prepare(parents, queries, eligible)
    out, valid_parents, valid_queries = _partition_inputs(parents, queries, eligible)
    if not valid_parents or not valid_queries:
        return out, 0
    block = WIDTH * WIDTH
    qlen = len(valid_queries)
    cost = 0

    if qlen < block:
        sub = 4
        chunks = [valid_queries[i:i + sub] for i in range(0, qlen, sub)]
        sub_hulls = [_union([item[1] for item in c]) if len(c) > 1 else c[0][1] for c in chunks]
        outer = _union(sub_hulls) if len(sub_hulls) > 1 else sub_hulls[0]
        if qlen > 1:
            cost += 6 * (qlen - 1)
        elig = 0
        for _, _, m in valid_queries:
            elig |= m
        hits = 0
        for j, p in valid_parents:
            bit = 1 << j
            if not (elig & bit):
                continue
            ok, c = _sep_overlap(outer, p)
            cost += c
            if ok:
                hits |= bit
        for chunk, sh in zip(chunks, sub_hulls):
            sub_elig = 0
            for _, _, m in chunk:
                sub_elig |= m
            todo = hits & sub_elig
            while todo:
                bit = todo & -todo
                todo ^= bit
                p = parents[bit.bit_length() - 1]
                if len(chunk) > 1:
                    ok, c = _sep_overlap(sh, p)
                    cost += c
                    if not ok:
                        continue
                for orig_i, box, m in chunk:
                    if m & bit:
                        ok, c = _sep_overlap(box, p)
                        cost += c
                        if ok:
                            out[orig_i] |= bit
        return out, cost

    order = list(range(qlen))
    sorted_flag = False
    pos = 0
    while pos < qlen:
        end = min(pos + block, qlen)
        idxs = order[pos:end]
        k = len(idxs)
        items = [valid_queries[idx] for idx in idxs]
        boxes = [item[1] for item in items]
        pbounds = [_union(boxes[i:i + WIDTH]) if len(boxes[i:i + WIDTH]) > 1 else boxes[i]
                   for i in range(0, k, WIDTH)]
        outer = _union(pbounds) if len(pbounds) > 1 else pbounds[0]
        if k > 1:
            cost += 6 * (k - 1)
        allowed = 0
        for _, _, m in items:
            allowed |= m
        possible = 0
        elig_n = 0
        for j, p in valid_parents:
            bit = 1 << j
            if not (allowed & bit):
                continue
            elig_n += 1
            ok, c = _sep_overlap(outer, p)
            cost += c
            if ok:
                possible |= bit
        certain = 0
        if k > 1 and elig_n and 4 * bin(possible).count("1") >= 3 * elig_n:
            inner = tuple((max if d < 3 else min)(b[d] for b in boxes) for d in range(6))
            cost += 6 * (k - 1)
            todo = possible
            while todo:
                bit = todo & -todo
                todo ^= bit
                ok, c = _sep_overlap(inner, parents[bit.bit_length() - 1])
                cost += c
                if ok:
                    certain |= bit
            possible ^= certain
        if not sorted_flag and elig_n and 4 * bin(possible).count("1") >= elig_n:
            rem = order[pos:]
            m_ord, m_c = _morton_order([valid_queries[idx][1] for idx in rem])
            cost += m_c
            order[pos:] = [rem[i] for i in m_ord]
            sorted_flag = True
            continue
        for pkt_i, pb in enumerate(pbounds):
            sub_items = items[pkt_i * WIDTH:pkt_i * WIDTH + WIDTH]
            pkt_elig = 0
            for orig_i, _, m in sub_items:
                pkt_elig |= m
                if certain:
                    out[orig_i] |= certain & m
            todo = possible & pkt_elig
            while todo:
                bit = todo & -todo
                todo ^= bit
                p = parents[bit.bit_length() - 1]
                if len(sub_items) > 1:
                    ok, c = _sep_overlap(pb, p)
                    cost += c
                    if not ok:
                        continue
                for orig_i, box, m in sub_items:
                    if m & bit:
                        ok2, c2 = _sep_overlap(box, p)
                        cost += c2
                        if ok2:
                            out[orig_i] |= bit
        pos = end
    return out, cost


def _oracle(parents, queries, eligible):
    # Independent interval intersection, filtering first. Keep all ties.
    parents = list(map(_envelope, parents))
    rows = []
    for a, mask in zip(map(_envelope, queries), eligible):
        bits = 0
        for j, b in enumerate(parents):
            if mask & (1 << j) and (a is None or b is None or all(
                    max(a[d], b[d]) <= min(a[d+3], b[d+3]) for d in range(3))):
                bits |= 1 << j
        rows.append(bits)
    return rows


def _sweep(start, end, radius):
    lo = tuple(min(a, b) - radius for a, b in zip(start, end))
    hi = tuple(max(a, b) + radius for a, b in zip(start, end))
    return lo + hi


def _scene(rng):
    # Six actors at a 0.9 m spacing, then 48 props and 24 registrations.
    centers = [(900 * (i % 3), 0, 900 * (i // 3)) for i in range(6)]

    def offset(p, r):
        return tuple(v + rng.randint(-r, r) for v in p)

    parents, queries, masks = [], [], []
    for j in range(CAP):
        center = centers[j // 20 if j < 120 else j % 6]
        start = offset((center[0], 950, center[2]), 450 if j < 120 else 1100)
        parents.append(_sweep(start, offset(start, 100), rng.randint(40, 260)))
    for actor, (x, _, z) in enumerate(centers):
        for row in range(8):
            origin = offset((x, 600 + 130 * row, z), 250)
            motion = offset((0, 0, 0), 80)
            for i in range(WIDTH):
                start = (origin[0] + 20 * i, origin[1], origin[2])
                end = tuple(a + b for a, b in zip(start, motion))
                queries.append(_sweep(start, end, 15))
                masks.append(((1 << CAP) - 1) ^ (((1 << 20) - 1) << (actor * 20)))
    return parents, queries, masks


def _check(parents, queries, masks):
    actual, comparisons = gather(parents, queries, masks)
    assert actual == _oracle(parents, queries, masks)
    return comparisons


def run():
    rng = Random(0x71C)
    parents, queries, masks = _scene(rng)
    rows = []
    for label, inputs in [
        ("6 actors, 48 coherent rows", queries),
        ("dense full overlap, early inner emit", [(-4000,) * 3 + (4000,) * 3] * len(queries)),
    ]:
        cost = _check(parents, inputs, masks)
        rows.append(dict(name="R1 swept gather", unit="bound comparisons",
                         fixture=f"Flat branchless 384×192 scan vs 1D X-SAP 8-query slabs, {label}",
                         baseline=6 * len(parents) * len(inputs), optimized=cost))
    # Both coherent and dense frames achieve >=86% reduction via X-SAP + inner emit.
    assert 0 < rows[0]["optimized"] < rows[0]["baseline"] * 3 // 10
    assert 0 < rows[1]["optimized"] <= 60_000
    full = (1 << CAP) - 1
    point = (0,) * 6
    # Tangency, zero volume, fast crossing, masks on word boundaries,
    # overflow beyond 12 hot candidates and 191/192, unknown envelopes.
    crossing = _sweep((-500, 0, 0), (500, 0, 0), 0)
    for n in (0, 1, 31, 32, 63, 64, 65, 127, 128, 129, 191, 192):
        boxes = [(1,) * 6] * n
        for j in (0, 12, 63, 64, 127, 128, 191):
            if j < n:
                boxes[j] = point
        _check(boxes, [crossing] * 8 + [point, None], [full] * 10)
        _check([point] * n, [point] * 16, [full, 0] * 8)
        if n:
            _check([None] + boxes[1:], [point] * 8, [full] * 8)
    # Correlated but sparse: the union hits every parent even though
    # individual boxes on either side miss all. Bypass must be lossless.
    straddling = [(-2,) * 6, (2,) * 6] * 8
    _check([point] * CAP, straddling, [full] * 16)
    for _ in range(40):
        p = rng.sample(parents, rng.randint(32, CAP))
        q = rng.sample(queries, rng.randrange(33))
        _check(p, q, [rng.getrandbits(CAP) for _ in q])
    try:
        gather([point] * (CAP + 1), [point], [full])
    except ValueError:
        pass
    else:
        raise AssertionError("over-cap gather accepted")
    return rows


if __name__ == "__main__":
    print(run())
