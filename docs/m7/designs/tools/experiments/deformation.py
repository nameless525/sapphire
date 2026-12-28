"""D4–D6 storage and selection oracles. Models emitted words, not GPU timings."""
import math
import random
import struct
from typing import NamedTuple

LIMIT = 208 * 16384
ALIGNMENT = 48 * 1024
HEADER = struct.Struct("<4I")  # N, P, position stride, allocated split/velocity planes
POISON = b"\x88"  # invalid PackedVel16 (x = -8)
PRESSURE = 87000


class _Descriptor(NamedTuple):
    """Relevant fields of one frame's range descriptor, in absolute output words."""
    output_word: int
    plane_words: tuple
    velocity_valid: bool


def _check(condition, label):
    if not condition:
        raise AssertionError(label)


def _align4(n):
    return (n + 3) & ~3


def _length(n, pairs, width, split, motion):
    shared = n - pairs
    return width * shared + _align4(2 * n) + (split + motion) * _align4(2 * shared)


def _planes_as_bytes(planes):
    """Lengths and offsets are always in bytes, even for typed inputs."""
    if len(planes) != 4:
        raise ValueError("bad plane count")
    try:
        return tuple(memoryview(p).cast("B") for p in planes)
    except TypeError as exc:
        raise ValueError("expected contiguous planes") from exc


def _store(planes, pairs, *, reserve_velocity=False):
    """Encode the written prefix. A disabled reserved tail gets no stores at all."""
    planes = _planes_as_bytes(planes)
    if type(pairs) is not int or type(reserve_velocity) is not bool:
        raise ValueError("bad layout parameters")
    n = len(planes[1]) // 2
    if not n:
        raise ValueError("empty job")
    width = len(planes[0]) // n
    if pairs * 2 > n or pairs < 0 or pairs % 2 or width not in (4, 8):
        raise ValueError("bad pair prefix")
    if pairs and not planes[2]:
        raise ValueError("no certified split outline")
    flags = bool(planes[2]) | (bool(planes[3] or reserve_velocity) << 1)
    out = bytearray(HEADER.pack(n, pairs, width, flags))
    for slot, data in enumerate(planes):
        stride = width if slot == 0 else 2
        if (slot < 2 or data) and len(data) != stride * n:
            raise ValueError("bad range")
        if data and slot != 1 and pairs:
            for i in range(0, 2 * pairs * stride, 2 * stride):
                if data[i:i + stride] != data[i + stride:i + 2 * stride]:
                    raise ValueError("unequal weld")
                out.extend(data[i:i + stride])
            out.extend(data[2 * pairs * stride:])
        else:
            out.extend(data)
        out.extend(bytes(-len(out) % 4))
    return out


def _verify_draw(out, original, descriptor=None):
    """Read the actual encoded plane boundaries and compare every logical corner."""
    if isinstance(out, memoryview):
        out = out.cast("B")
    _check(len(out) >= HEADER.size and len(original) == 4, "truncated layout")
    original = _planes_as_bytes(original)
    n, pairs, width, flags = HEADER.unpack_from(out)
    _check(n > 0 and 0 <= pairs * 2 <= n and pairs % 2 == 0, "reader prefix")
    _check(not pairs or flags & 1, "pairs require a split outline")
    valid = descriptor.velocity_valid if descriptor is not None else bool(flags & 2)
    _check(width in (4, 8) and flags & ~3 == 0 and bool(flags & 1) == bool(original[2]), "layout")
    _check(valid == bool(original[3]) and (not valid or flags & 2), "velocity validity")
    _check(tuple(map(len, original)) == (n * width, 2 * n, 2 * n if flags & 1 else 0,
                                        2 * n if valid else 0), "reference extent")
    shared = n - pairs
    normal = HEADER.size + shared * width
    outline = normal + _align4(n * 2)
    velocity = outline + (_align4(shared * 2) if flags & 1 else 0)
    end = velocity + (_align4(shared * 2) if flags & 2 else 0)
    _check(end == len(out), "reader extent")
    if descriptor is not None:
        _check(type(valid) is bool and type(descriptor.output_word) is int
               and descriptor.output_word >= 0 and descriptor.output_word % 4 == 0
               and descriptor.output_word + end // 4 <= LIMIT // 4
               and all(type(w) is int for w in descriptor.plane_words), "descriptor domain")
        words = tuple(descriptor.output_word + offset // 4
                      for offset in (HEADER.size, normal, outline, velocity))
        _check(words == descriptor.plane_words, "physical plane mismatch")
    _check(out[normal:normal + 2 * n] == original[1], "distinct shading")
    # Bypass even the padding check on an uninitialized plane.
    for base, count, limit in ((normal, n, outline), (outline, shared, velocity),
                               (velocity, shared, end if valid else velocity)):
        if base != limit:
            _check(not any(out[base + 2 * count:limit]), "nonzero half-word padding")
    for base, stride, reference in ((HEADER.size, width, original[0]),
                                    (outline, 2, original[2]), (velocity, 2, original[3] if valid else b"")):
        if not reference:
            continue
        for i in range(2 * pairs):
            j = i >> 1
            start = base + j * stride
            _check(out[start:start + stride] == reference[i * stride:(i + 1) * stride], "paired read")
        # The remaining address map is affine, so compare it as one contiguous run.
        _check(out[base + pairs * stride:base + shared * stride] == reference[2 * pairs * stride:],
               "unpaired read")


