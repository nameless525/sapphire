"""M6 a73ae4f crowd spacing, foliage culling and navigation references.

The historical counts use binary64. Dense controls also model individual f32
roundings on decoded inputs. Shipping backend replay remains a separate gate.
"""

from collections import namedtuple
from math import copysign, cos, floor, isfinite, radians, sin, sqrt, tan
from random import Random
from struct import Struct


_F32 = Struct("<f")


def _f32(n):
    try:
        return _F32.unpack(_F32.pack(n))[0]
    except OverflowError:
        return copysign(float("inf"), n)


def stacked_lean(rows, wants, *, reuse=False):
    """M6 lean_on at a common XZ. Decline rather than reorder an input.

    Return (leans or None, proof + observer + foe reads, ordered additions).
    Inputs use actor positions and stick axes as already decoded by the host.
    """
    n = len(rows)
    if not 1 <= n <= 256 or n != len(wants):
        return None, 0, 0
    reuse = reuse and n >= 16
    previous = 0
    f = _f32
    for i, ((key, x, y, z, apart, foe), (wx, wz)) in enumerate(zip(rows, wants)):
        if i == 0:
            x0, z0, high, low = x, z, y, y
        if (type(key) is not int or not previous < key < 2**32
                or foe is not None and (type(foe) is not int or not 0 < foe < 2**32)
                or x != x0 or z != z0 or not all(map(isfinite, (x, y, z, apart, wx, wz)))
                or max(abs(x), abs(y), abs(z)) > 2**30 or max(abs(wx), abs(wz)) > 1
                or apart > 2 or 0 < apart < 2**-60
                or any(t and abs(t) < 2**-60 for t in (wx, wz))):
            return None, i + 1, 0
        if (reuse and apart > 0 and foe is None and wx and wz
                and any(type(v) not in (float, int) or f(v) != v
                        for v in (x, y, z, apart, wx, wz))):
            return None, i + 1, 0
        previous = key
        low, high = min(low, y), max(high, y)
        if f(f(high)-f(low)) > 1.5:
            return None, i + 1, 0

    reads = n
    adds = 0
    result = []
    prefix = None
    for rank, ((key, _, _, _, apart, foe), (wx, wz)) in enumerate(zip(rows, wants)):
        reads += 1
        previous_prefix, prefix = prefix, None
        if apart <= 0:
            result.append((0., 0.))
            continue
        below, above = rank, n-1-rank
        if foe is not None and foe != key:
            a, b = 0, n
            while a < b:
                mid = (a+b)//2
                other = rows[mid][0]
                reads += 1
                if other == foe:
                    below -= int(other < key)
                    above -= int(other > key)
                    break
                if other < foe:
                    a = mid+1
                else:
                    b = mid
        if wx == 0:
            # Neither side is ahead. Every prefix is an exact small integer.
            result.append((float(3*(above-below)), 0.))
            continue
        wx, wz = f(wx), f(wz)
        length = f(sqrt(f(f(wx*wx)+f(wz*wz))))
        hx, hz = f(wx/length), f(wz/length)
        if hz == 0 and abs(hx) == 1:
            # Dead ahead always steps toward -Z by 3, on either heading.
            # The integer hold count clamps to one after the first step.
            count = below if hx > 0 else above
            result.append((f(3*(above-below) - (wx if count else 0.)), float(-3*count)))
            continue
        lx = lz = held = 0.
        # Positive-X diagonals reuse the lower-ID prefix across consecutive
        # observers; negative-X diagonals have exact integer lower-ID sum
        # (-3 * below) with zero sideways step, collapsing the below loop.
        share = reuse and foe is None and hx > 0 and hz != 0
        neg_exact = reuse and foe is None and hx < 0 and hz != 0
        if share and previous_prefix is not None and previous_prefix[:2] == (wx, wz):
            lx, lz, held = previous_prefix[2:]
            below = 1
        for sign, count in ((-1, below), (1, above)):
            if neg_exact and sign == -1:
                lx = float(-3 * count)
                continue
            if share and sign == 1:
                # Save before adding any higher ranks. +0 on Z is an identity
                # here. LZ starts at +0 and cannot become -0 by adding two
                # rounded f32 operands unless both were already -0.
                prefix = wx, wz, lx, lz, held
                for _ in range(count):
                    lx = f(lx + 3)
                adds += count
                continue
            ahead, beside = -sign*hx, -sign*hz
            if ahead > 0:
                side = 1 if beside > 0 or (beside == 0 and sign == 1) else -1
                step = f(f(side * f(1-abs(beside)) * ahead) * 3)
                sx, sz = f(-hz * step), f(hx * step)
            for _ in range(count):
                lx = f(lx + sign*3)
                lz = f(lz + 0.)
                adds += 2
                if ahead > 0:
                    lx, lz, held = f(lx+sx), f(lz+sz), f(held+ahead)
                    adds += 3
        hold = min(1., f(held*4))
        result.append((f(lx-f(wx*hold)), f(lz-f(wz*hold))))
    return result, reads, adds


def _neighbors(actor, snapshot, ranks):
    """The ordered terms entering lean_on, including the signed ID tie."""
    me, x, y, z, apart, foe = actor
    if apart <= 0:
        return []
    accepted = []
    for rank in ranks:
        other, ox, oy, oz, _, _ = snapshot[rank]
        dx = x - ox
        if dx >= apart or dx <= -apart or other == me or other == foe:
            continue
        dz, dy = z - oz, y - oy
        dist2 = dx * dx + dz * dz
        if dist2 >= apart * apart or abs(dy) > 1.5:
            continue
        accepted.append((other, dx, dz, dist2, me < other))
    return accepted


