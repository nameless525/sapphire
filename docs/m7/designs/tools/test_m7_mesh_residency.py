"""ML static quantized meshes with private, unrelated vertex and index streams.

The fixed actor-list G2 route already pulls six raw u32 words. Reconstruct
those words before its existing decoder in every pass. This is an alternative
to vertex pooling and requires one prewarmed common program per current key.
No credit for changed layouts, still-backed ranges, or fewer LODs or draws.
"""
import json
from pathlib import Path
import struct
import sys
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from . import test_m7_vertex_pool as vertex
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_vertex_pool as vertex

N, SLOTS, PAGE = vertex.VERTICES, vertex.SLOTS, vertex.PAGE
OLD = 3 * vertex.IMAGE
DIRECTORY = 2 * PAGE  # Three generations x 80 slots x 128 bytes.
WORK = 4 * PAGE       # One extra serial packer. No borrowing the index verifier.
HEADER = struct.Struct("<4I3Q3I12x")  # revision, slot, flags, n, epochs, three constants
WORD, PAIR = struct.Struct("<I"), struct.Struct("<II")
REVISION = 1


def layout(outline, color, normal=False, n_verts=N):
    """Return dense stride in words, tail bits per vertex and backed bytes."""
    if any(type(x) is not bool for x in (outline, color, normal)):
        raise ValueError("expected exact constant-channel proofs")
    if type(n_verts) is not int or n_verts <= 0:
        raise ValueError("expected positive vertex count")
    stride = 2 + int(not normal) + int(not outline) + int(not color)
    bits = 16 if color else 11
    # Reserve whole 32-bit words for the bitstream tail so non-multiple-of-32
    # vertex counts flush cleanly and WORD.unpack_from never reads past size.
    tail_bytes = ((bits * n_verts + 31) // 32) * 4
    payload = HEADER.size + 4 * stride * n_verts + tail_bytes
    return stride, bits, (payload + PAGE - 1) // PAGE * PAGE


def peak_delta(*, outline=False, color=False, normal=False, retired=0):
    """Relative to 80 original private slots. Each old slot keeps three planes.

    Apply once alongside unchanged source pins, staging and all index costs.
    Never add this to a vertex pooling credit. Retire a whole old slab as
    one bank of 80 until every reader and device receipt has arrived.
    """
    if type(retired) is not int or not 0 <= retired <= 2 * SLOTS:
        raise ValueError("invalid retirement count")
    return DIRECTORY + WORK + SLOTS * (layout(outline, color, normal)[2] - OLD) + retired * OLD


def _header(slot, epoch, generation, mode, outline, color, normal, n_verts=N):
    if (type(slot) is not int or not 0 <= slot < SLOTS or not vertex.valid_id(epoch)
            or not vertex.valid_id(generation) or not 0 <= mode < 8
            or type(n_verts) is not int or n_verts <= 0):
        raise ValueError("invalid draw")
    return HEADER.pack(REVISION, slot, mode, n_verts, epoch, generation, 7, outline, color, normal)


def encode(row, slot, *, outline=False, color=False, normal=False, n_verts=N):
    """Write the unpublished GPU image. The original draw and indices are untouched.

    Keep the fixed words and a trailing bitstream. A native uploader flushes
    two sequential output lanes into its separate, paid staging ring. This
    oracle writes their final ranges directly. No GPU readback or second pass
    over converted bytes is needed.
    """
    if n_verts == N:
        vertex.checked(row)
    elif len(row.streams) != 3 or any(len(image.data) != 8 * n_verts for image in row.streams):
        raise ValueError("invalid stream length")
    if not all(row.relocatable) or any(image.revision != 7 for image in row.streams):
        raise ValueError("unsupported reader")
    stride, width, size = layout(outline, color, normal, n_verts=n_verts)
    position, shading, surface = (image.data for image in row.streams)
    constant_oct = WORD.unpack_from(shading, 4)[0] if outline else 0
    constant_color = WORD.unpack_from(surface, 4)[0] if color else 0
    constant_primary = WORD.unpack_from(shading)[0] if normal else 0
    mode = int(outline) | (int(color) << 1) | (int(normal) << 2)
    image = bytearray(size)
    image[:HEADER.size] = _header(slot, row.streams[0].device_epoch, row.generation,
                                  mode, constant_oct, constant_color, constant_primary,
                                  n_verts=n_verts)
    tail = HEADER.size + n_verts * stride * 4
    carry = count = 0
    for i in range(n_verts):
        xy, z = PAIR.unpack_from(position, i*8)
        primary, tangent = PAIR.unpack_from(shading, i*8)
        uv, rgba = PAIR.unpack_from(surface, i*8)
        if z >> 16 or rgba >> 27:
            raise ValueError("reserved bits non-zero")
        if ((outline and tangent != constant_oct) or (color and rgba != constant_color)
                or (normal and primary != constant_primary)):
            raise ValueError("constant proof failed")
        first = HEADER.size + i * stride * 4
        PAIR.pack_into(image, first, xy, uv)
        if not normal:
            WORD.pack_into(image, first+8, primary)
        if not outline:
            WORD.pack_into(image, first+8+4*int(not normal), tangent)
        if not color:
            WORD.pack_into(image, first+4*(stride-1), z | ((rgba & 65535) << 16))
        # Position's high 16 bits and color's high five were validated zero.
        value = z if color else rgba >> 16
        carry |= value << count
        count += width
        if count >= 32:
            WORD.pack_into(image, tail, carry & 0xffffffff)
            carry >>= 32
            count -= 32
            tail += 4
    if count:
        # Flush final partial bitstream word for N % 32 != 0 (RT-12 / MG-14);
        # remaining unused high bits and trailing padding stay strictly zero.
        WORD.pack_into(image, tail, carry & 0xffffffff)
        tail += 4
    return bytes(image)


def bind(image, slot, *, epoch, generation, base=0, first_instance=0, n_verts=N):
    """Read one range of an authenticated immutable G2 allocation."""
    if (type(image) is not bytes or len(image) < HEADER.size or
            type(base) is not int or base or type(first_instance) is not int or first_instance):
        raise ValueError("invalid binding")
    _, _, mode, hdr_n, _, _, _, oct_word, rgba, primary = HEADER.unpack_from(image)
    if (hdr_n != n_verts
            or image[:HEADER.size] != _header(slot, epoch, generation, mode,
                                              oct_word, rgba, primary, n_verts=n_verts)):
        raise ValueError("stale binding")
    outline, color, normal = bool(mode & 1), bool(mode & 2), bool(mode & 4)
    stride, width, size = layout(outline, color, normal, n_verts=n_verts)
    if (len(image) != size or size > vertex.STORAGE_LIMIT or rgba >> 27
            or (not outline and oct_word) or (not color and rgba) or (not normal and primary)):
        raise ValueError("invalid extent or constant")
    tail = HEADER.size + n_verts * stride * 4
    tail_words = (width * n_verts + 31) // 32
    tail_end = tail + 4 * tail_words
    rem_bits = (width * n_verts) % 32
    if rem_bits and (WORD.unpack_from(image, tail_end - 4)[0] >> rem_bits):
        raise ValueError("nonzero trailing padding bits")
    if any(image[tail_end:]):
        raise ValueError("nonzero trailing padding")

    def fetch(i, prefix):
        if type(i) is not int or type(prefix) is not int or not 0 <= i < prefix <= n_verts:
            raise ValueError("index outside LOD")
        start = HEADER.size + i * stride * 4
        xy, uv = PAIR.unpack_from(image, start)
        direction = primary if normal else WORD.unpack_from(image, start+8)[0]
        tangent = oct_word if outline else WORD.unpack_from(image, start+8+4*int(not normal))[0]
        word, shift = divmod(i * width, 32)
        low = WORD.unpack_from(image, tail+4*word)[0] >> shift
        if shift + width > 32:
            # Neither a speculative extra load nor a shift by 32 on the last word.
            low |= (WORD.unpack_from(image, tail+4*(word+1))[0] << (32-shift)) & 0xffffffff
        value = low & ((1 << width) - 1)
        if color:
            z, packed = value, rgba
        else:
            zrg = WORD.unpack_from(image, start + 4*(stride-1))[0]
            z, packed = zrg & 65535, (zrg >> 16) | (value << 16)
        return (xy, z), (direction, tangent), (uv, packed)
    return fetch


def sample(outline, color, normal=False, n_verts=N):
    """One nongrid vertex stream. Vary all free bits, including rare high flags."""
    buffers = [bytearray(8 * n_verts) for _ in range(3)]
    for i in range(n_verts):
        xy = (i * 2654435761) & 0xffffffff
        primary = 0x8123abcd if normal else ((i * 65537) ^ 0x8123abcd) & 0xffffffff
        tangent = 0x0123fdee if outline else (xy ^ primary)
        uv = ((i * 1597334677) + 103) & 0xffffffff
        rgba = 0x07ffffff if color else (uv & 0x07ffffff)
        PAIR.pack_into(buffers[0], i*8, xy, (i * 255) & 65535)
        PAIR.pack_into(buffers[1], i*8, primary, tangent)
        PAIR.pack_into(buffers[2], i*8, uv, rgba)
    images = tuple(vertex.Image(i+1, vertex.FORMATS[i], 3, 7, bytes(data))
                   for i, data in enumerate(buffers))
    return vertex.Draw(images, vertex.DRAW.pack(10, 12, *range(10)), 11)


class LegacyMeshResidency(unittest.TestCase):
    def test_pull_matches_fixed_route_at_every_vertex(self):
        programs = vertex.fixed.programs(compact=True)
        for mode in range(8):
            options = dict(outline=bool(mode & 1), color=bool(mode & 2), normal=bool(mode & 4))
            row = sample(**options)
            original = b"".join(x.data for x in row.streams)
            packed = encode(row, 79, **options)
            fetch = bind(packed, 79, epoch=3, generation=11)
            for i in range(N):
                self.assertEqual(fetch(i, N), vertex.fixed.legacy_vertex(original, i, N))
            for lod in range(3):
                for width in (2, 4):
                    _, count, prefix = vertex.fixed.route_list(programs, 79, lod, width)
                    self.assertEqual(count, 6 * prefix)
                    for i in (0, prefix // 2, prefix - 1):
                        self.assertEqual(fetch(i, prefix), vertex.fixed.legacy_vertex(original, i, prefix))
                    with self.assertRaises(ValueError):
                        fetch(prefix, prefix)

    def test_independent_grid_draws(self):
        count = 0
        for slot, row in enumerate(vertex.grid()):
            count += 1
            vertex.checked(row)
            shaded = row.streams[1].data
            self.assertEqual(shaded, shaded[:8] * N)
            if slot in (0, SLOTS//2, SLOTS-1):
                original = b"".join(x.data for x in row.streams)
                packed = encode(row, slot, outline=True, normal=True)
                fetch = bind(packed, slot, epoch=1, generation=11)
                for i in range(N):
                    self.assertEqual(fetch(i, N), vertex.fixed.legacy_vertex(original, i, N))
        self.assertEqual(count, SLOTS)

    def test_constants_reserved_bits_and_retirements(self):
        options = dict(outline=True, color=True, normal=True)
        row = sample(**options)
        image = encode(row, 0, **options)
        for role, offset, bit, reason in ((0, -1, 1, "reserved"), (2, -1, 128, "reserved"),
                                          (1, -1, 1, "constant"), (2, -1, 1, "constant"),
                                          (1, -5, 1, "constant")):
            streams = list(row.streams)
            data = bytearray(streams[role].data)
            data[offset] ^= bit
            streams[role] = streams[role]._replace(data=bytes(data))
            with self.assertRaisesRegex(ValueError, reason):
                encode(row._replace(streams=tuple(streams)), 0, **options)
        for key, value in (("epoch", 4), ("generation", 12), ("base", 1), ("first_instance", 1)):
            with self.assertRaises(ValueError):
                bind(image, 0, **{"epoch": 3, "generation": 11, key: value})
        for bad in (image[:-1], image + bytes(PAGE), bytearray(image),
                    image[:8] + WORD.pack(8) + image[12:]):
            with self.assertRaises(ValueError):
                bind(bad, 0, epoch=3, generation=11)
        with self.assertRaises(ValueError):
            bind(image, 1, epoch=3, generation=11)
        stale = row.streams[0]._replace(revision=6)
        for bad in (row._replace(streams=(stale,) + row.streams[1:]),
                    row._replace(relocatable=(True, False, True))):
            with self.assertRaisesRegex(ValueError, "unsupported reader"):
                encode(bad, 0, **options)

    def test_physical_pages_and_old_bank_overlap(self):
        self.assertGreaterEqual(DIRECTORY, 3 * SLOTS * 128)
        self.assertEqual(HEADER.size, 64)
        for outline, color, bits, pages, net in ((False, False, 171, 43, 6455296),
                                                (True, False, 139, 35, 16941056),
                                                (False, True, 144, 37, 14319616),
                                                (True, True, 112, 29, 24805376)):
            stride, width, size = layout(outline, color)
            self.assertEqual((32 * stride + width, size), (bits, pages * PAGE))
            options = dict(outline=outline, color=color)
            self.assertEqual(peak_delta(**options), -net)
            self.assertEqual(peak_delta(**options, retired=80), SLOTS * size + DIRECTORY + WORK)
        self.assertEqual(layout(True, False, True), (3, 11, 27 * PAGE))
        self.assertEqual(peak_delta(outline=True, normal=True), -27_426_816)
        for options in (dict(color=1), dict(outline=0), dict(normal=1),
                        dict(retired=True), dict(retired=161)):
            self.assertRaises(ValueError, peak_delta, **options)

    def test_non_multiple_of_32_tail_flush_and_zero_padding(self):
        # RT-12 / MG-14: encode() must flush partial bitstream words when N % 32 != 0,
        # and bind() must reject nonzero trailing padding bytes or high tail bits.
        for n_verts in (1, 3, 7, 17, 31, 33, 63):
            for color in (False, True):
                options = dict(outline=False, color=color, normal=False)
                row = sample(**options, n_verts=n_verts)
                packed = encode(row, 5, **options, n_verts=n_verts)
                fetch = bind(packed, 5, epoch=3, generation=11, n_verts=n_verts)
                pos, shd, srf = (img.data for img in row.streams)
                for i in range(n_verts):
                    expected = (PAIR.unpack_from(pos, i * 8),
                                PAIR.unpack_from(shd, i * 8),
                                PAIR.unpack_from(srf, i * 8))
                    self.assertEqual(fetch(i, n_verts), expected)
                # Dirty trailing padding byte must fail closed in bind().
                corrupted = bytearray(packed)
                corrupted[-1] = 0x01
                with self.assertRaisesRegex(ValueError, "nonzero trailing padding"):
                    bind(bytes(corrupted), 5, epoch=3, generation=11, n_verts=n_verts)
                # Dirty unused high bit inside the final partial bitstream word must fail closed.
                stride, width, _ = layout(**options, n_verts=n_verts)
                rem_bits = (width * n_verts) % 32
                if rem_bits:
                    tail_end = HEADER.size + n_verts * stride * 4 + ((width * n_verts + 31) // 32) * 4
                    bad_bits = bytearray(packed)
                    last_word = WORD.unpack_from(bad_bits, tail_end - 4)[0]
                    WORD.pack_into(bad_bits, tail_end - 4, last_word | (1 << rem_bits))
                    with self.assertRaisesRegex(ValueError, "nonzero trailing padding bits"):
                        bind(bytes(bad_bits), 5, epoch=3, generation=11, n_verts=n_verts)
        # Also verify nonzero trailing padding rejection on full N-vertex image.
        full_row = sample(True, True, True)
        full_img = encode(full_row, 0, outline=True, color=True, normal=True)
        dirty_full = full_img[:-1] + b"\xff"
        with self.assertRaisesRegex(ValueError, "nonzero trailing padding"):
            bind(dirty_full, 0, epoch=3, generation=11)


GLB = struct.Struct("<4s4I")  # magic, version, length, then the JSON chunk's size and kind
COMPONENTS = {5120: 1, 5121: 1, 5122: 2, 5123: 2, 5125: 4, 5126: 4}


def read_glb(path):
    """Return the JSON document and the BIN size. Refuse any chunk outside the file."""
    with path.open("rb") as stream:
        head = stream.read(GLB.size)
        if len(head) != GLB.size:
            raise ValueError("truncated GLB")
        magic, version, length, size, kind = GLB.unpack(head)
        if (magic != b"glTF" or version != 2 or length != path.stat().st_size
                or size > min(length-20, 16*1024*1024) or kind != 0x4e4f534a):
            raise ValueError("unsupported GLB")
        text = stream.read(size)
        rest, chunk = length - 20 - size, stream.read(8)
    if len(text) != size:
        raise ValueError("truncated GLB")
    binary = 0
    if rest:
        if len(chunk) != 8:
            raise ValueError("truncated BIN chunk")
        binary, kind = PAIR.unpack(chunk)
        if kind != 0x004e4942 or binary != rest - 8:
            raise ValueError("unsupported BIN chunk")
    try:
        return json.loads(text), binary
    except RecursionError:
        raise ValueError("nested GLB JSON") from None


def elements(data, binary, index, kind, width, components):
    """Count of one dense accessor whose bytes lie in its view and in the BIN chunk."""
    def pick(rows, i):
        if type(rows) is not list or type(i) is not int or not 0 <= i < len(rows):
            raise ValueError("GLB index")
        return rows[i]

    def size(row, name, default=None):
        n = row.get(name, default)
        if type(n) is not int or not 0 <= n < 1 << 32:
            raise ValueError("GLB extent")
        return n

    accessor = pick(data["accessors"], index)
    if accessor["type"] != kind or accessor["componentType"] not in components or "sparse" in accessor:
        raise ValueError("unsupported GLB accessor")
    view = pick(data["bufferViews"], accessor["bufferView"])
    buffer = pick(data["buffers"], view["buffer"])
    if view["buffer"] != 0 or "uri" in buffer or size(buffer, "byteLength") > binary:
        raise ValueError("GLB buffer")
    element = width * COMPONENTS[accessor["componentType"]]
    count, stride = size(accessor, "count"), size(view, "byteStride", element)
    extent = size(view, "byteLength")
    if (not count or stride < element
            or size(accessor, "byteOffset", 0) + stride * (count-1) + element > extent
            or size(view, "byteOffset", 0) + extent > buffer["byteLength"]):
        raise ValueError("GLB accessor extent")
    return count


class SourceCensus(unittest.TestCase):
    def test_glb_indices_counts_and_chunks_are_checked(self):
        def document():
            return dict(
                meshes=[dict(primitives=[dict(attributes=dict(POSITION=0, NORMAL=0), indices=1)])],
                accessors=[dict(bufferView=0, componentType=5126, type="VEC3", count=3),
                           dict(bufferView=1, componentType=5123, type="SCALAR", count=6)],
                bufferViews=[dict(buffer=0, byteLength=36), dict(buffer=0, byteOffset=36, byteLength=12)],
                buffers=[dict(byteLength=48)])

        def glb(text, binary=bytes(48), kind=0x004e4942):
            text += b" " * (-len(text) % 4)
            chunk = PAIR.pack(len(binary), kind) + binary if binary is not None else b""
            return GLB.pack(b"glTF", 2, 20 + len(text) + len(chunk), len(text), 0x4e4f534a) + text + chunk

        with TemporaryDirectory() as folder:
            path = Path(folder) / "content" / "a.glb"
            path.parent.mkdir()

            def sample(raw):
                path.write_bytes(raw)
                return source_sample(Path(folder))

            good = glb(json.dumps(document()).encode())
            self.assertEqual(sample(good), (1, 1, 3, 6))
            for size in range(20):
                self.assertRaises(ValueError, sample, good[:size])
            for size in (20, len(good) - 49, len(good) - 1):  # file length and header length agree
                cut = bytearray(good[:size])
                WORD.pack_into(cut, 8, size)
                self.assertRaises(ValueError, sample, bytes(cut))
            for text in (b"", b"{}", b"[]", b"0", b"[" * 200_000, b'{"meshes":0}', b'{"meshes":[0]}',
                         b'{"meshes":[{"primitives":[{"indices":0}]}]}'):
                self.assertRaises(ValueError, sample, glb(text))
            text = json.dumps(document()).encode()
            for raw in (glb(text, None), glb(text, bytes(44)), glb(text, kind=0x4e4f534a)):
                self.assertRaises(ValueError, sample, raw)

            def refused(*route):
                *keys, value = route
                changed = target = document()
                for key in keys[:-1]:
                    target = target[key]
                target[keys[-1]] = value
                with self.subTest(route):
                    self.assertRaises(ValueError, sample, glb(json.dumps(changed).encode()))

            part = "meshes", 0, "primitives", 0
            for bad in (-1, 2, 9, True, 1.0, None, "0"):
                refused(*part, "attributes", "POSITION", bad)
                refused(*part, "attributes", "NORMAL", bad)
                refused(*part, "indices", bad)
                refused("accessors", 0, "bufferView", bad)
            for bad in (0, -1, 4, 2**60, 3.0, True, None):
                refused("accessors", 0, "count", bad)
            for bad in (0, 7, 2**60):
                refused("accessors", 1, "count", bad)
            for name, bad in (("byteOffset", 1), ("byteOffset", -1), ("componentType", 5125),
                              ("componentType", []), ("type", "SCALAR"), ("sparse", {})):
                refused("accessors", 0, name, bad)
            for name, bad in (("buffer", 1), ("buffer", -1), ("byteOffset", 13), ("byteOffset", -1),
                              ("byteLength", 35), ("byteLength", 49), ("byteStride", 8), ("byteStride", 16)):
                refused("bufferViews", 0, name, bad)
            for name, bad in (("byteLength", 47), ("byteLength", 49), ("uri", "x.bin")):
                refused("buffers", 0, name, bad)
            short = document()
            short["accessors"].append(dict(short["accessors"][0], count=1))
            short["meshes"][0]["primitives"][0]["attributes"]["NORMAL"] = 2
            self.assertRaisesRegex(ValueError, "normal count", sample, glb(json.dumps(short).encode()))


def source_sample(root):
    """Optional M6 GLB metadata census. No inference about final cooked bytes."""
    counts = [0, 0, 0, 0]
    for path in sorted((root / "content").rglob("*.glb")):
        data, binary = read_glb(path)
        try:
            parts = [part for mesh in data["meshes"] for part in mesh["primitives"]]
            if not parts or any(p.get("mode", 4) != 4 or "targets" in p or "indices" not in p
                                or "NORMAL" not in p["attributes"]
                                or set(p["attributes"]) & {"JOINTS_0", "COLOR_0", "_MATERIAL_ID"}
                                for p in parts):
                continue
            positions = 0
            for p in parts:
                count, normals = (elements(data, binary, p["attributes"][name], "VEC3", 3, (5126,))
                                  for name in ("POSITION", "NORMAL"))
                if normals != count:
                    raise ValueError("GLB normal count")
                positions += count
            indices = sum(elements(data, binary, p["indices"], "SCALAR", 1, (5121, 5123, 5125))
                          for p in parts)
        except (AttributeError, KeyError, TypeError) as exc:
            raise ValueError("GLB document") from exc
        for i, n in enumerate((1, len(parts), positions, indices)):
            counts[i] += n
    if not counts[0]:
        raise ValueError("no matching M6 GLBs")
    return tuple(counts)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--source":
        print("candidate GLBs, primitives, positions, indices", source_sample(Path(sys.argv[2])))
    else:
        unittest.main()