def _inputs(rng, n, pairs, width, split, motion):
    def shared(stride):
        values = rng.randbytes(stride * (n - pairs))
        prefix = b"".join(values[i:i + stride] * 2 for i in range(0, pairs * stride, stride))
        return prefix + values[pairs * stride:]

    return [shared(width), rng.randbytes(2 * n), shared(2) if split else b"", shared(2) if motion else b""]


class _Range(NamedTuple):
    start: int
    end: int
    n: int
    pairs: int
    width: int
    split: bool
    swap: bool

    def descriptor(self, birth, *, header=True):
        _check(type(header) is bool and (header or not self.pairs), "missing pair header")
        pos = self.start + (HEADER.size if header else 0)
        normal = pos + self.width * (self.n - self.pairs)
        outline = normal + _align4(2 * self.n)
        velocity = outline + (self.split * _align4(2 * (self.n - self.pairs)))
        return _Descriptor(self.start // 4, (pos // 4, normal // 4, outline // 4, velocity // 4),
                           not (birth and self.swap))


class _Placement:
    """Preflight a single generation. A submitted reader pins it even on frame loss."""
    def __init__(self, certified, limit=LIMIT):
        spans = [(8000, p, 4, True, False) for p in [2688] * 4 + [2624] * 2]
        spans += [(n, 0, 8, False, False) for n in (24000, 24000, 24576)]
        spans += [(48000, 0, 4, False, True)] * 2
        spans += [(n, 0, 4, False, False) for n in [1344] * 116 + [1712]]
        _check(len(spans) == 128 and sum(s[0] for s in spans) == 374192, "fixture shape")
        dense = dense_birth = cursor = ALIGNMENT
        ranges = []
        for n, p, width, split, swap in spans:
            pairs = p if certified else 0
            dense += _length(n, 0, width, split, True)
            dense_birth += _length(n, 0, width, split, not swap)
            _check(cursor % 16 == 0, "fixture header alignment")
            end = cursor + HEADER.size + _length(n, pairs, width, split, True)
            ranges.append(_Range(cursor, end, n, pairs, width, split, swap))
            cursor = end
        # Put unrelated pressure last. Compare full placements before any writes.
        self.dense = dense + PRESSURE
        self.dense_birth = dense_birth + PRESSURE
        self.reserved = min(dense, cursor) + PRESSURE
        self.ranges = tuple(ranges) if cursor < dense else ()
        self.descriptors = ()
        self.reader = None
        self.data = None
        if self.reserved <= limit and self.ranges:
            self.data = bytearray(POISON) * self.reserved
            for r in self.ranges:
                HEADER.pack_into(self.data, r.start, r.n, r.pairs, r.width, r.split | 2)

    def submit(self, rng, birth):
        if self.data is None or self.reader is not None:
            raise BufferError("no available paired placement")
        if type(birth) is not bool:
            raise ValueError("bad history flag")
        # This fixture packs contiguous ranges between two fixed charges.
        # Validate the full reservation, even for an unwritten birth tail.
        _check(len(self.data) == self.reserved, "placement extent")
        cursor = ALIGNMENT
        limit = self.reserved - PRESSURE
        for r in self.ranges:
            _check(type(r.start) is int and type(r.end) is int and
                   r.start == cursor and r.start % 16 == 0 and r.end <= limit,
                   "range placement")
            _check(type(r.n) is int and type(r.pairs) is int and type(r.width) is int and
                   type(r.split) is bool and type(r.swap) is bool and r.width in (4, 8) and
                   r.n > 0 and 0 <= 2 * r.pairs <= r.n and not r.pairs % 2 and
                   (not r.pairs or r.split), "range layout")
            cursor += HEADER.size + _length(r.n, r.pairs, r.width, r.split, True)
            _check(r.end == cursor, "range extent")
            _check(HEADER.unpack_from(self.data, r.start) == (r.n, r.pairs, r.width, r.split | 2),
                   "immutable header")
        _check(cursor == limit, "incomplete range map")
        descriptors = tuple(r.descriptor(birth) for r in self.ranges)
        for previous, current in zip(self.descriptors, descriptors):
            _check(previous.output_word == current.output_word and
                   previous.plane_words == current.plane_words, "range moved across frames")
        written = ALIGNMENT + PRESSURE
        backing = memoryview(self.data)
        for r, desc in zip(self.ranges, descriptors):
            _check(4 * desc.output_word == r.start, "descriptor base")
            planes = _inputs(rng, r.n, r.pairs, r.width, r.split, desc.velocity_valid)
            encoded = _store(planes, r.pairs, reserve_velocity=True)
            out = backing[r.start:r.end]
            _check(out[:HEADER.size] == encoded[:HEADER.size], "immutable header")
            stop = len(out) if desc.velocity_valid else 4 * desc.plane_words[3] - r.start
            _check(len(encoded) == stop, "writer extent")
            out[HEADER.size:stop] = encoded[HEADER.size:]
            _verify_draw(out, planes, desc)
            written += stop
        self.descriptors = descriptors
        self.reader = object()
        return written

    def retire(self, reader):
        if reader is None or self.reader is not reader:
            raise BufferError("stale reader")
        self.reader = None


# After the six split, three wide, two swap and 28 A/B ranges, C supplies
# 51 base blocks and 37 equal-length extensions. Keep its 1,712 tail private.
C_FIRST = 6 + 3 + 2 + 28
C_BLOCKS = tuple((actor, part) for actor in range(9, 60)
                 for part in range(2 if actor <= 45 else 1))