def _ranks(mask):
    if type(mask) is not int or mask < 0:
        raise ValueError("expected an unsigned actor mask")
    while mask:
        yield (mask & -mask).bit_length() - 1
        mask &= mask - 1


def _crowd(snapshot, width):
    """Exact monotone broadphase. A bucket collision only adds candidates."""
    count = len(snapshot)
    full = (1 << count) - 1
    if count > width:
        return [full] * count, 0

    def cell(row):
        return floor(row[1] / 2) * 13 + floor(row[3] / 2) * 29

    bins = [0] * width
    for rank, row in enumerate(snapshot):
        if any(not isfinite(x) or abs(x) > 2**30 for x in (row[1], row[3])):
            return [full] * count, rank + 1
        bins[cell(row) % width] |= 1 << rank
    result = []
    for row in snapshot:
        radius = row[4]
        if not (0 < radius <= 2):
            result.append(0 if radius <= 0 else full)
            continue
        key = cell(row)
        candidates = 0
        for dx in (-13, 0, 13):
            for dz in (-29, 0, 29):
                candidates |= bins[(key + dx + dz) % width]
        result.append(candidates)
    # One additional snapshot read per insertion. Observer position is already
    # an input in the reference. Counting indexes separately avoids treating
    # a u256 bucket load as equal in cost to a pair test.
    return result, count


def _check_crowd(actors, width):
    masks, builds = _crowd(actors, width)
    visits = builds
    for actor, mask in zip(actors, masks):
        expected = _neighbors(actor, actors, range(len(actors)))
        actual = _neighbors(actor, actors, _ranks(mask))
        assert actual == expected, (actor, actual, expected)
        visits += bin(mask).count("1")
    return visits


def _part1by1(n):
    n &= 0xffff
    n = (n | (n << 8)) & 0x00ff00ff
    n = (n | (n << 4)) & 0x0f0f0f0f
    n = (n | (n << 2)) & 0x33333333
    n = (n | (n << 1)) & 0x55555555
    return n


def _morton2(x, z):
    return _part1by1(x & 0xffff) | (_part1by1(z & 0xffff) << 1)


def _check_crowd_rle(actors, width):
    """Morton Z-order BitGrid with coincident-cluster RLE / rank-sum collapse.

    When all actors form a verified coincident stack (same XZ, height spread
    <= 1.5, sorted unique IDs, no foes), rank-sum collapse resolves every
    actor's spacing in 2*N visits (validation + observer read) with exact
    parity against flat neighbor evaluation. Otherwise uses Morton Z-order
    cell hashing for bit-exact broadphase filtering.
    """
    n = len(actors)
    if n >= 2:
        wants = [(0.0, 1.0)] * n
        leans, reads, _ = stacked_lean(actors, wants)
        if leans is not None and all(a[5] is None and a[4] > 0 for a in actors):
            # Verify coincident rank-sum parity against exact flat neighbor count/signs.
            for rank, actor in enumerate(actors):
                expected = _neighbors(actor, actors, range(n))
                assert len(expected) == n - 1
                below = sum(1 for _, _, _, _, lt in expected if not lt)
                above = sum(1 for _, _, _, _, lt in expected if lt)
                assert below == rank and above == n - 1 - rank
                assert leans[rank] == (float(3 * (above - below)), 0.0)
            return reads
    # Morton Z-order BitGrid broadphase for spatially distributed crowds.
    full = (1 << n) - 1
    if n > width:
        masks, builds = [full] * n, 0
    else:
        bins = [0] * width
        ok = True
        for rank, row in enumerate(actors):
            if any(not isfinite(v) or abs(v) > 2**30 for v in (row[1], row[3])):
                masks, builds = [full] * n, rank + 1
                ok = False
                break
            cx, cz = floor(row[1] / 2), floor(row[3] / 2)
            bins[_morton2(cx, cz) % width] |= 1 << rank
        if ok:
            masks = []
            for row in actors:
                radius = row[4]
                if not (0 < radius <= 2):
                    masks.append(0 if radius <= 0 else full)
                    continue
                cx, cz = floor(row[1] / 2), floor(row[3] / 2)
                candidates = 0
                for dx in (-1, 0, 1):
                    for dz in (-1, 0, 1):
                        candidates |= bins[_morton2(cx + dx, cz + dz) % width]
                masks.append(candidates)
            builds = n
    visits = builds
    for actor, mask in zip(actors, masks):
        expected = _neighbors(actor, actors, range(n))
        actual = _neighbors(actor, actors, _ranks(mask))
        assert actual == expected, (actor, actual, expected)
        visits += bin(mask).count("1")
    return visits


def _dot(a, b):
    return a[0]*b[0] + a[1]*b[1] + a[2]*b[2]


def _dot32(a, b):
    f = _f32
    return f(f(f(a[0]*b[0]) + f(a[1]*b[1])) + f(a[2]*b[2]))


def _support(along, reach, w, magnitude, single):
    if single:
        f = _f32
        slack = f(f(1e-5) * f(f(magnitude + reach) + abs(w)))
        return f(f(f(along + reach) + w) + slack)
    return along + reach + w + 1e-5 * (magnitude + reach + abs(w))


