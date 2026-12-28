"""FM4 tile reuse, AN1 HeroLightRig16, and HI9 checkerboard RC.

The film ledger counts padded staging allocations touched by GPU copies, not
PCIe transactions, compression, disk reads, rendering work or elapsed time.
The caller must supply conservative *output* bounds after shutter, VFX and
optics, or None. The small oracle generates its pixels independently.
The live ledger counts the host payload issued to the GPU, including any
unchanged rows inside a single span. CPU comparisons and mirrors are distinct.
"""
from math import cos, floor, frexp, isfinite, pi, sin, sqrt
from random import Random
from struct import Struct

_F32 = Struct("<f")


def _f32(x):
    """Round a finite float to IEEE-754 binary32 (matching Rust f32 ops)."""
    return _F32.unpack(_F32.pack(x))[0]


_PI_F32 = _f32(pi)


def _require(cond, msg=""):
    """-O-safe oracle assertion guard (never stripped under python -O)."""
    if not cond:
        raise AssertionError(msg)


TILE = 32
PLANES = (8,) * 7 + (4, 4, 8, 4, 16, 16)
_require(sum(PLANES) == 108, "legacy FM4 plane stride must equal 108 B/px")

# FM4Compact 28 B/px packed AOV layout (8 planes):
#   0: Beauty HDR (RGB9E5, 4 B)
#   1: Albedo + roughness (RGBA8, 4 B)
#   2: World normal (oct16 2x snorm8, 2 B)
#   3: Motion vectors (RG16F, 4 B)
#   4: Linear depth (R32F, 4 B)
#   5: Specular / emission HDR (RGB9E5, 4 B)
#   6: Shadow + AO + material/object ID (RGBA8, 4 B)
#   7: Subsurface / transmittance aux (RG8, 2 B)
FM4_COMPACT_PLANES = (4, 4, 2, 4, 4, 4, 4, 2)
_require(sum(FM4_COMPACT_PLANES) == 28, "FM4Compact plane stride must equal 28 B/px")
FM4_COMPACT_PIXEL = Struct("<I4B2b2efI4B2B")
_require(FM4_COMPACT_PIXEL.size == 28, "FM4Compact struct must be 28 B")