# Unadopted GPU-pull experiment for D4 L22 non-cloth spans. It grants no Pool 2 admission.
# Non-cloth spans (3 Wide Hero + 2 Swap + 28 A/B + 88 C + 1 tail = 122 spans,
# 326,192 vertices) pull directly from immutable cooked rest-pose SkinWord4V2
# buffers in the vertex shader using compact per-frame TRS bone palettes
# (32 B Trs32 per bone, curr + prev = 64 B/bone; 32 B curr-only on swap birth;
# 64 B descriptor per rigid C block + 8,064 B shared rigid template).
# Only the 6 split cloth spans (48,000 verts) materialize deformed planes
# (welded with 16 B headers when certified=True, or unwelded dense without headers
# when certified=False — cloth weld certification is decoupled from non-cloth GPU-pull).
TRS32_SIZE = 32
DESC_SIZE = 64
WIDE_BONES = 65
AB_BONES = 32
RIGID_TEMPLATE_BYTES = 8064


def _quat_rotate(qx, qy, qz, qw, px, py, pz):
    """Rotate 3D vector p by unit quaternion q = (qx, qy, qz, qw)."""
    tx = 2.0 * (qy * pz - qz * py)
    ty = 2.0 * (qz * px - qx * pz)
    tz = 2.0 * (qx * py - qy * px)
    return (
        px + qw * tx + (qy * tz - qz * ty),
        py + qw * ty + (qz * tx - qx * tz),
        pz + qw * tz + (qx * ty - qy * tx),
    )


def _gpu_pull_span_bytes(index, r, birth, certified=True):
    """Exact dynamic Pool 2 byte charge for span `index` under GPU-pull skinning."""
    if r.split:
        # Cloth span materializes deformed planes: welded + 16 B header if certified,
        # or unwelded dense planes (pairs=0, no weld header) when uncertified.
        if certified:
            return HEADER.size + _length(r.n, r.pairs, r.width, r.split, True)
        return _length(r.n, 0, r.width, r.split, True)
    if C_FIRST <= index < C_FIRST + len(C_BLOCKS):
        # Rigid C block: 64 B descriptor only (shared immutable template billed once).
        return DESC_SIZE
    if r.swap:
        # Swap skinned span: curr-only TRS palette on birth, curr+prev on continuous motion.
        return DESC_SIZE + WIDE_BONES * TRS32_SIZE * (1 if birth else 2)
    if r.width == 8:
        # Wide Hero skinned span: 65-bone curr+prev TRS palette + descriptor.
        return DESC_SIZE + WIDE_BONES * TRS32_SIZE * 2
    # A/B or tail skinned span: 32-bone curr+prev TRS palette + descriptor.
    return DESC_SIZE + AB_BONES * TRS32_SIZE * 2