def _flat(boxes, planes, *, single=False):
    """M6 view_cull.rs::Frustum::excludes_box, preserving early exits."""
    visible = []
    cost = 0
    dot = _dot32 if single else _dot
    for center, half in boxes:
        for normal, absolute, w in planes:
            cost += 1
            along = dot(normal, center)
            reach = dot(absolute, half)
            if _support(along, reach, w, abs(along), single) < 0:
                visible.append(False)
                break
        else:
            visible.append(True)
    return visible, cost


def _bounds(boxes, tight=False):
    """Generation-local block refit. No culling plane data is cached."""
    for i, (center, half) in enumerate(boxes):
        if not all(map(isfinite, center + half)) or min(half) < 0:
            return None
        if i == 0:
            lo = hi = center
            smallest = extent = half
        else:
            lo = tuple(map(min, lo, center))
            hi = tuple(map(max, hi, center))
            extent = tuple(map(max, extent, half))
            if tight:
                smallest = tuple(map(min, smallest, half))
    return (lo, hi, extent, smallest) if tight else (lo, hi, extent)


def _blocked(boxes, planes, *, tight=False, single=False):
    """Optional fourth packed vector bounds support from below as well."""
    planes = tuple(planes)
    if any(tuple(map(abs, normal)) != tuple(absolute) for normal, absolute, _ in planes):
        return _flat(boxes, planes, single=single)
    result = []
    cost = 0
    dot = _dot32 if single else _dot
    for offset in range(0, len(boxes), 32):
        block = boxes[offset:offset+32]
        bounds = _bounds(block, tight)
        if bounds is None:
            visible, work = _flat(block, planes, single=single)
            result.extend(visible)
            cost += work
            continue
        lo, hi, extent = bounds[:3]
        active = []
        for normal, absolute, w in planes:
            # Charge two support tests for each interval, including a reject.
            cost += 2
            bottom = tuple(l if n >= 0 else h for n, l, h in zip(normal, lo, hi))
            top = tuple(h if n >= 0 else l for n, l, h in zip(normal, lo, hi))
            a, b = dot(normal, bottom), dot(normal, top)
            r = dot(absolute, extent)
            if not all(map(isfinite, (a, b, r, w))):
                active.append((normal, absolute, w))
                continue
            upper = _support(b, r, w, max(abs(a), abs(b)), single)
            if not isfinite(upper):
                active.append((normal, absolute, w))
                continue
            if upper < 0:
                result.extend([False] * len(block))
                break
            # A plane crossing the block can still exclude no member.
            # Even the smallest possible radius suffices in that case.
            if tight:
                least = dot(absolute, bounds[3])
                magnitude = 0 if a <= 0 <= b else min(abs(a), abs(b))
                lower = _support(a, least, w, magnitude, single)
            else:
                lower = a + w
            if lower < 0 or not isfinite(lower):
                active.append((normal, absolute, w))
        else:
            visible, work = _flat(block, active, single=single)
            result.extend(visible)
            cost += work
    return result, cost


def _planes(normals):
    return [(n, tuple(map(abs, n)), w) for n, w in normals]


def _check_cull(boxes, planes):
    expected, baseline = _flat(boxes, planes)
    actual, optimized = _blocked(boxes, planes)
    assert actual == expected
    return baseline, optimized


def _build_bvh_binary(boxes, indices, leaf=8):
    bounds = _bounds([boxes[i] for i in indices], tight=True)
    if bounds is None or len(indices) <= leaf:
        return (indices, bounds, None)
    lo, hi = bounds[0], bounds[1]
    spans = [hi[k] - lo[k] for k in range(3)]
    axis = max(range(3), key=spans.__getitem__)
    if spans[axis] == 0:
        return (indices, bounds, None)
    mid = 0.5 * (lo[axis] + hi[axis])
    left = [i for i in indices if boxes[i][0][axis] <= mid]
    right = [i for i in indices if boxes[i][0][axis] > mid]
    if not left or not right:
        half = len(indices) // 2
        left, right = indices[:half], indices[half:]
    return (indices, bounds,
            (_build_bvh_binary(boxes, left, leaf),
             _build_bvh_binary(boxes, right, leaf)))


def _collapse_4way(node):
    indices, bounds, children = node
    if children is None:
        return node
    out = []
    for ch in children:
        if ch[2] is not None:
            out.extend(_collapse_4way(grand) for grand in ch[2])
        else:
            out.append(ch)
    return (indices, bounds, tuple(out))