def roundup(n, unit):
    return ((n + unit - 1) // unit) * unit


def plan(width, height, old, new, reusable):
    """One [left,right) per tile row, None damage denotes unknown influence.

    The engine can stream the spans as pairs of u16s. Align X to 64 pixels
    for all plane widths and retain the full-width strip on dense rows.
    """
    rows = (height + TILE - 1) // TILE
    whole = [(0, width)] * rows
    if not reusable or old is None or new is None or len(old) + len(new) > 256:
        return whole
    spans = [(width, 0)] * rows
    for boxes in (old, new):
        for box in boxes:
            if (not isinstance(box, (tuple, list)) or len(box) != 4
                    or any(type(x) is not int for x in box)):
                return whole
            x0, y0, x1, y1 = box
            if x0 > x1 or y0 > y1:
                return whole
            l, t, r, b = max(x0, 0), max(y0, 0), min(width, x1), min(height, y1)
            if r <= l or b <= t:
                continue
            l, r = l // 64 * 64, min(width, roundup(r, 64))
            for row in range(t // TILE, (b - 1) // TILE + 1):
                a, z = spans[row]
                spans[row] = (min(l, a), max(r, z))
    return [(l, r) if l < r else (0, 0) for l, r in spans]


def cost(spans, height):
    return sum(min(TILE, height - TILE * i) *
               sum(roundup((r - l) * bpp, 256) for bpp in PLANES)
               for i, (l, r) in enumerate(spans) if r > l)


def plan_bitmask(width, height, old, new, reusable):
    """u64 tile-column bitmask per 32-px row (64-px tile columns, no opposite-edge merge)."""
    if type(width) is not int or not 1 <= width <= 4096 or type(height) is not int or height < 1:
        raise ValueError("plan_bitmask requires integer height >= 1 and 1 <= width <= 4096 (<= 64 columns)")
    rows = (height + TILE - 1) // TILE
    cols = (width + 63) // 64
    full_mask = (1 << cols) - 1
    whole = [full_mask] * rows
    if not reusable or old is None or new is None or len(old) + len(new) > 256:
        return whole
    masks = [0] * rows
    for boxes in (old, new):
        for box in boxes:
            if (not isinstance(box, (tuple, list)) or len(box) != 4
                    or any(type(x) is not int for x in box)):
                return whole
            x0, y0, x1, y1 = box
            if x0 > x1 or y0 > y1:
                return whole
            l, t, r, b = max(x0, 0), max(y0, 0), min(width, x1), min(height, y1)
            if r <= l or b <= t:
                continue
            c0 = l // 64
            c1 = (r - 1) // 64
            run_bits = ((1 << (c1 - c0 + 1)) - 1) << c0
            for row in range(t // TILE, (b - 1) // TILE + 1):
                masks[row] |= run_bits
    return masks


def bitmask_spans(mask, width):
    """Decode disjoint contiguous [left, right) pixel spans from a row's u64 tile-column bitmask."""
    spans = []
    m = mask
    while m:
        lsb = m & -m
        c0 = lsb.bit_length() - 1
        # Find length of contiguous 1-run starting at c0.
        shifted = m >> c0
        zero_bit = (~shifted) & (shifted + 1)
        run_len = zero_bit.bit_length() - 1
        c1 = c0 + run_len
        spans.append((c0 * 64, min(width, c1 * 64)))
        m &= ~(((1 << run_len) - 1) << c0)
    return spans


def cost_bitmask(masks, width, height, planes=FM4_COMPACT_PLANES):
    """Padded GPU staging readback bytes for disjoint tile-column bitmask spans."""
    total = 0
    for i, mask in enumerate(masks):
        if not mask:
            continue
        row_h = min(TILE, height - TILE * i)
        for l, r in bitmask_spans(mask, width):
            total += row_h * sum(roundup((r - l) * bpp, 256) for bpp in planes)
    return total


def _raster(width, height, bpp, bg, boxes, stamp):
    """Painter order, arbitrary raw bytes. No knowledge of tiles or the plan."""
    pixels = bytearray(bg)
    for k, (x0, y0, x1, y1) in enumerate(boxes):
        for y in range(max(0, y0), min(height, y1)):
            x = max(0, x0)
            n = min(width, x1) - x
            if n > 0:
                offset = (y * width + x) * bpp
                pixels[offset:offset+n*bpp] = bytes([(stamp + k + y) % 256]) * (n*bpp)
    return pixels


# ---------------------------------------------------------------------------
# Canonical Octahedral & RGB9E5 Codecs (bit-exact with render_core_v2.rs)
# ---------------------------------------------------------------------------

def _oct_encode_f32(nx, ny, nz):
    """Safe octahedral map [-1, 1]^2 (zero div-by-zero on (0, 0, 0))."""
    l1 = abs(nx) + abs(ny) + abs(nz)
    if not (l1 > 1e-12):
        return 0.0, 0.0
    inv = 1.0 / l1
    ox, oy = nx * inv, ny * inv
    if nz < 0.0:
        ox, oy = (
            (1.0 - abs(oy)) * (1.0 if ox >= 0.0 else -1.0),
            (1.0 - abs(ox)) * (1.0 if oy >= 0.0 else -1.0),
        )
    return max(-1.0, min(1.0, ox)), max(-1.0, min(1.0, oy))


def _oct_decode_f32(ox, oy):
    nz = 1.0 - abs(ox) - abs(oy)
    if nz < 0.0:
        nx = (1.0 - abs(oy)) * (1.0 if ox >= 0.0 else -1.0)
        ny = (1.0 - abs(ox)) * (1.0 if oy >= 0.0 else -1.0)
    else:
        nx, ny = ox, oy
    length = sqrt(nx * nx + ny * ny + nz * nz)
    if not (length > 1e-12):
        return 0.0, 1.0, 0.0
    inv = 1.0 / length
    return nx * inv, ny * inv, nz * inv


def _round_half_away(x):
    """Round half away from zero (matching Rust `f32::round` / WGSL snorm quantizers)."""
    ax = abs(x)
    n = floor(ax)
    if ax - n >= 0.5:
        n += 1
    return -n if x < 0.0 else n


def _oct_encode_f32_rs(nx, ny, nz):
    """IEEE-754 binary32 octahedral map matching render_core_v2.rs::oct_encode_f32."""
    l1 = _f32(_f32(abs(nx) + abs(ny)) + abs(nz))
    if not (l1 > _f32(1e-12)):
        return 0.0, 0.0
    inv = _f32(1.0 / l1)
    ox, oy = _f32(nx * inv), _f32(ny * inv)
    if nz < 0.0:
        nxo = _f32(_f32(1.0 - abs(oy)) * (1.0 if ox >= 0.0 else -1.0))
        nyo = _f32(_f32(1.0 - abs(ox)) * (1.0 if oy >= 0.0 else -1.0))
        ox, oy = nxo, nyo
    return max(-1.0, min(1.0, ox)), max(-1.0, min(1.0, oy))


def _oct_decode_f32_rs(ox, oy):
    """IEEE-754 binary32 octahedral decode matching render_core_v2.rs::oct_decode_f32."""
    z = _f32(_f32(1.0 - abs(ox)) - abs(oy))
    if z < 0.0:
        x = _f32(_f32(1.0 - abs(oy)) * (1.0 if ox >= 0.0 else -1.0))
        y = _f32(_f32(1.0 - abs(ox)) * (1.0 if oy >= 0.0 else -1.0))
    else:
        x, y = ox, oy
    d2 = _f32(_f32(_f32(x * x) + _f32(y * y)) + _f32(z * z))
    length = _f32(sqrt(d2))
    if length > _f32(1e-12):
        inv = _f32(1.0 / length)
        return _f32(x * inv), _f32(y * inv), _f32(z * inv)
    return 0.0, 1.0, 0.0


def pack_oct24(nx, ny, nz):
    """oct24 (2 x snorm12, Voronoi fast-path + L2^2 2x2 refinement, bit-exact with render_core_v2.rs)."""
    if not (isfinite(nx) and isfinite(ny) and isfinite(nz)):
        return 0
    peak = max(abs(nx), abs(ny), abs(nz))
    if peak > 1e30:
        scale = 1.0 / peak
        nx, ny, nz = nx * scale, ny * scale, nz * scale
    nx, ny, nz = _f32(nx), _f32(ny), _f32(nz)
    l1 = _f32(_f32(abs(nx) + abs(ny)) + abs(nz))
    if not (l1 > _f32(1e-12)):
        return 0
    ox, oy = _oct_encode_f32_rs(nx, ny, nz)
    fx, fy = _f32(ox * 2047.0), _f32(oy * 2047.0)
    rx = max(-2047, min(2047, _round_half_away(fx)))
    ry = max(-2047, min(2047, _round_half_away(fy)))
    ex, ey = _f32(fx - float(rx)), _f32(fy - float(ry))
    if max(abs(ex), abs(ey)) <= _f32(0.34):
        return (rx & 0xFFF) | ((ry & 0xFFF) << 12)
    nlen = _f32(sqrt(_f32(_f32(_f32(nx * nx) + _f32(ny * ny)) + _f32(nz * nz))))
    if nlen > _f32(1e-12):
        inv_len = _f32(1.0 / nlen)
        ux, uy, uz = _f32(nx * inv_len), _f32(ny * inv_len), _f32(nz * inv_len)
    else:
        ux, uy, uz = 0.0, 1.0, 0.0
    bx = max(-2047, min(2046, int(floor(fx))))
    by = max(-2047, min(2046, int(floor(fy))))
    best_d2 = float("inf")
    best_qx, best_qy = bx, by
    for dy in (0, 1):
        for dx in (0, 1):
            cx = max(-2047, min(2047, bx + dx))
            cy = max(-2047, min(2047, by + dy))
            cx_f, cy_f, cz_f = _oct_decode_f32_rs(_f32(float(cx) / 2047.0), _f32(float(cy) / 2047.0))
            ddx, ddy, ddz = _f32(ux - cx_f), _f32(uy - cy_f), _f32(uz - cz_f)
            d2 = _f32(_f32(_f32(ddx * ddx) + _f32(ddy * ddy)) + _f32(ddz * ddz))
            if d2 < best_d2:
                best_d2 = d2
                best_qx, best_qy = cx, cy
    return (best_qx & 0xFFF) | ((best_qy & 0xFFF) << 12)


def unpack_oct24(bits):
    sx = bits & 0xFFF
    if sx >= 0x800:
        sx -= 0x1000
    sy = (bits >> 12) & 0xFFF
    if sy >= 0x800:
        sy -= 0x1000
    return _oct_decode_f32(max(-1.0, min(1.0, sx / 2047.0)),
                           max(-1.0, min(1.0, sy / 2047.0)))


def pack_rgb9e5(r, g, b):
    """Canonical IEEE RGB9E5 linear HDR encoder (ties-to-even, [0..65408])."""
    cr = max(0.0, min(65408.0, r)) if isfinite(r) else 0.0
    cg = max(0.0, min(65408.0, g)) if isfinite(g) else 0.0
    cb = max(0.0, min(65408.0, b)) if isfinite(b) else 0.0
    peak = max(cr, cg, cb)
    if peak == 0.0:
        return 0
    _, exp = frexp(peak)  # peak = m * 2^exp with 0.5 <= m < 1.0 -> floor(log2(peak)) = exp - 1
    exp_unbiased = exp - 1
    e = max(0, min(31, exp_unbiased + 16))
    scale = 2.0 ** (24 - e)
    if peak * scale >= 511.5 and e < 31:
        e += 1
        scale *= 0.5
    mr = max(0, min(511, round(cr * scale)))
    mg = max(0, min(511, round(cg * scale)))
    mb = max(0, min(511, round(cb * scale)))
    return (e << 27) | (mb << 18) | (mg << 9) | mr


def unpack_rgb9e5(word):
    mr = word & 0x1FF
    mg = (word >> 9) & 0x1FF
    mb = (word >> 18) & 0x1FF
    e = (word >> 27) & 0x1F
    scale = 2.0 ** (e - 24)
    return mr * scale, mg * scale, mb * scale


def pack_fm4_compact_pixel(beauty, albedo_r, normal, motion, depth, spec, mask_rgba, aux):
    """Pack one 108 B/px AOV pixel into 28 B/px FM4Compact."""
    ox, oy = _oct_encode_f32(*normal)
    nx8 = max(-127, min(127, round(ox * 127.0)))
    ny8 = max(-127, min(127, round(oy * 127.0)))
    u8 = lambda x: max(0, min(255, round(x * 255.0)))
    return FM4_COMPACT_PIXEL.pack(
        pack_rgb9e5(*beauty),
        u8(albedo_r[0]), u8(albedo_r[1]), u8(albedo_r[2]), u8(albedo_r[3]),
        nx8, ny8,
        motion[0], motion[1],
        depth,
        pack_rgb9e5(*spec),
        u8(mask_rgba[0]), u8(mask_rgba[1]), u8(mask_rgba[2]), u8(mask_rgba[3]),
        u8(aux[0]), u8(aux[1]),
    )


def unpack_fm4_compact_pixel(buf):
    """Unpack one 28 B/px FM4Compact pixel back into floating-point AOV channels."""
    vals = FM4_COMPACT_PIXEL.unpack(buf)
    beauty = unpack_rgb9e5(vals[0])
    albedo_r = tuple(v / 255.0 for v in vals[1:5])
    normal = _oct_decode_f32(vals[5] / 127.0, vals[6] / 127.0)
    motion = (vals[7], vals[8])
    depth = vals[9]
    spec = unpack_rgb9e5(vals[10])
    mask_rgba = tuple(v / 255.0 for v in vals[11:15])
    aux = (vals[15] / 255.0, vals[16] / 255.0)
    return beauty, albedo_r, normal, motion, depth, spec, mask_rgba, aux


def _verify():
    rng = Random(0xD13)
    for w, h in ((1, 1), (31, 33), (64, 64), (65, 97), (193, 127), (384, 216)):
        old = []
        copies = {b: None for b in set(PLANES)}
        bm_copies = {b: None for b in set(FM4_COMPACT_PLANES)}
        bgs = {}
        bm_bgs = {}
        for frame in range(20):
            cut = frame in (0, 8)
            if cut:
                bgs = {b: rng.randbytes(w * h * b) for b in copies}
                bm_bgs = {b: rng.randbytes(w * h * b) for b in bm_copies}
            boxes = []
            for _ in range(rng.randrange(5)):
                x, y = rng.randrange(-40, w + 5), rng.randrange(-40, h + 5)
                boxes.append((x, y, x + rng.randrange(80), y + rng.randrange(80)))
            if frame == 2:
                boxes = [(w - 1, h - 1, w, h)]   # single tail pixel
            if frame == 3:
                boxes = []                       # erase old coverage
            if frame == 4:
                boxes = [(0, 0, w, h)]           # dense
            if frame == 10:
                boxes = [(0, 0, 1, h), (w - 1, 0, w, h)]  # wide empty gap
            reusable = not cut and frame != 13
            new_boxes = None if frame == 6 else boxes
            spans = plan(w, h, old, new_boxes, reusable)
            _require(cost(spans, h) <= cost(plan(w, h, None, None, False), h),
                     "legacy span plan exceeded whole-frame cost")
            if frame in (0, 4, 6, 8, 10, 13):
                _require(all(span == (0, w) for span in spans), "expected full-row span")
            for b in copies:
                direct = _raster(w, h, b, bgs[b], boxes, frame)
                candidate = copies[b] if not cut else bytearray(w * h * b)
                for i, (left, right) in enumerate(spans):
                    _require(left % TILE == 0 and (right == w or right % TILE == 0),
                             "unaligned legacy span")
                    n = (right - left) * b
                    if not n:
                        continue
                    pitch = roundup(n, 256)
                    for y in range(i * TILE, min(h, (i + 1) * TILE)):
                        pos = (y * w + left) * b
                        staging = direct[pos:pos + n] + bytes([0xA5]) * (pitch - n)
                        candidate[pos:pos + n] = staging[:n]
                _require(direct == candidate, "legacy span raster mismatch")
                copies[b] = candidate

            # Verify u64 tile-column bitmask planner produces exact pixels AND skips opposite-edge gap.
            masks = plan_bitmask(w, h, old, new_boxes, reusable)
            full_masks = plan_bitmask(w, h, None, None, False)
            _require(cost_bitmask(masks, w, h) <= cost_bitmask(full_masks, w, h),
                     "bitmask plan exceeded whole-frame cost")
            if frame == 10 and w >= 193 and not old:
                # Opposite edges without prior interior boxes must NOT merge across the empty middle.
                _require(cost_bitmask(masks, w, h) < cost_bitmask(full_masks, w, h),
                         "bitmask failed to split opposite-edge damage")
            for b in bm_copies:
                direct = _raster(w, h, b, bm_bgs[b], boxes, frame)
                candidate = bm_copies[b] if not cut else bytearray(w * h * b)
                for i, mask in enumerate(masks):
                    for left, right in bitmask_spans(mask, w):
                        _require(left % 64 == 0 and (right == w or right % 64 == 0),
                                 "unaligned bitmask span")
                        n = (right - left) * b
                        pitch = roundup(n, 256)
                        for y in range(i * TILE, min(h, (i + 1) * TILE)):
                            pos = (y * w + left) * b
                            staging = direct[pos:pos + n] + bytes([0xA5]) * (pitch - n)
                            candidate[pos:pos + n] = staging[:n]
                _require(direct == candidate, "bitmask span raster mismatch")
                bm_copies[b] = candidate
            old = boxes

    # Explicit opposite-edge test (clean empty interior) verifying u64 bitmask avoids full-row merge.
    edge_masks = plan_bitmask(3840, 2160, [], [(0, 0, 1, 2160), (3839, 0, 3840, 2160)], True)
    _require(all(bitmask_spans(m, 3840) == [(0, 64), (3776, 3840)] for m in edge_masks),
             "opposite-edge bitmask must emit two disjoint 64-px edge spans")

    for invalid in (None, [None], [(5, 1, 4, 2)], [(0, 0, 1, 1)] * 257):
        _require(plan(128, 64, [], invalid, True) == [(0, 128)] * 2, "invalid plan fallback")
        _require(plan_bitmask(128, 64, [], invalid, True) == [0b11] * 2,
                 "invalid bitmask fallback")

    # Guard plan_bitmask against width > 4096 (u64 64-column overflow) and non-positive extents.
    _require(plan_bitmask(4096, 32, [], [(4095, 0, 4096, 32)], True) == [1 << 63],
             "4096-px width must fit exactly in u64 bit 63")
    for bad_w, bad_h in ((4097, 64), (7680, 4320), (0, 64), (-64, 64), (128, 0), (True, 64)):
        rejected_w = False
        try:
            plan_bitmask(bad_w, bad_h, [], [], True)
        except ValueError:
            rejected_w = True
        _require(rejected_w, f"plan_bitmask accepted invalid dimensions {(bad_w, bad_h)}")

    # Verify Voronoi L2^2 2x2 refinement and half-away-from-zero rounding consistency in pack_oct24.
    _require((_round_half_away(2.5), _round_half_away(-2.5), _round_half_away(0.5 - 2**-54)) == (3, -3, 0),
             "round_half_away tie mismatch")
    oct_rng = Random(0xC190)
    improved_cases = 0
    for k in range(512):
        if k < 128:
            # Bias toward negative-Z octahedral fold diagonals where 2x2 refinement improves L2^2.
            ang = 0.049 * k
            vx, vy, vz = cos(ang), sin(ang), -0.02 - 0.005 * (k % 17)
        else:
            vx, vy, vz = oct_rng.uniform(-1.0, 1.0), oct_rng.uniform(-1.0, 1.0), oct_rng.uniform(-1.0, 1.0)
        vl = sqrt(vx * vx + vy * vy + vz * vz)
        if vl <= 1e-6:
            continue
        ux, uy, uz = _f32(vx / vl), _f32(vy / vl), _f32(vz / vl)
        ox, oy = _oct_encode_f32_rs(ux, uy, uz)
        naive_qx = max(-2047, min(2047, _round_half_away(_f32(ox * 2047.0))))
        naive_qy = max(-2047, min(2047, _round_half_away(_f32(oy * 2047.0))))
        ndx, ndy, ndz = _oct_decode_f32(naive_qx / 2047.0, naive_qy / 2047.0)
        naive_l2 = (ux - ndx) ** 2 + (uy - ndy) ** 2 + (uz - ndz) ** 2
        dx, dy, dz = unpack_oct24(pack_oct24(ux, uy, uz))
        cig_l2 = (ux - dx) ** 2 + (uy - dy) ** 2 + (uz - dz) ** 2
        cig_linf = max(abs(ux - dx), abs(uy - dy), abs(uz - dz))
        _require(cig_l2 <= naive_l2 + 1e-12 and cig_linf <= 0.00068,
                 f"pack_oct24 error regression: l2={cig_l2} naive={naive_l2} linf={cig_linf}")
        if cig_l2 + 1e-12 < naive_l2:
            improved_cases += 1
    _require(improved_cases > 0, "expected Voronoi L2^2 2x2 refinement to strictly improve diagonal cells")

    # Cross-language golden vectors matching render_core_v2.rs::pack_oct24, pack_rgb9e5, and pack_hero_rig16.
    golden_oct = (
        ((1.0, 0.0, -0.02), 0x0287FF),
        ((0.998799741, 0.048980393, -0.024999999), 0x08D7A2),
        ((0.995201826, 0.097843207, -0.029999999), 0x0E974D),
        ((0.989214957, 0.146471158, -0.035000000), 0x13D6FF),
        ((0.980853438, 0.194747478, -0.039999999), 0x18B6B7),
        ((0.970137298, 0.242556319, -0.044999998), 0x1D4674),
        ((0.957092404, 0.289782912, -0.049999997), 0x218636),
        ((0.941749990, 0.336313844, -0.055000000), 0x2595FB),
        ((0.924146831, 0.382037461, -0.059999999), 0x2965C3),
        ((0.904325306, 0.426844001, -0.064999998), 0x2D158D),
        ((0.882332861, 0.470625877, -0.069999993), 0x30A55A),
        ((0.858222425, 0.513278008, -0.075000003), 0x340529),
        ((0.832051754, 0.554698050, -0.079999998), 0x3764F9),
        ((0.803883731, 0.594786465, -0.084999993), 0x3AA4CA),
        ((0.773786008, 0.633447111, -0.090000004), 0x3DD49D),
        ((0.741830766, 0.670587122, -0.094999999), 0x410470),
    )
    for vec, expected_oct in golden_oct:
        got_oct = pack_oct24(*vec)
        _require(got_oct == expected_oct,
                 f"pack_oct24 golden mismatch for {vec}: got {got_oct:#08x}, expected {expected_oct:#08x}")

    golden_rigs = (
        (((0.0, 0.0, 0.0), 0.5, (1.2, 0.9, 0.7), 0.25, 0.5, 0.3, 7, 1.5, 0.2, 0.4, 0.6, True),
         (0x807FF000, 0x82CDCD33, 0x074D8040, 0x4C66337A)),
        (((0.57735026, -0.57735026, -0.57735026), 0.75, (2.5, 1.25, 0.375), 0.4, 0.8, 0.2, 200, 2.5, 0.65, 0.15, 0.95, True),
         (0xBFAAB555, 0x88C14140, 0xC833CC66, 0xF926A6CB)),
        (((-0.31, 0.44, -0.84), 1.0, (0.0, 10.5, 65408.0), 0.0, 1.0, 0.5, 255, _PI_F32, 1.0, 1.0, 1.0, True),
         (0xFF670A38, 0xFFFC0000, 0xFF80FF00, 0xFFFFFFFF)),
        (((0.0, 1.0, 0.0), 0.0, (0.0, 0.0, 0.0), 0.0, 0.0, 0.0, 0, 0.0, 0.0, 0.0, 0.0, False),
         (0x007FF000, 0x00000000, 0x00000000, 0x00000000)),
        (((0.4082483, 0.4082483, -0.8164966), 0.33, (0.18, 0.18, 0.18), 0.5, 0.5, 0.5, 137, 0.7853982, 0.5, 0.5, 0.5, True),
         (0x545FF5FF, 0x6DC6E371, 0x89808080, 0xC0808040)),
    )
    for args, expected_words in golden_rigs:
        got_words = pack_hero_rig16(*args)
        _require(got_words == expected_words,
                 f"pack_hero_rig16 golden mismatch: got {[hex(x) for x in got_words]}, expected {[hex(x) for x in expected_words]}")
        # Also verify the 64 B HERO_LIGHT_F32 pack_hero_light_rigs path matches bit-for-bit on active & zero-dir cases!
        kdir, wt, tint, sss, wr, cr, lut_id, yc, ang, bs, cl, act = args
        if act or not (abs(kdir[0]) + abs(kdir[1]) + abs(kdir[2]) > 1e-12):
            buf64 = bytearray(4096)
            buf64[:64] = HERO_LIGHT_F32.pack(
                kdir[0], kdir[1], kdir[2], wt,
                tint[0], tint[1], tint[2], sss,
                wr, cr, lut_id / 255.0, 0.0,
                yc, ang, bs, cl,
            )
            packed64 = pack_hero_light_rigs(bytes(buf64))
            got64_words = HERO_LIGHT_16.unpack_from(packed64, 0)
            _require(got64_words == expected_words,
                     f"pack_hero_light_rigs golden mismatch: got {[hex(x) for x in got64_words]}, expected {[hex(x) for x in expected_words]}")
        unp = unpack_hero_rig16(*got_words)
        _require(unp["rim_tint_lut_id"] == args[6], "rim_tint_lut_id unpack mismatch")
        if args[11] and (abs(args[0][0]) + abs(args[0][1]) + abs(args[0][2]) > 1e-12):
            _require(unp["active"] is True, "expected active=True")
        else:
            _require(unp["active"] is False, "zero key_dir or inactive flag must decode active=False")

    # Verify FM4Compact 28 B/px pixel codec fidelity on unquantized HDR/normal/depth AOVs.
    raw_px = pack_fm4_compact_pixel(
        beauty=(2.75, 1.125, 0.375),
        albedo_r=(0.731, 0.419, 0.287, 0.613),
        normal=(0.36, 0.48, 0.80),
        motion=(-0.015625, 0.03125),
        depth=14.625,
        spec=(4.5, 2.25, 0.75),
        mask_rgba=(0.91, 0.52, 0.23, 1.0),
        aux=(0.44, 0.87),
    )
    _require(len(raw_px) == 28, "FM4Compact pixel must be 28 B")
    bt, alb, nrm, mot, dep, spc, msk, aux = unpack_fm4_compact_pixel(raw_px)
    for a, b in zip((2.75, 1.125, 0.375), bt):
        _require(abs(a - b) <= 0.01, f"FM4Compact beauty err: {a} vs {b}")
    for a, b in zip((0.36, 0.48, 0.80), nrm):
        _require(abs(a - b) <= 0.02, f"FM4Compact normal err: {a} vs {b}")
    _require(abs(dep - 14.625) < 1e-6 and abs(mot[0] + 0.015625) < 1e-4, "FM4Compact depth/motion err")
    for a, b in zip((4.5, 2.25, 0.75), spc):
        _require(abs(a - b) <= 0.02, f"FM4Compact spec err: {a} vs {b}")
    for a, b in zip((0.731, 0.419, 0.287, 0.613), alb):
        _require(abs(a - b) <= 0.004, f"FM4Compact albedo err: {a} vs {b}")
    for a, b in zip((0.91, 0.52, 0.23, 1.0), msk):
        _require(abs(a - b) <= 0.004, f"FM4Compact mask err: {a} vs {b}")
    for a, b in zip((0.44, 0.87), aux):
        _require(abs(a - b) <= 0.004, f"FM4Compact aux err: {a} vs {b}")


def _trace(dense):
    w, h = 3840, 2160
    full_legacy = plan(w, h, None, None, False)
    frame_bytes = cost(full_legacy, h)
    _require(frame_bytes == w * h * 108, "UHD baseline frame bytes mismatch")
    total, old = 0, []
    for frame in range(24):
        # Already expanded output support, including all taps and the shadow.
        x = 640 + 48 * frame
        boxes = [(x, 512, x + 800, 1664), (x + 128, 1540, x + 1216, 1832)]
        if dense:
            boxes = [(0, 0, w, h)]
        reuse = frame not in (0, 12)  # initial frame and a cut
        masks = plan_bitmask(w, h, old, boxes, reuse)
        # Independent UHD tile-column oracle verifying exact u64 bitmask per 32-px row.
        for j, mask in enumerate(masks):
            y = j * TILE
            active = [(a, c) for a, b, c, d in old + boxes if b < y + TILE and d > y]
            if not reuse:
                active = [(0, w)]
            expected_mask = 0
            for col in range(w // 64):
                if any(col * 64 < c and (col + 1) * 64 > a for a, c in active):
                    expected_mask |= 1 << col
            _require(mask == expected_mask, f"bitmask mismatch at frame={frame} row={j}")
        total += cost_bitmask(masks, w, h, FM4_COMPACT_PLANES)
        old = boxes
    baseline = 24 * frame_bytes
    if dense:
        _require(total == 24 * w * h * 28, f"FM4 dense compact bytes mismatch: {total}")
    else:
        _require(0 < total < baseline // 4, f"FM4 localized bytes mismatch: {total}")
    return dict(name="FM4 dense readback" if dense else "FM4 localized readback",
                unit="GPU readback bytes", baseline=baseline, optimized=total,
                fixture="M7 108 B/px full 32-row strips vs FM4Compact 28 B/px + u64 tile-column bitmask "
                        "per 32-px row (disjoint spans, 24 UHD frames, two cold frames, "
                        + ("full-screen change" if dense else "locked shot, moving 800×1152 subject and shadow")
                        + "). Includes row padding. Excludes host tile reuse, storage and codec work.")


def rig_upload(previous, desired):
    """A full CPU mirror of this physical destination is valid, or None."""
    if len(desired) != 4096:
        raise ValueError("AN1 must supply 64 complete 64-byte rows")
    if previous is None or len(previous) != len(desired):
        return 0, desired
    first = len(desired)
    end = 0
    for i in range(0, len(desired), 64):
        if previous[i:i + 64] != desired[i:i + 64]:
            first = min(first, i)
            end = i + 64
    return (first, desired[first:end]) if end else (0, b"")


# ---------------------------------------------------------------------------
# D12 AN1 HeroLightRig (64 B f32) vs Canonical HeroLightRig16 (16 B, align 16)
# Bit-exact match with designs/tools/render_core_v2.rs::HeroLightRig16:
#   w0: oct24 key_dir (2 x snorm12, bits 0..24) | weight_u8 (bits 24..32)
#   w1: key_tint linear HDR RGB9E5 (u32, [0..65408])
#   w2: sss_u8 | warm_rim_u8<<8 | cool_rim_u8<<16 | rim_tint_lut_id_u8<<24
#   w3: yaw_clamp_pi_u8 | angel_u8<<8 | bangs_shadow_u8<<16 | catchlight_u7<<24 | active_u1<<31
# ---------------------------------------------------------------------------
HERO_LIGHT_F32 = Struct("<16f")
HERO_LIGHT_16 = Struct("<4I")
_require(HERO_LIGHT_F32.size == 64 and HERO_LIGHT_16.size == 16,
         "HeroLightRig ABI sizes must be 64 B / 16 B")


def rim_tint_lut_entry(lut_id):
    """256-entry ROM Rim/Shadow Tint LUT matching render_core_v2.rs::rim_tint_lut_entry."""
    if type(lut_id) is not int or not (0 <= lut_id <= 255):
        raise ValueError(f"rim_tint_lut_id out of 0..255: {lut_id!r}")
    idx = float(lut_id)
    return (
        _f32(0.5 + 0.5 * _f32(sin(_f32(idx * _f32(0.17))))),
        _f32(0.5 + 0.5 * _f32(cos(_f32(idx * _f32(0.23))))),
        _f32(0.5 + 0.5 * _f32(sin(_f32(_f32(idx * _f32(0.31)) + 1.0)))),
    )


def pack_hero_rig16(
    key_dir, weight, key_tint, sss, warm_rim, cool_rim,
    rim_tint_lut_id, yaw_clamp, angel, bangs_shadow, catchlight, active=True,
):
    """Pack HeroRigUnpacked fields into 4x u32 matching render_core_v2.rs::pack_hero_rig16 bit-for-bit."""
    if type(rim_tint_lut_id) is not int or not (0 <= rim_tint_lut_id <= 255):
        raise ValueError(f"rim_tint_lut_id out of 0..255: {rim_tint_lut_id!r}")
    u8 = lambda x: max(0, min(255, _round_half_away(_f32(max(0.0, min(1.0, _f32(x))) * 255.0))))
    u7 = lambda x: max(0, min(127, _round_half_away(_f32(max(0.0, min(1.0, _f32(x))) * 127.0))))
    finite_dir = all(isfinite(c) for c in key_dir)
    if finite_dir:
        kx, ky, kz = _f32(key_dir[0]), _f32(key_dir[1]), _f32(key_dir[2])
        l1 = _f32(_f32(abs(kx) + abs(ky)) + abs(kz))
    else:
        kx, ky, kz = 0.0, 0.0, 0.0
        l1 = 0.0
    safe_dir = (kx, ky, kz) if l1 > _f32(1e-12) else (0.0, 1.0, 0.0)
    active_eff = bool(active) and l1 > _f32(1e-12)
    oct_bits = pack_oct24(*safe_dir)
    w0 = (oct_bits & 0x00FF_FFFF) | (u8(weight) << 24)
    w1 = pack_rgb9e5(*key_tint)
    w2 = u8(sss) | (u8(warm_rim) << 8) | (u8(cool_rim) << 16) | ((rim_tint_lut_id & 0xFF) << 24)
    yc_clamped = max(0.0, min(_PI_F32, _f32(yaw_clamp)))
    yc = max(0, min(255, _round_half_away(_f32(_f32(yc_clamped / _PI_F32) * 255.0))))
    act = 1 if active_eff else 0
    w3 = yc | (u8(angel) << 8) | (u8(bangs_shadow) << 16) | (u7(catchlight) << 24) | (act << 31)
    return (w0, w1, w2, w3)


def unpack_hero_rig16(w0, w1, w2, w3):
    """Unpack 4x u32 HeroLightRig16 matching render_core_v2.rs::unpack_hero_rig16."""
    lut_id = (w2 >> 24) & 0xFF
    return dict(
        key_dir=unpack_oct24(w0),
        weight=((w0 >> 24) & 0xFF) / 255.0,
        key_tint=unpack_rgb9e5(w1),
        sss=(w2 & 0xFF) / 255.0,
        warm_rim=((w2 >> 8) & 0xFF) / 255.0,
        cool_rim=((w2 >> 16) & 0xFF) / 255.0,
        rim_tint_lut_id=lut_id,
        rim_tint_rgb=rim_tint_lut_entry(lut_id),
        yaw_clamp=_f32(((w3 & 0xFF) / 255.0) * _PI_F32),
        angel=((w3 >> 8) & 0xFF) / 255.0,
        bangs_shadow=((w3 >> 16) & 0xFF) / 255.0,
        catchlight=((w3 >> 24) & 0x7F) / 127.0,
        active=(w3 >> 31) != 0,
    )


def _make_hero_light_rig(row, stamp):
    """Deterministic unquantized continuous 64 B HeroLightRig (incl. HDR key_tint > 1.0)."""
    az = 0.0531 * row + 0.0917 * stamp
    el = -0.35 + 0.043 * (row % 19) + 0.0073 * (stamp % 37)
    ce = cos(el)
    kx, ky, kz = ce * cos(az), sin(el), ce * sin(az)
    # Continuous irrational-step floats (NOT pre-quantized to u5/u8 grid points).
    u = lambda a, b: ((row * a + stamp * b + 17) * 0.6180339887498949) % 1.0
    weight = 0.2 + 0.8 * u(13, 7)
    # Linear HDR key_tint up to 3.5x (impossible in RGB8, exact in RGB9E5).
    kr = 0.35 + 3.15 * u(11, 5)
    kg = 0.25 + 2.75 * u(17, 3)
    kb = 0.15 + 2.35 * u(19, 11)
    sss = u(23, 13)
    warm_rim = u(29, 17)
    cool_rim = u(31, 19)
    rim_tint_lut_norm = u(37, 23)
    rim_tint_pad = 0.0
    yaw_clamp = _PI_F32 * u(43, 31)
    angel = u(47, 37)
    bangs_shadow = u(53, 41)
    catchlight = u(59, 43)
    return HERO_LIGHT_F32.pack(
        kx, ky, kz, weight,
        kr, kg, kb, sss,
        warm_rim, cool_rim, rim_tint_lut_norm, rim_tint_pad,
        yaw_clamp, angel, bangs_shadow, catchlight,
    )


def pack_hero_light_rigs(desired):
    """Pack 64 64 B HeroLightRig structs into canonical 16 B HeroLightRig16 (4:1)."""
    if len(desired) != 4096:
        raise ValueError("AN1 must supply 64 complete 64-byte HeroLightRig rows")
    out = bytearray(64 * HERO_LIGHT_16.size)
    u8 = lambda x: max(0, min(255, _round_half_away(_f32(_f32(x) * 255.0))))
    for row in range(64):
        vals = HERO_LIGHT_F32.unpack_from(desired, 64 * row)
        (kx, ky, kz, weight,
         kr, kg, kb, sss,
         warm_rim, cool_rim, lut_norm, lut_pad,
         yaw_clamp, angel, bangs_shadow, catchlight) = vals
        for idx, scalar in enumerate((weight, sss, warm_rim, cool_rim, lut_norm, lut_pad,
                                      angel, bangs_shadow, catchlight)):
            if not isfinite(scalar) or not (0.0 <= scalar <= 1.0):
                raise ValueError(f"HeroLightRig scalar field {idx} out of [0, 1]: {scalar}")
        if not isfinite(yaw_clamp) or not (0.0 <= yaw_clamp <= _PI_F32):
            raise ValueError(f"HeroLightRig yaw_clamp out of [0, PI]: {yaw_clamp}")
        for ch in (kr, kg, kb):
            if not isfinite(ch) or ch < 0.0 or ch > 65408.0:
                raise ValueError(f"HeroLightRig HDR key_tint out of [0, 65408]: {ch}")
        lut_id = u8(lut_norm)
        w0, w1, w2, w3 = pack_hero_rig16(
            (kx, ky, kz), weight, (kr, kg, kb), sss, warm_rim, cool_rim,
            lut_id, yaw_clamp, angel, bangs_shadow, catchlight, active=True,
        )
        HERO_LIGHT_16.pack_into(out, 16 * row, w0, w1, w2, w3)
    return bytes(out)


def unpack_hero_light_rigs(packed):
    """Reconstruct 64 B HeroLightRig structs from canonical 16 B HeroLightRig16."""
    if len(packed) % HERO_LIGHT_16.size:
        raise ValueError("HeroLightRig16 payload must align to 16 bytes")
    rows = len(packed) // HERO_LIGHT_16.size
    out = bytearray(rows * 64)
    for row in range(rows):
        w0, w1, w2, w3 = HERO_LIGHT_16.unpack_from(packed, 16 * row)
        if not (w3 >> 31):
            HERO_LIGHT_F32.pack_into(out, 64 * row, *(0.0,) * 16)
            continue
        kx, ky, kz = unpack_oct24(w0)
        weight = (w0 >> 24) / 255.0
        kr, kg, kb = unpack_rgb9e5(w1)
        sss = (w2 & 0xFF) / 255.0
        warm_rim = ((w2 >> 8) & 0xFF) / 255.0
        cool_rim = ((w2 >> 16) & 0xFF) / 255.0
        lut_norm = ((w2 >> 24) & 0xFF) / 255.0
        yaw_clamp = _f32(((w3 & 0xFF) / 255.0) * _PI_F32)
        angel = ((w3 >> 8) & 0xFF) / 255.0
        bangs_shadow = ((w3 >> 16) & 0xFF) / 255.0
        catchlight = ((w3 >> 24) & 0x7F) / 127.0
        HERO_LIGHT_F32.pack_into(
            out, 64 * row,
            kx, ky, kz, weight,
            kr, kg, kb, sss,
            warm_rim, cool_rim, lut_norm, 0.0,
            yaw_clamp, angel, bangs_shadow, catchlight,
        )
    return bytes(out)


def hero_light_upload_compact(previous, desired):
    """Dirty span over 16 B HeroLightRig16 lighting palette (4:1 vs 64 B HeroLightRig)."""
    packed = pack_hero_light_rigs(desired)
    if previous is None or len(previous) != len(packed):
        return 0, packed
    first = len(packed)
    end = 0
    for i in range(0, len(packed), HERO_LIGHT_16.size):
        if previous[i:i + HERO_LIGHT_16.size] != packed[i:i + HERO_LIGHT_16.size]:
            first = min(first, i)
            end = i + HERO_LIGHT_16.size
    return (first, packed[first:end]) if end else (0, b"")


def _rig_trace(dense):
    """Verify canonical HeroLightRig16 (oct24 + weight_u8 + RGB9E5) on unquantized floats."""
    # PROTO-H05: zero-vector (0, 0, 0) octahedral encode must NOT raise ZeroDivisionError.
    z_oct = pack_oct24(0.0, 0.0, 0.0)
    zx, zy, zz = unpack_oct24(z_oct)
    _require(all(isfinite(v) for v in (zx, zy, zz))
             and abs(zx * zx + zy * zy + zz * zz - 1.0) < 1e-5,
             "zero-vector oct24 must produce a finite unit vector")
    # Out-of-range signed/negative field must raise ValueError rather than silently clamping.
    bad_rig = bytearray(4096)
    bad_rig[:64] = HERO_LIGHT_F32.pack(
        0.0, 1.0, 0.0, -0.25, 1.0, 1.0, 1.0, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5
    )
    rejected = False
    try:
        pack_hero_light_rigs(bytes(bad_rig))
    except ValueError:
        rejected = True
    _require(rejected, "negative HeroLightRig scalar must raise ValueError")

    buffers = [bytearray(4096) for _ in range(3)]
    mirrors = [None] * 3
    total = 0
    for frame in range(120):
        # Stable slots 12..15 animate lighting around a stationary camera.
        # Frame 36 retires slot 55. Frame 72 invalidates the device epoch.
        desired = bytearray(4096)
        for row in range(64):
            if row == 55 and frame >= 36:
                continue
            stamp = frame + 1 if dense or 12 <= row < 16 else 1
            desired[64 * row:64 * row + 64] = _make_hero_light_rig(row, stamp)
        if frame == 72:
            buffers = [bytearray([255]) * 4096 for _ in range(3)]
            mirrors = [None] * 3
        slot = frame % 3
        start, data = hero_light_upload_compact(mirrors[slot], desired)
        _require(start % HERO_LIGHT_16.size == 0 and len(data) % HERO_LIGHT_16.size == 0,
                 "unaligned HeroLightRig16 dirty span")
        _require(start + len(data) <= 64 * HERO_LIGHT_16.size, "HeroLightRig16 span overflow")
        total += len(data)
        expanded = unpack_hero_light_rigs(data)
        dst_start = (start // HERO_LIGHT_16.size) * 64
        buffers[slot][dst_start:dst_start + len(expanded)] = expanded
        # Zero key_dir with nonzero scalar fields must force active=0 (bit 31 == 0) matching render_core_v2.rs.
        if frame == 0:
            zero_dir_rig = bytearray(4096)
            zero_dir_rig[:64] = HERO_LIGHT_F32.pack(
                0.0, 0.0, 0.0, 0.5, 1.2, 0.9, 0.7, 0.25, 0.5, 0.3, 7.0 / 255.0, 0.0, 1.5, 0.2, 0.4, 0.6
            )
            zp = pack_hero_light_rigs(bytes(zero_dir_rig))
            zw0, zw1, zw2, zw3 = HERO_LIGHT_16.unpack_from(zp, 0)
            _require((zw3 >> 31) == 0 and (zw0, zw1, zw2, zw3) == (0x807FF000, 0x82CDCD33, 0x074D8040, 0x4C66337A),
                     f"zero key_dir must force active=0 and match render_core_v2.rs: {(zw0, zw1, zw2, zw3)}")

        # Honest error bounds on unquantized continuous inputs across all 64 * 16 fields:
        #   - oct24 key_dir (0..2): <= 0.00068 (<< 0.004)
        #   - weight_u8, sss_u8, warm/cool_rim_u8, rim_tint_lut_id_u8, angel/bangs_u8, catchlight_u7: <= 0.004
        #   - yaw_clamp_u8 in [0, PI] (12): <= 0.004 * PI
        #   - HDR key_tint RGB9E5 (4..6): <= 0.004 * max(1.0, peak)
        for row in range(64):
            ref_l = HERO_LIGHT_F32.unpack_from(desired, 64 * row)
            got_l = HERO_LIGHT_F32.unpack_from(buffers[slot], 64 * row)
            peak_tint = max(1.0, ref_l[4], ref_l[5], ref_l[6])
            for idx, (a, b) in enumerate(zip(ref_l, got_l)):
                if idx in (4, 5, 6):
                    tol = 0.004 * peak_tint
                elif idx == 12:
                    tol = 0.004 * _PI_F32
                else:
                    tol = 0.004
                _require(abs(a - b) <= tol,
                         f"HeroLightRig16 err frame={frame} row={row} field={idx}: {a} vs {b} (tol={tol})")
        mirrors[slot] = pack_hero_light_rigs(desired)
        _require(hero_light_upload_compact(mirrors[slot], desired) == (0, b""),
                 "no-op HeroLightRig16 upload must emit 0 bytes")
    # Preserve original rig_upload endpoint oracle check.
    ends = bytes([128]) + bytes(4094) + bytes([1])
    _require(rig_upload(bytes(4096), ends) == (0, ends), "rig_upload endpoint mismatch")
    baseline = 120 * 4096
    _require(0 < total <= baseline // 4, f"HeroLightRig16 upload budget exceeded: {total}")
    return dict(name="AN1 dense rigs" if dense else "AN1 local rig edits",
                unit="GPU upload bytes", baseline=baseline, optimized=total,
                fixture="Whole 4 KiB 64 B AN1 HeroLightRig vs canonical 16 B HeroLightRig16 "
                        "(oct24 key dir + weight_u8 + HDR RGB9E5 key_tint + SSS/rim/face controls) "
                        "dirty-span palette, 120 frames, 3 destinations, "
                        + ("all rigs animated" if dense else "4 adjacent animated rigs")
                        + ", one retirement and device reset (unquantized floats, <=0.004 / u4 exact bounds). "
                          "Excludes CPU compares and 3 KiB compact mirror storage.")


def _hi9_checkerboard_rc():
    """D14/D17 HI9: 2x2 checkerboard RC + dilated MDF (R0=2) + u64 8x8 active-surface occupancy mask."""
    side = 64
    tile_side = 8
    tiles_per_row = side // tile_side  # 8 -> 64 tiles in one u64 occupancy bitmask
    rays_per_probe = 16
    frames = 32
    r0 = 2  # cascade-0 non-local shadow reach in probes
    total_probes = side * side  # 4,096 probes

    # Contoured open-world terrain/architecture silhouette: lower half (rows 32..63 = 32 of 64 8x8 tiles)
    # holds active scene surfaces; upper half (rows 0..31) is open sky served by the analytic sky LUT.
    active_tile_mask = 0
    for ty in range(tiles_per_row):
        for tx in range(tiles_per_row):
            if ty >= 4:
                active_tile_mask |= 1 << (ty * tiles_per_row + tx)

    def is_surface_probe(x, y):
        t_idx = (y // tile_side) * tiles_per_row + (x // tile_side)
        return bool((active_tile_mask >> t_idx) & 1)

    def occluder_box(frame):
        ox = 4 + (frame * 2) % 44
        oy = 40
        return ox, oy, ox + 12, oy + 12

    def in_box(x, y, x0, y0, x1, y1, dilate=0):
        return (x0 - dilate) <= x < (x1 + dilate) and (y0 - dilate) <= y < (y1 + dilate)

    def eval_probe(x, y, frame):
        if not is_surface_probe(x, y):
            return 0  # analytic sky LUT (no cascade-0 surface geometry)
        x0, y0, x1, y1 = occluder_box(frame)
        # Direct body hit inside 12x12 box + non-local shadow penumbra up to R0=2 probes away.
        body = 1 if in_box(x, y, x0, y0, x1, y1, 0) else 0
        shadow = 1 if in_box(x, y, x0, y0, x1, y1, r0) else 0
        return (x * 13 + y * 29 + body * 101 + shadow * 53) & 0xFFFF

    # First prove that undilated MDF (R0=0) leaves real non-local shadow ghosts on frame 1.
    undilated_cache = [eval_probe(x, y, 0) for y in range(side) for x in range(side)]
    undilated_ghosts = 0
    ox0, oy0, ox1, oy1 = occluder_box(1)
    px0, py0, px1, py1 = occluder_box(0)
    for y in range(side):
        for x in range(side):
            if not is_surface_probe(x, y):
                continue
            in_phase = (x & 1) == 1 and (y & 1) == 0
            raw_dirty = in_box(x, y, ox0, oy0, ox1, oy1, 0) != in_box(x, y, px0, py0, px1, py1, 0)
            if in_phase or raw_dirty:
                undilated_cache[y * side + x] = eval_probe(x, y, 1)
            if undilated_cache[y * side + x] != eval_probe(x, y, 1):
                undilated_ghosts += 1
    _require(undilated_ghosts > 0, "non-local shadow reach must expose undilated R0=0 MDF ghosts")

    # Baseline: dense full-grid 64x64 cascade-0 raymarch every frame (incl. sky tiles).
    baseline_rays = frames * total_probes * rays_per_probe

    # Optimized: u64 8x8 active-surface occupancy bitmask + 2x2 checkerboard + dilated MDF (R0=2).
    # Honestly charges full cold frame-0 raymarch on all active-surface probes.
    cache = [0] * total_probes
    opt_rays = 0
    for frame in range(frames):
        phase_x = frame & 1
        phase_y = (frame >> 1) & 1
        cx0, cy0, cx1, cy1 = occluder_box(frame)
        px0, py0, px1, py1 = occluder_box(max(0, frame - 1))
        for y in range(side):
            for x in range(side):
                idx = y * side + x
                if not is_surface_probe(x, y):
                    cache[idx] = 0
                elif frame == 0:
                    cache[idx] = eval_probe(x, y, 0)
                    opt_rays += rays_per_probe
                else:
                    in_phase = (x & 1) == phase_x and (y & 1) == phase_y
                    # Dilate MDF invalidation footprint by R0=2 probes (body + shadow penumbra deltas).
                    body_cur = in_box(x, y, cx0, cy0, cx1, cy1, 0)
                    body_prev = in_box(x, y, px0, py0, px1, py1, 0)
                    shad_cur = in_box(x, y, cx0, cy0, cx1, cy1, r0)
                    shad_prev = in_box(x, y, px0, py0, px1, py1, r0)
                    mdf_dirty = (body_cur != body_prev) or (shad_cur != shad_prev)
                    if in_phase or mdf_dirty:
                        cache[idx] = eval_probe(x, y, frame)
                        opt_rays += rays_per_probe
                # Verify 0 shadow ghosts and 100% exact parity on all 4,096 probes.
                _require(cache[idx] == eval_probe(x, y, frame),
                         f"HI9 shadow ghost at frame={frame} ({x},{y})")

    # The sky mask alone removes half of the grid. A baseline with the same mask isolates HI9.
    masked_rays = frames * rays_per_probe * sum(
        is_surface_probe(x, y) for y in range(side) for x in range(side))
    _require(2 * masked_rays == baseline_rays, "half of the grid is sky")
    return [dict(name=name, unit="ray evaluations", baseline=rays, optimized=opt_rays,
                fixture=lead + "64×64 cascade-0 raymarch vs HI9 2×2 checkerboard + dilated MDF (R0=2 probes) "
                        "+ u64 8×8 active-surface occupancy mask (32 frames incl. cold frame-0 surface boot, "
                        "16 rays/probe, moving 12×12 occluder with 2-probe shadow reach, 0 shadow ghosts).")
            for name, rays, lead in (
                ("HI9 2x2 checkerboard RC", baseline_rays, "Unmasked baseline: half of this reduction is the sky mask. "),
                ("HI9 2x2 checkerboard RC, masked baseline", masked_rays, "Baseline with the same sky mask. "))]


def run():
    _verify()
    return [_trace(False), _trace(True), _rig_trace(False), _rig_trace(True), *_hi9_checkerboard_rc()]


if __name__ == "__main__":
    print(run())