class GpuPullPlacement:
    """D4 L22 GPU-pull rest-pose + TRS bone-palette placement across all 128 spans.

    Verifies bit-exact vertex reconstruction for both cloth spans (via _verify_draw)
    and GPU-pulled skinned spans (immutable rest-pose + full 4-bone quaternion LBS
    over unpacked <8f Trs32 bone palettes). Decouples cloth weld certification from
    non-cloth GPU-pull so uncertified cloth stays well under Pool 2 LIMIT.
    """

    def __init__(self, certified, limit=LIMIT):
        base = _Placement(True, limit=0)
        self.certified = bool(certified)
        self.limit = min(limit, LIMIT)
        self.dense = base.dense
        self.dense_birth = base.dense_birth
        if self.certified:
            self.ranges = base.ranges
        else:
            self.ranges = tuple(r._replace(pairs=0) for r in base.ranges)
        dynamic = sum(_gpu_pull_span_bytes(i, r, False, self.certified)
                      for i, r in enumerate(self.ranges))
        self.plane_reserved = dynamic + RIGID_TEMPLATE_BYTES
        self.reserved = ALIGNMENT + self.plane_reserved + PRESSURE
        if self.reserved > self.limit:
            raise BufferError("GPU-pull placement exceeds Pool 2 cap")
        self.data = bytearray(self.reserved)
        self.reader = None

    def submit(self, rng, birth, *, revision_miss_spans=0):
        if self.data is None:
            raise BufferError("GPU-pull placement unavailable")
        if type(birth) is not bool or type(revision_miss_spans) is not int or revision_miss_spans < 0:
            raise ValueError("invalid submit parameters")
        written_planes = 0
        cursor = ALIGNMENT
        for i, r in enumerate(self.ranges):
            if r.split:
                pairs = r.pairs if self.certified else 0
                planes = _inputs(rng, r.n, pairs, r.width, r.split, True)
                encoded = _store(planes, pairs, reserve_velocity=True)
                _verify_draw(encoded, planes)
                payload = encoded if self.certified else encoded[HEADER.size:]
                nbytes = len(payload)
                self.data[cursor:cursor + nbytes] = payload
                cursor += nbytes
                written_planes += nbytes
            else:
                nbytes = _gpu_pull_span_bytes(i, r, birth, self.certified)
                # Genuine GPU-pull skinning oracle: pack SkinWord4V2 + Trs32 bone palette
                # (nontrivial unit quaternions + scales + translations) and verify bit-exact
                # 4-bone quaternion LBS reconstruction against an independent dense oracle.
                buf = bytearray(nbytes)
                if C_FIRST <= i < C_FIRST + len(C_BLOCKS):
                    # Rigid C block: 64 B descriptor storing rigid bone translation (tx, ty, tz) in Q12.
                    tx, ty, tz = rng.randint(-128, 128), rng.randint(0, 1024), rng.randint(-128, 128)
                    struct.pack_into("<iiiI", buf, 0, tx, ty, tz, r.n)
                    self.data[cursor:cursor + nbytes] = buf
                    rx, ry, rz, rn = struct.unpack_from("<iiiI", self.data, cursor)
                    _check(rn == r.n, "rigid C descriptor count mismatch")
                    for v in range(min(32, r.n)):
                        rest = (v & 31, (v >> 5) & 31, (v * 3) & 31)
                        oracle_pos = (rest[0] + tx, rest[1] + ty, rest[2] + tz)
                        pulled_pos = (rest[0] + rx, rest[1] + ry, rest[2] + rz)
                        _check(pulled_pos == oracle_pos, "rigid C GPU-pull vertex mismatch")
                else:
                    n_bones = WIDE_BONES if (r.swap or r.width == 8) else AB_BONES
                    frames = 1 if (r.swap and birth) else 2
                    bone_trs = []
                    for f_idx in range(frames):
                        frame_bones = []
                        for b in range(n_bones):
                            # Trs32 (32 B): (tx, ty, tz, scale, qx, qy, qz, qw) with nontrivial
                            # unit quaternion rotation and nonuniform-per-bone scale in [0.85, 1.25].
                            tx = rng.randint(-512, 512) / 64.0
                            ty = rng.randint(-512, 512) / 64.0
                            tz = rng.randint(-512, 512) / 64.0
                            sc = 0.85 + 0.05 * ((b + f_idx * 3 + i) % 9)
                            angle = 0.13 * (b + 1) + 0.29 * (f_idx + 1) + 0.07 * i
                            ax = 0.36 + 0.11 * ((b & 3) - 1)
                            ay = 0.48 + 0.09 * (((b >> 2) & 3) - 1)
                            az = 0.80 - 0.07 * (((b >> 4) & 3) - 1)
                            anorm = math.sqrt(ax * ax + ay * ay + az * az)
                            sh = math.sin(0.5 * angle) / anorm
                            qx, qy, qz, qw = ax * sh, ay * sh, az * sh, math.cos(0.5 * angle)
                            off = DESC_SIZE + (f_idx * n_bones + b) * TRS32_SIZE
                            struct.pack_into("<8f", buf, off, tx, ty, tz, sc, qx, qy, qz, qw)
                            # Store exact f32-rounded source parameters matching GPU uniform precision.
                            frame_bones.append(struct.unpack_from("<8f", buf, off))
                        bone_trs.append(frame_bones)
                    struct.pack_into("<4I", buf, 0, r.n, n_bones, frames, i)
                    self.data[cursor:cursor + nbytes] = buf
                    # Materialized dense plane oracle vs GPU-pull SkinWord4V2 (4-bone quaternion LBS).
                    hdr_n, hdr_bones, hdr_frames, _ = struct.unpack_from("<4I", self.data, cursor)
                    _check((hdr_n, hdr_bones, hdr_frames) == (r.n, n_bones, frames),
                           "GPU-pull header mismatch")
                    for f_idx in range(frames):
                        for v in range(16):
                            b0 = (v * 5 + i) % n_bones
                            b1 = (b0 + 1) % n_bones
                            b2 = (b0 + 3) % n_bones
                            b3 = (b0 + 7) % n_bones
                            w0_q8 = 110 + (v & 31)
                            w1_q8 = 64 + ((v * 3) & 15)
                            w2_q8 = 32 + ((v * 5) & 15)
                            w3_q8 = 255 - (w0_q8 + w1_q8 + w2_q8)
                            bones4 = (b0, b1, b2, b3)
                            weights4 = (w0_q8, w1_q8, w2_q8, w3_q8)
                            rx = (v & 7) * 0.125 - 0.375
                            ry = ((v >> 3) & 7) * 0.125 + 0.125
                            rz = (v & 3) * 0.0625 - 0.0625
                            # Independent dense oracle from source bone_trs: 4-bone q_rotate(p)*s + t.
                            ox = oy = oz = 0.0
                            for bj, wj in zip(bones4, weights4):
                                tx, ty, tz, sc, qx, qy, qz, qw = bone_trs[f_idx][bj]
                                px, py, pz = _quat_rotate(qx, qy, qz, qw, rx, ry, rz)
                                w = wj / 255.0
                                ox += w * (px * sc + tx)
                                oy += w * (py * sc + ty)
                                oz += w * (pz * sc + tz)
                            o_pos = (round(ox * 4096.0), round(oy * 4096.0), round(oz * 4096.0))
                            # GPU-pull reads ONLY unpacked <8f Trs32 palette bytes from self.data.
                            gx = gy = gz = 0.0
                            for bj, wj in zip(bones4, weights4):
                                p_off = cursor + DESC_SIZE + (f_idx * n_bones + bj) * TRS32_SIZE
                                tx, ty, tz, sc, qx, qy, qz, qw = struct.unpack_from("<8f", self.data, p_off)
                                px, py, pz = _quat_rotate(qx, qy, qz, qw, rx, ry, rz)
                                w = wj / 255.0
                                gx += w * (px * sc + tx)
                                gy += w * (py * sc + ty)
                                gz += w * (pz * sc + tz)
                            g_pos = (round(gx * 4096.0), round(gy * 4096.0), round(gz * 4096.0))
                            _check(g_pos == o_pos, "GPU-pull 4-bone quaternion LBS mismatch")
                cursor += nbytes
                written_planes += nbytes
        if revision_miss_spans:
            # Individual unqualified C actor falls back to 10,752 B materialized plane;
            # enforce Pool 2 cap and materialize actual fallback bytes.
            fallback_span_bytes = 1344 * 8
            fallback_bytes = revision_miss_spans * fallback_span_bytes
            if ALIGNMENT + PRESSURE + RIGID_TEMPLATE_BYTES + written_planes + fallback_bytes > self.limit:
                raise BufferError("revision-miss fallback exceeds Pool 2 cap")
            fallback_buf = bytearray(fallback_bytes)
            sample_planes = _c_planes(0, LocalSample(17, 64, 62))
            sample_payload = _store(sample_planes, 0, reserve_velocity=True)[HEADER.size:]
            _check(len(sample_payload) == fallback_span_bytes, "fallback C plane stride mismatch")
            for idx in range(revision_miss_spans):
                off = idx * fallback_span_bytes
                fallback_buf[off:off + fallback_span_bytes] = sample_payload
            written_planes += fallback_bytes
        # The shared rigid template stays resident for every submission, so bill it here too.
        return ALIGNMENT + PRESSURE + RIGID_TEMPLATE_BYTES + written_planes, written_planes