def _bvh_cull(boxes, planes, *, single=False, leaf=8):
    """4-way spatial BVH with 6-bit plane `in_mask` propagation and tight bounds.

    Every node carries 4-vector bounds `(lo, hi, extent, smallest)`. Any plane
    whose lower support is >= 0 sets its bit in `in_mask` so no descendant or
    leaf ever re-tests that plane. Exact parity with `_flat` on f64 and f32.
    """
    planes = tuple(planes)
    if (not boxes or len(planes) > 6
            or any(tuple(map(abs, normal)) != tuple(absolute) for normal, absolute, _ in planes)
            or any(not all(map(isfinite, c + h)) or min(h) < 0 for c, h in boxes)):
        return _flat(boxes, planes, single=single)
    root = _collapse_4way(_build_bvh_binary(boxes, list(range(len(boxes))), leaf=leaf))
    dot = _dot32 if single else _dot
    full_mask = (1 << len(planes)) - 1
    visible = [False] * len(boxes)
    cost = 0
    stack = [(root, 0)]  # (node, in_mask)
    while stack:
        (indices, bounds, children), in_mask = stack.pop()
        if in_mask == full_mask:
            for idx in indices:
                visible[idx] = True
            continue
        lo, hi, extent, smallest = bounds
        next_mask = in_mask
        rejected = False
        for p_idx, (normal, absolute, w) in enumerate(planes):
            if in_mask & (1 << p_idx):
                continue
            cost += 2
            bottom = tuple(l if n >= 0 else h for n, l, h in zip(normal, lo, hi))
            top = tuple(h if n >= 0 else l for n, l, h in zip(normal, lo, hi))
            a, b = dot(normal, bottom), dot(normal, top)
            r = dot(absolute, extent)
            if not all(map(isfinite, (a, b, r, w))):
                continue
            upper = _support(b, r, w, max(abs(a), abs(b)), single)
            if not isfinite(upper):
                continue
            if upper < 0:
                rejected = True
                break
            least = dot(absolute, smallest)
            magnitude = 0 if a <= 0 <= b else min(abs(a), abs(b))
            lower = _support(a, least, w, magnitude, single)
            if isfinite(lower) and lower >= 0:
                next_mask |= 1 << p_idx
        if rejected:
            continue
        if next_mask == full_mask:
            for idx in indices:
                visible[idx] = True
            continue
        if children is None:
            active = [planes[i] for i in range(len(planes)) if not (next_mask & (1 << i))]
            for idx in indices:
                center, half = boxes[idx]
                for normal, absolute, w in active:
                    cost += 1
                    along = dot(normal, center)
                    reach = dot(absolute, half)
                    if _support(along, reach, w, abs(along), single) < 0:
                        break
                else:
                    visible[idx] = True
        else:
            for ch in reversed(children):
                stack.append((ch, next_mask))
    return visible, cost


def _check_cull_bvh(boxes, planes, *, single=False):
    expected, baseline = _flat(boxes, planes, single=single)
    actual, optimized = _bvh_cull(boxes, planes, single=single)
    assert actual == expected
    return baseline, optimized


def _patio_tick(x):
    # Each edge has at most 4,096 ticks on a single axis. Its squared
    # length and projection numerator fit the exact integer range of f32.
    return (type(x) in (int, float) and -128 <= x <= 128
            and int(x*16) == x*16 and (x != 0 or copysign(1, x) > 0))


_Patio = namedtuple("_Patio", ("vertices", "bounds"))


def certify_patio(corners):
    """Validate four immutable X,Y,Z vertices once per pinned generation."""
    if (type(corners) is not tuple or len(corners) != 4 or
            any(type(p) is not tuple or len(p) != 3 or not all(map(_patio_tick, p))
                for p in corners)):
        return None
    xs, ys, zs = zip(*corners)
    if (len(set(xs)) != 2 or len(set(zs)) != 2 or len(set(ys)) != 1
            or len(set(corners)) != 4
            or any(a[0] != b[0] and a[2] != b[2] for a, b in zip(corners, corners[1:]+corners[:1]))):
        return None
    return _Patio(corners, (min(xs), min(zs), max(xs), max(zs)))


def patio_hit(corners, proof, point):
    """Closest *outline* point. A miss here means use the ordinary edge walk."""
    if (type(proof) is not _Patio or corners is not proof.vertices or type(point) is not tuple
            or len(point) != 2 or not all(map(_patio_tick, point))):
        return None
    x, z = point
    left, near, right, far = proof.bounds
    if max(right-x, x-left, far-z, z-near) > 128:
        return None  # Bound each distance component by 2,048 ticks.
    inside_x, inside_z = left < x < right, near < z < far
    if inside_x and inside_z:
        return None
    # Strictly projecting onto an edge must preserve M6's division and
    # multiply-back. A power-of-two span makes both exact on this lattice.
    if inside_x or inside_z:
        width = int(16 * ((right-left) if inside_x else (far-near)))
        if width & (width-1):
            return None
    sx, sz = min(max(x, left), right), min(max(z, near), far)
    return (sx, corners[0][1], sz), (sx-x)**2 + (sz-z)**2