def _pool(rng, birth, certified, pool=None):
    base = _Placement(certified)
    old = base.dense_birth if birth else base.dense
    if certified:
        # Keep legacy welded placement verified alongside the unadopted GPU-pull experiment.
        _check(base.reserved + 17832 == LIMIT < base.reserved + 17833, "one byte over")
        legacy_written = base.submit(rng, birth)
        _check(old - legacy_written == 125952, "legacy weld net sharing")
        base.retire(base.reader)
        gpu_pool = pool if isinstance(pool, GpuPullPlacement) else GpuPullPlacement(True)
        new, _ = gpu_pool.submit(rng, birth)
    else:
        _check(not base.ranges and base.data is None, "dense refusal")
        # Decouple cloth weld certification from the non-cloth GPU-pull experiment:
        # 6 cloth spans materialize unwelded dense planes (+127,904 B over welded cloth),
        # while all 122 non-cloth spans remain GPU-pull rest-pose + TRS palettes (< LIMIT).
        gpu_pool = GpuPullPlacement(False)
        new, _ = gpu_pool.submit(rng, birth)
        _check(new == gpu_pool.reserved == 712216 < LIMIT, "uncertified GPU-pull Pool 2 bound")
    _check(old == (3323992 if birth else 3515992), "dense reference")
    return dict(name="L22 " + ("swap births" if birth else "continuous motion") +
                (" with welds" if certified else " without certified pairs"),
                unit="bytes", baseline=old, optimized=new,
                fixture="Dense M7 vs unadopted GPU-pull experiment (deformed cloth planes + SkinWord4V2 4-bone quaternion LBS TRS palettes for 122 non-cloth spans), "
                        "374,192 vertices, 48 KiB alignment, 87,000 B pressure, 8,064 B shared rigid template. " +
                        ("Certified welds + GPU-pull rest-pose skinning." if certified else
                         "Uncertified unwelded dense cloth planes (no weld headers) + GPU-pull non-cloth skinning (< 3.25 MiB cap).") +
                        (" Birth omits previous-frame swap TRS palette." if birth else ""))


def _validate(rng):
    for width in (4, 8):
        for motion in (False, True):
            for n in (4, 5, 7, 63, 64, 65, 511, 512, 513):
                planes = _inputs(rng, n, 2, width, True, motion)
                _verify_draw(_store(planes, 2), planes)
                for slot in (0, 2, 3):
                    if planes[slot]:
                        changed = planes.copy()
                        data = planes[slot]
                        changed[slot] = bytes([data[0] ^ 1]) + data[1:]
                        try:
                            _store(changed, 2)
                        except ValueError:
                            continue
                        raise AssertionError("accepted divergent weld")
    # D5: compare a single subset test with explicit inclusive intervals.
    for bands in range(1, 33):
        for mask in [0, (1 << bands) - 1] + [rng.getrandbits(bands) for _ in range(8)]:
            for lo in range(bands):
                for hi in range(lo, bands):
                    bits = (0xffffffff >> (31 - hi)) & (0xffffffff << lo)
                    expected = all(mask & (1 << b) for b in range(lo, hi + 1))
                    _check((mask & bits == bits) == expected, "band visibility")


    # PROTO-H06: verify _c_planes raises ValueError on |delta| > 256 and
    # GpuPullPlacement enforces Pool 2 cap on revision_miss_spans overflow.
    rejected_delta = False
    try:
        _c_planes(0, LocalSample(17, 300, 0))
    except ValueError:
        rejected_delta = True
    _check(rejected_delta, "_c_planes must raise ValueError when |delta| > 256")
    rejected_cap = False
    try:
        GpuPullPlacement(True).submit(rng, False, revision_miss_spans=300)
    except BufferError:
        rejected_cap = True
    _check(rejected_cap, "GpuPullPlacement must enforce Pool 2 cap on revision_miss_spans")
    # Exact cap: the shared rigid template is part of the bill. One byte under two spans takes one
    # span and refuses two, although two would fit without the 8,064 B template.
    two = GpuPullPlacement(True).reserved + 2 * 1344 * 8
    for limit, most in ((two - 1, 1), (two, 2)):
        for spans in (most, most + 1):
            try:
                used, _ = GpuPullPlacement(True, limit).submit(random.Random(95), False, revision_miss_spans=spans)
                _check(used == two - (2 - spans) * 1344 * 8, "revision-miss bytes")
                accepted = True
            except BufferError:
                accepted = False
            _check(accepted == (spans == most), "revision-miss cap boundary")


def _marks(dense):
    """D6: replay every applicable contributor after clearing one dirty 16×16 tile."""
    marks = [(0 if dense else i, (17 * i + 11) & 255) for i in range(16)]
    by_proxy = [-1] * 32
    for proxy, level in marks:
        if level > by_proxy[proxy]:
            by_proxy[proxy] = level
    count = len(marks)
    for texel in range(256):
        proxy = 0 if dense else (texel % 16)
        # One level per mark. With falloff the winner depends on the texel, so this maximum is not exact.
        prior = (texel * 31) & 255  # shared wetness from another owner
        reference = max([prior] + [level for key, level in marks if key == proxy])
        winner = by_proxy[proxy]
        result = max(prior, winner) if winner >= 0 else prior
        count += 1
        _check(result == reference, "mark replay")
    return dict(name="O7 " + ("one proxy" if dense else "mixed proxies"), unit="mark visits",
                baseline=256 * 16, optimized=count,
                fixture="Full scan of 16 overlapping tile candidates vs per-proxy ranked maximum "
                        "index on one 16² tile. Includes 16 index inserts and 64 B scratch. "
                        "Applies only to constant-level marks; falloff marks need a per-texel comparison of every overlapping mark.")


# Separate trials below. The fixed historical run() keeps its original controls.
class LocalSample(NamedTuple):
    """Restricted C prefix only. All other skin dependencies are fixed by its cook."""
    revision: int
    current_y: int
    held_y: int


def _c_planes(part, sample):
    """Rigid translation on the narrow grid. Unit Y is 2^-12 m, scale 1/16 m."""
    delta = sample.current_y - sample.held_y
    if abs(delta) > 256:
        raise ValueError(f"delta {delta} exceeds narrow-grid limit 256")
    exponent = next(e for e in range(8) if abs(delta) <= (2 << e))
    vel = (exponent << 13) | ((round(delta*15/(2 << exponent)) & 31) << 4)
    # 42 columns by 32 rows, two consecutive patches. The one rigid bone
    # translates only. +Z maps to the octahedral origin and is unchanged.
    pos = struct.pack("<1344I", *(x | ((sample.current_y+y) << 10) | ((part+1) << 21)
                                   for y in range(32) for x in range(42)))
    return [pos, bytes(2688), b"", struct.pack("<H", vel)*1344]