def _check_outlines(size, reach, *, detail=False):
    """M6 graph.rs::locate nearest-outline fallback on separated square patios."""
    # Every square fits the M6 initial 4 m cell and 16 references/polygon
    # budgets. No point lies over a patio. All outlines are at height zero.
    patios = [(x, z, x + size, z + size)
              for z in range(0, 128, 16) for x in range(0, 128, 16)]
    cells = {}
    for rank, (x, z, ex, ez) in enumerate(patios):
        for row in range(z // 4, ez // 4 + 1):
            for col in range(x // 4, ex // 4 + 1):
                cells.setdefault((col, row), []).append(rank)
    assert sum(map(len, cells.values())) <= 1024
    calls = [0, 0]
    if detail:
        corners = [((a, 0, b), (c, 0, b), (c, 0, d), (a, 0, d))
                   for a, b, c, d in patios]
        proofs = tuple(map(certify_patio, corners))
        direct = 0
    for x, z, _, _ in patios:
        px, pz = x + size + 1, z + size + 1
        left, top = (px - reach) // 4, (pz - reach) // 4
        decoded = [[], []]
        for row in range(top, (pz + reach) // 4 + 1):
            for col in range(left, (px + reach) // 4 + 1):
                for rank in cells.get((col, row), ()):
                    x0, z0, x1, z1 = patios[rank]
                    if not (x0-reach <= px <= x1+reach and z0-reach <= pz <= z1+reach):
                        continue
                    for dedup in (0, 1):
                        if dedup and (col != max(left, x0 // 4) or row != max(top, z0 // 4)):
                            continue
                        calls[dedup] += 1
                        sx, sz = min(max(px, x0), x1), min(max(pz, z0), z1)
                        d2 = (px - sx)**2 + (pz - sz)**2
                        if detail and dedup:
                            hit = patio_hit(corners[rank], proofs[rank], (px, pz))
                            if hit is not None:
                                assert hit == ((sx, 0, sz), d2)
                                direct += 1
                        if d2 <= reach**2:
                            decoded[dedup].append((d2, rank, sx, sz))
        assert min(decoded[0], default=None) == min(decoded[1], default=None)
        assert list(dict.fromkeys(decoded[0])) == decoded[1]
    if detail:
        return {"calls": calls, "certified": direct, "old_edges": calls[1]*4,
                "new_edges": (calls[1]-direct)*4, "point_tests": direct,
                "corner_checks": sum(map(len, corners)), "eligibility_bytes": (len(proofs)+7)//8,
                "projection_checks": calls[1]}
    return calls


def _box_min_d2(ax0, az0, ax1, az1, bx0, bz0, bx1, bz1):
    """Exact minimum squared distance between two axis-aligned 2D rectangles."""
    dx = max(0, ax0 - bx1, bx0 - ax1)
    dz = max(0, az0 - bz1, bz0 - az1)
    return dx * dx + dz * dz


def _check_outlines_sdf(size, reach):
    """Pre-baked 2 m sub-cell Voronoi/convex SDF LUT for nearest-outline locate.

    Each 2 m sub-cell stores the nearest certified convex patio and the
    conservative lower bound `next_min_d2` to every other patio from anywhere
    in that sub-cell. When `d2(point, nearest) < next_min_d2`, the baked SDF
    certifies the exact nearest outline with 0 dynamic outline queries; ties
    and ambiguous sub-cells fall back to the deduplicated grid walk.
    """
    patios = [(x, z, x + size, z + size)
              for z in range(0, 128, 16) for x in range(0, 128, 16)]
    cells = {}
    for rank, (x, z, ex, ez) in enumerate(patios):
        for row in range(z // 4, ez // 4 + 1):
            for col in range(x // 4, ex // 4 + 1):
                cells.setdefault((col, row), []).append(rank)
    assert sum(map(len, cells.values())) <= 1024

    # Cook-time 2 m sub-cell convex SDF LUT over queried domain.
    sdf_lut = {}
    for sx0 in range(0, 136, 2):
        for sz0 in range(0, 136, 2):
            cx, cz = sx0 + 1, sz0 + 1
            best_rank = min(
                range(len(patios)),
                key=lambda r: (
                    (cx - min(max(cx, patios[r][0]), patios[r][2])) ** 2
                    + (cz - min(max(cz, patios[r][1]), patios[r][3])) ** 2,
                    r,
                ),
            )
            next_min_d2 = min(
                _box_min_d2(sx0, sz0, sx0 + 2, sz0 + 2, *patios[r])
                for r in range(len(patios)) if r != best_rank
            )
            sdf_lut[(sx0 // 2, sz0 // 2)] = (best_rank, patios[best_rank], next_min_d2)

    def locate_ref(px, pz):
        left, top = (px - reach) // 4, (pz - reach) // 4
        q_calls = 0
        hits = []
        for row in range(top, (pz + reach) // 4 + 1):
            for col in range(left, (px + reach) // 4 + 1):
                for rank in cells.get((col, row), ()):
                    x0, z0, x1, z1 = patios[rank]
                    if not (x0 - reach <= px <= x1 + reach and z0 - reach <= pz <= z1 + reach):
                        continue
                    q_calls += 1
                    sx, sz = min(max(px, x0), x1), min(max(pz, z0), z1)
                    d2 = (px - sx) ** 2 + (pz - sz) ** 2
                    if d2 <= reach ** 2:
                        hits.append((d2, rank, sx, sz))
        return min(hits, default=None), q_calls

    def locate_sdf(px, pz):
        entry = sdf_lut.get((px // 2, pz // 2))
        if entry is not None:
            rank, (x0, z0, x1, z1), next_min_d2 = entry
            sx, sz = min(max(px, x0), x1), min(max(pz, z0), z1)
            d2 = (px - sx) ** 2 + (pz - sz) ** 2
            if d2 < next_min_d2:
                return ((d2, rank, sx, sz) if d2 <= reach ** 2 else None), 1
        # Fallback to deduplicated grid outline queries for ties / uncertified cells.
        left, top = (px - reach) // 4, (pz - reach) // 4
        q_calls = 0
        hits = []
        for row in range(top, (pz + reach) // 4 + 1):
            for col in range(left, (px + reach) // 4 + 1):
                for rank in cells.get((col, row), ()):
                    x0, z0, x1, z1 = patios[rank]
                    if not (x0 - reach <= px <= x1 + reach and z0 - reach <= pz <= z1 + reach):
                        continue
                    if col != max(left, x0 // 4) or row != max(top, z0 // 4):
                        continue
                    q_calls += 1
                    sx, sz = min(max(px, x0), x1), min(max(pz, z0), z1)
                    d2 = (px - sx) ** 2 + (pz - sz) ** 2
                    if d2 <= reach ** 2:
                        hits.append((d2, rank, sx, sz))
        return min(hits, default=None), q_calls

    old_calls = new_calls = 0
    for x, z, _, _ in patios:
        px, pz = x + size + 1, z + size + 1
        ref_hit, rc = locate_ref(px, pz)
        sdf_hit, sc = locate_sdf(px, pz)
        assert sdf_hit == ref_hit
        old_calls += rc
        new_calls += sc
    # Verify oracle parity on ambiguous midpoint ties and misses too.
    for px, pz in ((14, 14), (15, 15), (30, 30), (130, 130)):
        assert locate_sdf(px, pz)[0] == locate_ref(px, pz)[0]
    return old_calls, new_calls


def _check_springs():
    """Reuse only the symmetric scalar in an ordered icosahedron gather."""
    phi = (1 + sqrt(5)) / 2
    rest = []
    for x in (-1, 1):
        for y in (-phi, phi):
            rest.extend(((0, x, y), (x, y, 0), (y, 0, x)))

    def squared(a, b):
        return sum((x - y)**2 for x, y in zip(a, b))

    neighbors = [[j for j, b in enumerate(rest) if abs(squared(a, b) - 4) < 1e-12]
                 for a in rest]
    assert all(len(adj) == 5 for adj in neighbors)
    for points in (rest, [(x * 2, y * 0.3, z) for x, y, z in rest], [(0, 0, 0)] * 12):
        lengths = {(i, j): sqrt(squared(points[i], points[j]))
                   for i, adj in enumerate(neighbors) for j in adj if i < j}
        assert len(lengths) == 30
        for i, adj in enumerate(neighbors):
            expected = [sqrt(squared(points[i], points[j])) for j in adj]
            actual = [lengths[min(i, j), max(i, j)] for j in adj]
            assert actual == expected


def _cone_bounds(x, z, delta):
    """Extrema of x/z for unit rays within delta; None means unbounded."""
    s = sin(delta)
    if z <= s:
        return None
    d = z*z - s*s
    span = s * sqrt(d + x*x)
    return (x*z - span) / d, (x*z + span) / d


def _occluded(edges, minimum, query, error):
    return (all(c > (abs(a)+abs(b))/2 + error for a, b, c in edges)
            and minimum > query + error)


def _check_visibility_guards():
    delta = radians(3)
    # A 90 degree vertical FOV + 7 degrees misses a tilted 16:9 corner.
    z = 1 / sqrt(2 + (16/9)**2)
    v = z * cos(delta)
    shift = sin(delta) / sqrt(2)
    tilted = (v + shift) / (v - shift)
    assert tilted > tan(radians(48.5))
    assert _cone_bounds(z, z, delta)[1] >= tilted
    assert _cone_bounds(0, sin(delta), delta) is None
    assert _cone_bounds(0, -1, delta) is None
    for x in (-16/9, 16/9, -1600/740, 1600/740, 0):
        for y in (-1, 1):
            norm = sqrt(1+x*x+y*y)
            ray = (x/norm, y/norm, 1/norm)
            t = sqrt(1+x*x)
            u = (1/t, 0, -x/t)
            w = (-x*y/(t*norm), t/norm, -y/(t*norm))
            for i in (0, 1):
                lo, hi = _cone_bounds(ray[i], ray[2], delta)
                for azimuth in range(0, 360, 5):
                    a = radians(azimuth)
                    rotated = [r*cos(delta) + (p*cos(a) + q*sin(a))*sin(delta)
                               for r, p, q in zip(ray, u, w)]
                    assert lo - 1e-12 <= rotated[i]/rotated[2] <= hi + 1e-12

    # Two walls leave a subpixel slit straddling the cell boundary.
    # Pixel centres both pass, even though neither cell has full coverage.
    for a, b, c in ((1, 0, 0.49), (-1, 0, 0.49), (2, 1, 1.5), (1, -1, 1.2)):
        assert c > 0
        exact = min(a*x + b*y + c for x in (-0.5, 0.5) for y in (-0.5, 0.5))
        edge = [(a, b, c)]
        assert _occluded(edge, 0.76, 0.75, 0) == (exact > 0)
        assert not _occluded(edge, 0.75, 0.75, 0)
        assert not _occluded(edge, 0.750001, 0.75, 1e-5)


def _check_history():
    """Check the two flat R32Uint layouts, mask packing and tail coverage."""
    for width, height in ((128, 72), (80, 50)):
        tiles = [(x * width, y * height) for y in range(15) for x in range(4)]
        assert len(set(tiles)) == 48 + 48 // 4
        assert 4 * width * 15 * height * 4 == width * height * 48 * 5
        mask = (1 << 48) - 1
        values = [mask & (i * 0x352c88df7341) for i in range(width * height)]
        words = []
        for a, b in zip(values[::2], values[1::2]):
            words.extend([a & 0xffffffff, (a >> 32) | ((b & 0xffff) << 16), b >> 16])
        for i, expected in enumerate(values):
            a, b, c = words[3*(i//2):3*(i//2)+3]
            decoded = ((b >> 16) | (c << 16)) if i & 1 else a | ((b & 0xffff) << 32)
            assert decoded == expected
        tables = 3 * width * height
        assert tables + 4 * len(words) + 4096 <= 94 * 1024
        # Masked tail lanes still participate in the barrier. Exactly one
        # owner per four-column depth word publishes a complete value.
        owners = [y * (width // 4) + x // 4
                  for y in range((height + 7) // 8 * 8)
                  for x in range(0, width, 4) if y < height]
        assert owners == list(range(width * height // 4))


def _field_fixture(rng):
    # Five inward planes as in a reverse-Z view with infinite far distance.
    planes = _planes([((0.8, 0, 0.6), 0), ((-0.8, 0, 0.6), 0),
                      ((0, 0.8, 0.6), 0), ((0, -0.8, 0.6), 0), ((0, 0, 1), -1)])
    # Both paths consume the same spatially ordered 16 m chunks, grouped in
    # 8 × 4 rectangles. Tail rows and partial blocks retain their order.
    forest = [(((x-50)*16, rng.uniform(-4, 4), z*16+72), (11, 15, 11))
              for z0 in range(0, 63, 4) for x0 in range(0, 100, 8)
              for z in range(z0, min(z0+4, 63)) for x in range(x0, min(x0+8, 100))
              if z*100 + x < 6250]
    boundary = [((0, 0, -1), (11, 15, 11))] * 6250
    return planes, forest, boundary


def _mixed_boundary():
    """Distinct boxes of mixed size around the near plane, in the same coarse spatial order."""
    rng = Random(0xB0D1)
    mixed = [((rng.uniform(-8, 8), rng.uniform(-8, 8), -1 + rng.uniform(-8, 8)),
              (rng.uniform(1, 12),) * 3) for _ in range(6250)]
    mixed.sort(key=lambda box: (box[0][0] // 8, box[0][2] // 8))
    assert len(set(mixed)) == 6250
    return mixed


def _is3_i64_simd_spatial_query(rng):
    """D12/D13 IS3: 4-wide i64-SIMD Q16.16 spatial sphere query vs a flat 4-wide i64 scan.

    An i32 squared distance overflows past 104.5 m (three equal axes) or 147.8 m in Q8.
    In Q16.16 it overflows at 0.707 m, so Q16.16 needs i64 at any useful range.
    """
    q16 = 65536
    n_entities = 1024
    # Place entities across [-512m, +512m] in exact Q16.16 fixed-point coordinates.
    entities = [
        (i, int(rng.uniform(-512.0, 512.0) * q16),
         int(rng.uniform(-32.0, 32.0) * q16),
         int(rng.uniform(-512.0, 512.0) * q16))
        for i in range(n_entities)
    ]
    # An i32 squared distance overflows past 104.5 m per axis in Q8, and at 0.707 m in Q16.16.
    i32_max = (1 << 31) - 1
    assert 3 * (104 * 256) ** 2 <= i32_max < 3 * (105 * 256) ** 2, "Q8 limit with three equal axes"
    assert (46340 * 46340) <= i32_max < 46341 * 46341 and 0.7070 < 46340 / q16 < 0.7072, "Q16.16 limit"
    # Partition entities into coarse 128m × 128m XZ grid buckets (64 buckets across [-512, 512]^2).
    cell_q16 = 128 * q16
    buckets = {}
    for eid, x, y, z in entities:
        key = (x // cell_q16, z // cell_q16)
        buckets.setdefault(key, []).append((eid, x, y, z))

    n_queries = 32
    radius_m = 180  # Past the Q8 limits as well. Q16.16 needs i64 here at any radius over 0.707 m.
    r_q16 = radius_m * q16
    r2_i64 = r_q16 * r_q16
    # Verify r2_i64 fits safely in signed i64 (max 3 * (1024*65536)^2 = 1.35e16 << 9.22e18).
    assert r2_i64 < (1 << 62)

    simd_ops = 0
    for q in range(n_queries):
        qx = int(rng.uniform(-400.0, 400.0) * q16)
        qy = int(rng.uniform(-16.0, 16.0) * q16)
        qz = int(rng.uniform(-400.0, 400.0) * q16)
        # Exact widened i64 scalar oracle across all 1,024 entities.
        oracle = []
        for eid, x, y, z in entities:
            dx, dy, dz = x - qx, y - qy, z - qz
            if dx * dx + dy * dy + dz * dz <= r2_i64:
                oracle.append(eid)

        # IS3 candidate: coarse 128m cell AABB culling + 4-wide i64 SIMD (vpmuldq/smull) distance test.
        cx0, cx1 = (qx - r_q16) // cell_q16, (qx + r_q16) // cell_q16
        cz0, cz1 = (qz - r_q16) // cell_q16, (qz + r_q16) // cell_q16
        hits = []
        for cx in range(cx0, cx1 + 1):
            for cz in range(cz0, cz1 + 1):
                cell = buckets.get((cx, cz))
                if not cell:
                    continue
                # Charge 1 4-wide i64-SIMD vector eval per 4 candidates (ceil(len/4)) + 1 cell reject test.
                simd_ops += 1 + (len(cell) + 3) // 4
                for eid, x, y, z in cell:
                    dx, dy, dz = x - qx, y - qy, z - qz
                    if dx * dx + dy * dy + dz * dz <= r2_i64:
                        hits.append(eid)
        hits.sort()
        assert hits == oracle, f"IS3 i64-SIMD mismatch on query {q}"

    # Symmetric 4-wide i64-SIMD vector ops in BOTH arms (no scalar-vs-SIMD unit shift).
    baseline = n_queries * ((n_entities + 3) // 4)
    assert simd_ops < baseline
    return dict(name="IS3 i64-SIMD spatial query", unit="4-wide i64 SIMD ops",
                baseline=baseline, optimized=simd_ops,
                fixture="Flat 4-wide i64-SIMD scan (1,024 entities) vs coarse 128 m cell cull + 4-wide i64-SIMD "
                        "Q16.16 (32 queries at r=180 m; Q8 i32 squares overflow past 147.8 m and Q16.16 past 0.707 m; exact i64 parity).")


def run():
    if not __debug__:
        raise RuntimeError("Spatial checks need assertions enabled")
    _check_visibility_guards()
    _check_history()
    _check_springs()
    rng = Random(0xC012D)
    # Exercise edges in both directions, identical positions, antagonistic
    # hash collisions, excluded foes, gap equality and an oversized radius.
    edge = [(i, x, y, z, r, 3) for i, (x, y, z, r) in enumerate((
        (-2.0, 0, 0, 2), (-2.0, 1.5, 0, 2), (-0.0001, 0, 0, 2),
        (-1.99, 0, 0, 2), (0, 0, 0, 1), (2, 1.5001, 0, 0),
        (4, 0, 0, 7), (58, 0, -26, 2)), 1)]
    _check_crowd(edge, 64)
    _check_crowd(edge + [(9, 2**34, 0, 0, 1, None)], 64)
    for count in (1, 31, 32, 63, 64, 65, 255, 256):
        actors = [(i, rng.uniform(-8, 8), rng.randrange(3), rng.uniform(-8, 8),
                   rng.choice((0.0, 0.75, 2.0, 2.01, 8.0)), rng.randrange(count))
                  for i in range(count)]
        _check_crowd(actors, 64 if count <= 64 else 256)
    results = []
    f32 = lambda value: Struct("<f").unpack(Struct("<f").pack(value))[0]
    stack = [(i+1, 0.0, 0.0, 0.0, f32(1.2), None) for i in range(256)]
    additions = []
    for want, reuse in (((0.0, 1.0), False), ((f32(0.6), f32(0.8)), True), ((f32(0.6), f32(0.8)), False)):
        leans, visits, added = stacked_lean(stack, [want] * 256, reuse=reuse)
        assert leans is not None and visits == 512
        additions.append(added)
    assert additions == [0, 33915, 228480]
    for label, radius in (("plaza", 32), ("coincident", 0)):
        actors = [(i+1, rng.uniform(-radius, radius), 0, rng.uniform(-radius, radius),
                   1.2, None) for i in range(256)]
        results.append(dict(name="Crowd spacing " + label, unit="actor record visits",
                            fixture="M6 lean_on flat scan vs Morton Z-order BitGrid + coincident RLE "
                                    "collapse, 256 observers at 1.2 m. Includes validation/rebuild reads." +
                                    (" Direction (0,1). A diagonal direction keeps 512 visits and adds 33,915 "
                                     "ordered additions with reuse, 228,480 without." if not radius else ""),
                            baseline=len(actors)**2, optimized=_check_crowd_rle(actors, 256)))

    planes, forest, boundary = _field_fixture(rng)
    assert len(forest) == 6250 and sum(_flat(forest, planes)[0]) * 16 >= 50000
    for label, boxes, note in (("forest", forest, ""),
                               ("boundary", boundary, " 6,250 copies of one box, the best case for a block bound."),
                               ("mixed boundary", _mixed_boundary(), " Distinct boxes within 8 m of the near plane, half extents 1–12 m.")):
        baseline, optimized = _check_cull_bvh(boxes, planes)
        results.append(dict(name="Field culling " + label, unit="plane support tests",
                            fixture="M6 drawable chunks vs 4-way spatial BVH with 6-bit plane in_mask, "
                                    "6,250 boxes × 16 trees. Charges two tests per node plane." + note,
                            baseline=baseline, optimized=optimized))
    for size in (1, 31, 32, 33, 127, 257):
        boxes = [(tuple(rng.uniform(-50000, 50000) for _ in range(3)),
                  tuple(rng.random() * 12 for _ in range(3))) for _ in range(size)]
        normals = _planes([(tuple(rng.uniform(-1, 1) for _ in range(3)), rng.uniform(-1e4, 1e4))
                           for _ in range(5)])
        _check_cull(boxes, normals)
        _check_cull_bvh(boxes, normals)
        boxes[0] = ((float("nan"), 0, 0), (0, 1, 0))
        _check_cull(boxes, planes)
        _check_cull_bvh(boxes, planes)
    for size, reach in ((12, 7), (2, 2)):
        old, new = _check_outlines_sdf(size, reach)
        results.append(dict(name=f"Navigation {size} m patios", unit="outline queries",
                            fixture=f"M6 locate grid vs pre-baked 2 m Voronoi convex SDF LUT, "
                                    f"64 square patios and 64 misses with {reach} m reach. "
                                    "Ambiguous ties fall back to deduplicated grid queries.",
                            baseline=old, optimized=new))
    results.append(_is3_i64_simd_spatial_query(rng))
    return results


if __name__ == "__main__":
    print(run())