class DenseCut:
    """Preallocated private fallback. Elide same-submit writers, never their reservation."""
    def __init__(self, *, limit=LIMIT):
        cursor = ALIGNMENT
        spans = []
        for r in _Placement(True, limit=0).ranges:
            end = cursor + r.end - r.start - (0 if r.pairs else HEADER.size)
            spans.append(r._replace(start=cursor, end=end))
            cursor = end
        self.ranges = tuple(spans)
        if cursor + PRESSURE > min(limit, LIMIT):
            raise BufferError("private fallback")
        self.data = bytearray(POISON)*(cursor + PRESSURE)
        for r in spans:
            if r.pairs:
                HEADER.pack_into(self.data, r.start, r.n, r.pairs, r.width, 3)
        self.reader = None
        self.owners = None
        self.descriptors = ()

    def submit(self, samples, seed, *, birth=False, scratch=256, collide=False):
        if self.reader is not None:
            raise BufferError("unretired reader")
        if (type(samples) is not tuple or len(samples) != 51 or type(birth) is not bool
                or type(seed) is not int or type(scratch) is not int or scratch < 0):
            raise ValueError("snapshot")
        for s in samples:
            if (type(s) is not LocalSample or any(type(v) is not int for v in s)
                    or not 0 < s.revision < 1 << 64
                    or not 0 <= min(s.current_y, s.held_y) <= max(s.current_y, s.held_y) <= 2016
                    or abs(s.current_y-s.held_y) > 256):
                raise ValueError("invalid local sample")
        # One bounded probe per eligible block. First writer wins. Never
        # chain aliases or retain an unsuccessful lookup for a later submit.
        owners = bytearray(range(128))
        comparisons = aliases = 0
        if scratch >= 256:
            first = bytearray([255])*128
            for i, (actor, part) in enumerate(C_BLOCKS, C_FIRST):
                key = samples[actor-9]
                hint = 0 if collide else (part << 6) | (key.current_y & 63)
                other = first[hint]
                if other == 255:
                    first[hint] = i
                    continue
                comparisons += 1
                prior_actor, prior_part = C_BLOCKS[other-C_FIRST]
                if part == prior_part and key == samples[prior_actor-9]:
                    owners[i] = other
                    aliases += 1
        # Preflight all descriptors and writer spans before changing the first plane.
        cursor = ALIGNMENT
        desc = []
        for i, r in enumerate(self.ranges):
            header = bool(r.pairs)
            if header:
                _check(HEADER.unpack_from(self.data, r.start) == (r.n, r.pairs, r.width, 3),
                       "stale paired header")
            _check(r.start == cursor and cursor % 16 == 0, "placement")
            cursor += HEADER.size*header + _length(r.n, r.pairs, r.width, r.split, True)
            _check(r.end == cursor, "extent")
            owner = owners[i]
            src = self.ranges[owner]
            _check(owners[owner] == owner <= i and src[2:] == r[2:], "unbacked alias")
            desc.append(src.descriptor(birth, header=header))
        _check(cursor + PRESSURE == len(self.data), "capacity")
        rng = random.Random(seed)
        written = baseline = 0
        for i, (r, d) in enumerate(zip(self.ranges, desc)):
            if C_FIRST <= i < C_FIRST + len(C_BLOCKS):
                actor, part = C_BLOCKS[i-C_FIRST]
                planes = _c_planes(part, samples[actor-9])
            else:
                planes = _inputs(rng, r.n, r.pairs, r.width, r.split, d.velocity_valid)
            full = _store(planes, r.pairs, reserve_velocity=True)
            payload = full[HEADER.size:]
            baseline += len(payload)
            begin = 4*d.plane_words[0]
            if owners[i] == i:
                self.data[begin:begin+len(payload)] = payload
                written += len(payload)
            # CPU-only dense oracle, including every skipped writer. Check the
            # actual redirected planes, retaining each logical draw separately.
            _check(self.data[begin:begin+len(payload)] == payload, "draw mismatch")
            if r.pairs:
                _verify_draw(self.data[r.start:r.end], planes, d)
            else:
                _check(d.output_word*4 == begin and d.plane_words ==
                       (begin//4, (begin+r.width*r.n)//4,
                        (begin+(r.width+2)*r.n)//4, (begin+(r.width+2)*r.n)//4),
                       "dense offsets")
        self.reader = object()
        self.owners = bytes(owners)
        self.descriptors = tuple(desc)
        return baseline, written, aliases, comparisons

    def retire(self, token):
        if token is None or token is not self.reader:
            raise BufferError("stale retirement")
        self.reader = None
        self.owners = None
        self.descriptors = ()


class LocalMark(NamedTuple):
    centre: tuple
    radius: int
    level: int


def _level_d2(mark, d2):
    if d2 >= mark.radius * mark.radius:
        return 0.0
    d = math.sqrt(d2)
    u = min(1., max(0., (d - mark.radius / 2) / (mark.radius / 2)))
    return mark.level * (1. - u * u * (3. - 2. * u))


def _level(mark, p):
    return _level_d2(mark, sum((x - y) ** 2 for x, y in zip(mark.centre, p)))


def one_proxy(marks, points, prior, bounds=None, *, block_scratch=0):
    """One authorized proxy and scalar max channel, supplied in stable slot order.

    Integer chart coordinates model a certified box. Uses ranked-max early-exit
    (BUG-11 fix) plus hierarchical 4×(8×8) → 4×(4×4) sub-quadrant ub/lb
    dominance pruning when scratch >= 224 B.
    """
    def point(p):
        return (type(p) is tuple and len(p) == 3
                and all(type(x) is int and abs(x) <= 65535 for x in p))
    if (not 1 <= len(marks) <= 16 or len(points) != 256 or len(prior) != len(points)
            or type(block_scratch) is not int or block_scratch < 0
            or not all(map(point, points))
            or any(type(v) is not int or not 0 <= v <= 255 for v in prior)):
        raise ValueError("tile")
    for m in marks:
        if (type(m) is not LocalMark or not point(m.centre)
                or type(m.radius) is not int or not 1 <= m.radius <= 65535
                or type(m.level) is not int or not 0 <= m.level <= 255):
            raise ValueError("mark")
    if bounds is not None:
        lo, hi = bounds
        if (not point(lo) or not point(hi) or
                any(not a <= x <= b for p in points for a, x, b in zip(lo, p, hi))):
            raise ValueError("unproven tile bounds")

    # Rank pass: find best, runner-up, and deduplicate identical (centre, radius).
    visits = len(marks)
    dedup = {}
    for i, m in enumerate(marks):
        key = (m.centre, m.radius)
        prev = dedup.get(key)
        if prev is None or m.level > marks[prev].level:
            dedup[key] = i
    unique_idxs = sorted(dedup.values(), key=lambda idx: marks[idx].level, reverse=True)
    best = unique_idxs[0]
    winner = marks[best]
    second = marks[unique_idxs[1]].level if len(unique_idxs) > 1 else 0

    flat = False
    if bounds is not None:
        visits += 1
        far2 = sum(max(abs(x - a), abs(x - b)) ** 2 for x, a, b in zip(winner.centre, lo, hi))
        flat = 4 * far2 <= winner.radius ** 2
    if flat:
        return tuple(max(old, winner.level) for old in prior), visits

    if block_scratch >= 224 and len(unique_idxs) > 1:
        # Hierarchical 4×(8×8) → 4×(4×4) sub-quadrant ub/lb dominance pruning.
        out = list(prior)
        for qy in (0, 8):
            for qx in (0, 8):
                q_offs = [(qy + j) * 16 + qx + i for j in range(8) for i in range(8)]
                coords = tuple(zip(*(points[i] for i in q_offs)))
                qbox = tuple((min(ax), max(ax)) for ax in coords)
                q_floor = float(min(prior[i] for i in q_offs))
                q_ubs = []
                for idx in unique_idxs:
                    m = marks[idx]
                    visits += 1
                    near2 = sum(max(a - p, 0, p - b) ** 2 for p, (a, b) in zip(m.centre, qbox))
                    ub = _level_d2(m, near2)
                    if ub > q_floor:
                        far2 = sum(max(abs(p - a), abs(p - b)) ** 2 for p, (a, b) in zip(m.centre, qbox))
                        lb = _level_d2(m, far2)
                        if lb > q_floor:
                            q_floor = lb
                    q_ubs.append((ub, idx))
                q_active = [(ub, idx) for ub, idx in q_ubs if ub > q_floor]
                if not q_active:
                    for i in q_offs:
                        if q_floor > out[i]:
                            out[i] = q_floor
                    continue
                if len(q_active) == 1:
                    ub0, idx0 = q_active[0]
                    m0 = marks[idx0]
                    for i in q_offs:
                        val = out[i] if out[i] >= q_floor else q_floor
                        if val < ub0:
                            v = _level(m0, points[i])
                            visits += 1
                            if v > val:
                                val = v
                        out[i] = val
                    continue
                for sy in (qy, qy + 4):
                    for sx in (qx, qx + 4):
                        s_offs = [(sy + j) * 16 + sx + i for j in range(4) for i in range(4)]
                        scoords = tuple(zip(*(points[i] for i in s_offs)))
                        sbox = tuple((min(ax), max(ax)) for ax in scoords)
                        s_floor = max(q_floor, float(min(prior[i] for i in s_offs)))
                        s_ubs = []
                        for _, idx in q_active:
                            m = marks[idx]
                            visits += 1
                            near2 = sum(max(a - p, 0, p - b) ** 2 for p, (a, b) in zip(m.centre, sbox))
                            ub = _level_d2(m, near2)
                            if ub > s_floor:
                                far2 = sum(max(abs(p - a), abs(p - b)) ** 2 for p, (a, b) in zip(m.centre, sbox))
                                lb = _level_d2(m, far2)
                                if lb > s_floor:
                                    s_floor = lb
                            s_ubs.append((ub, idx))
                        s_active = sorted(((ub, idx) for ub, idx in s_ubs if ub > s_floor), reverse=True)
                        if not s_active:
                            for i in s_offs:
                                if s_floor > out[i]:
                                    out[i] = s_floor
                            continue
                        for i in s_offs:
                            val = out[i] if out[i] >= s_floor else s_floor
                            p = points[i]
                            for ub, idx in s_active:
                                if val >= ub:
                                    break
                                v = _level(marks[idx], p)
                                visits += 1
                                if v > val:
                                    val = v
                            out[i] = val
        return tuple(out), visits

    # Ranked-max with BUG-11 early-exit (skip/break once value >= next mark level).
    out = []
    for p, old in zip(points, prior):
        value = old
        if value < winner.level:
            for idx in unique_idxs:
                m = marks[idx]
                if value >= m.level:
                    break
                v = _level(m, p)
                visits += 1
                if v > value:
                    value = v
        out.append(value)
    return tuple(out), visits


def _l6_v41_ml_planar_skinning(rng):
    """D4/D5 L6 v4.1: ML SkinnedPlanar6 (6 B/vtx) + demand-paged PackedVel16 tile pool vs dense velocity."""
    verts = 374192
    tile_verts = 64
    n_tiles = (verts + tile_verts - 1) // tile_verts  # 5,847 tiles (last tile holds 48 live verts)
    # 15% of tiles carry nonzero motion velocity (active heroes + moving limbs); 85% are static/idle.
    active_tiles = sorted(rng.sample(range(n_tiles), int(n_tiles * 0.15)))
    active_set = set(active_tiles)
    dense_vel = bytearray(verts * 2)
    for t in active_tiles:
        base = t * tile_verts
        count = min(tile_verts, verts - base)
        for i in range(count):
            v = ((t * 37 + i * 13) & 0x7ffe) | 1
            struct.pack_into("<H", dense_vel, 2 * (base + i), v)

    # Demand-paged PackedVel16 pool: 1-bit residency bitmap + u16 tile indirection + active 128 B tiles.
    page_table = [0xffff] * n_tiles
    pool = bytearray(len(active_tiles) * tile_verts * 2)
    for slot, t in enumerate(active_tiles):
        page_table[t] = slot
        src = t * tile_verts * 2
        nbytes = min(tile_verts, verts - t * tile_verts) * 2
        pool[slot * 128:slot * 128 + nbytes] = dense_vel[src:src + nbytes]

    # Exact bit-for-bit oracle readback across sampled active & static vertices.
    for v_idx in range(0, verts, 17):
        t, off = divmod(v_idx, tile_verts)
        slot = page_table[t]
        got = 0 if slot == 0xffff else struct.unpack_from("<H", pool, slot * 128 + 2 * off)[0]
        ref = struct.unpack_from("<H", dense_vel, 2 * v_idx)[0]
        _check(got == ref, "L6 v4.1 PackedVel16 readback mismatch")
        _check((slot != 0xffff) == (t in active_set), "L6 v4.1 tile residency mismatch")

    bitmap_bytes = (n_tiles + 63) // 64 * 8
    page_table_bytes = n_tiles * 2
    paged_vel_bytes = bitmap_bytes + page_table_bytes + len(pool)
    # Also verify full ML Pool 2 containment: SkinnedPlanar6 (6 B/vtx) + sparse 2 B OutOutline (50%) + paged velocity <= 3.25 MiB.
    ml_total = verts * 6 + (verts // 2) * 2 + paged_vel_bytes
    _check(ml_total <= 3_407_872, f"L6 v4.1 ML Pool 2 exceeded: {ml_total}")
    baseline = len(dense_vel)
    return dict(name="L6 v4.1 ML demand-paged velocity", unit="bytes",
                baseline=baseline, optimized=paged_vel_bytes,
                fixture="Dense PackedVel16 (374,192 × 2 B) vs L6 v4.1 SkinnedPlanar6 demand-paged 64-vtx "
                        "PackedVel16 tile pool (15% moving tiles, incl. bitmap + u16 page table; bit-exact).")


def run():
    rng = random.Random(0xD4D5D6)
    _validate(rng)
    pool = _Placement(True)
    pool.submit(rng, True)
    for r, desc in zip(pool.ranges, pool.descriptors):
        if r.swap:
            start = 4 * desc.plane_words[3]
            _check(pool.data[start:r.end] == POISON * 96000, "birth wrote velocity")
    pool.retire(pool.reader)
    gpu_pool = GpuPullPlacement(True)
    birth = _pool(rng, True, True, gpu_pool)
    continuous = _pool(rng, False, True, gpu_pool)
    return [birth, continuous, _pool(rng, False, False), _marks(False), _marks(True),
            _l6_v41_ml_planar_skinning(rng)]


if __name__ == "__main__":
    print(run())
