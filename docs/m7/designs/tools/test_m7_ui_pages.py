"""D19 byte and ordering fixtures. Shader reflection and timing need device runs."""
import csv
from pathlib import Path
import struct
import unittest


(PATH,) = (Path(__file__).resolve().parents[1] / "subsystems").glob("*/m7-d19-*")
DOC = PATH.read_text(encoding="utf-8")
MASK = 12 * 24
B_SIZE = 512 * 256
C2_SIZE = 256 * 256
SLOTS = (B_SIZE + C2_SIZE) // MASK


def aligned(size, alignment):
    return (size + alignment - 1) // alignment * alignment


def mask(number):
    # Distinct 24² masks, varying by both row and column.
    return b"".join(struct.pack("<HH", number, y) + bytes(range(y, y + 8))
                    for y in range(24))


def rows(atlas, x, y, width, height):
    return b"".join(atlas[start:start + width]
                    for start in range(y * 1024 + x, (y + height) * 1024 + x, 1024))


def copy(atlas, x, y, width, payload):
    if (type(atlas) is not bytearray or len(atlas) != 1024 * 512
            or type(payload) not in (bytes, bytearray)
            or any(type(i) is not int for i in (x, y, width))
            or min(x, y) < 0 or width <= 0 or not payload):
        raise ValueError("invalid page, origin or extent")
    height, spare = divmod(len(payload), width)
    if spare or x + width > 1024 or y + height > 512:
        raise ValueError("invalid rectangle")
    pitch = aligned(width, 256)
    staging = b"".join(payload[i:i + width].ljust(pitch, b"\xfe")
                       for i in range(0, len(payload), width))
    for row in range(height):
        start = (y + row) * 1024 + x
        atlas[start:start + width] = staging[row * pitch:row * pitch + width]
    return len(staging)


def refill(atlas, payload, limit, pass_open=False):
    """Check the entire prefix before writing even the first rectangle."""
    if (pass_open or type(payload) not in (bytes, bytearray) or type(limit) is not int
            or len(payload) % MASK or limit % MASK
            or not B_SIZE < len(payload) <= limit <= SLOTS * MASK):
        raise ValueError("refill crosses a live range or open pass")
    full, tail = divmod(len(payload) - B_SIZE, 256)
    end = B_SIZE + full * 256
    sizes = [copy(atlas, 512, 0, 512, payload[:B_SIZE])]
    if full:
        sizes.append(copy(atlas, 768, 256, 256, payload[B_SIZE:end]))
    if tail:
        sizes.append(copy(atlas, 768, 256 + full, tail, payload[end:]))
    return sizes


def fold(pins):
    if not 0 < len(pins) <= 20 * MASK or len(pins) % MASK:
        raise ValueError("expected 1 to 20 complete pins")
    return b"".join(pins[start + row:start + row + 24]
                    for row in range(0, MASK, 24)
                    for start in range(0, len(pins), MASK))


def cold(atlas, page, book, pins, merge, live=False, pass_open=False):
    """Only a fully owned initial B/C prefix permits the two joined copies."""
    # A wider typed view can report the expected element count but span
    # more bytes. Reject it before even the independent A strip is copied.
    if (live or pass_open or any(type(b) not in (bytes, bytearray) for b in (page, book, pins))
            or len(page) != SLOTS * MASK or len(book) != 256**2):
        raise ValueError("wrong owner, pass or extent")
    sizes = []
    if pins:
        sizes.append(copy(atlas, 0, 500, len(pins) // MASK * 24, fold(pins)))
    if not merge:
        sizes.append(copy(atlas, 512, 256, 256, book))
        return sizes + refill(atlas, page, SLOTS * MASK)
    rows = b"".join(book[i:i + 256] + page[B_SIZE + i:B_SIZE + i + 256]
                    for i in range(0, 256**2, 256))
    sizes.append(copy(atlas, 512, 0, 512, page[:B_SIZE] + rows[:-320]))
    sizes.append(copy(atlas, 512, 511, 320, rows[-320:]))
    return sizes


class UiPages(unittest.TestCase):
    def test_instance_and_uniform_offsets(self):
        # Decode the second record as six little-endian words from a packed host stream.
        quad = struct.Struct("<hhHH4BIII")
        selector = 6 | (63 << 3) | (127 << 9) | (255 << 16) | (129 << 24)
        stream = bytes(quad.size) + quad.pack(-32768, 32767, 2, 65535, 1, 2, 3, 4,
                                             0x12345678, 0x89abcdef, selector)
        self.assertEqual(quad.size, aligned(6 * 4, 4))
        self.assertEqual(struct.unpack_from("<6I", stream, 24),
                         (0x7fff8000, 0xffff0002, 0x04030201,
                          0x12345678, 0x89abcdef, 0x81fffffe))
        self.assertEqual(aligned(16 + 8, 16), 32)  # vec4u + vec2u
        offsets = [0]
        for count, size in ((1, 64), (64, 32), (128, 32), (256, 16)):
            offsets.append(offsets[-1] + count * size)
        self.assertEqual(offsets, [0, 64, 2112, 6208, 10304])
        self.assertIn("/".join(map(str, offsets[:-1])), DOC)
        stride = aligned(offsets[-1], 256)
        self.assertEqual(stride, 10496)
        for value in (offsets[-1], stride, 3 * stride):
            self.assertIn(f"`{value:,} B`", DOC)

    def test_pitched_cold_upload_and_ordered_refills(self):
        atlas = bytearray(b"\xcd" * (1024 * 512))
        book = bytes(range(256)) * 256
        pins = b"".join(mask(i) for i in range(2000, 2035))
        sizes = [copy(atlas, 500, 0, 12, pins[15 * MASK:]),
                 copy(atlas, 512, 256, 256, book)]
        self.assertEqual(sizes, [122880, 65536])
        count = SLOTS - 15
        end = SLOTS * MASK
        self.assertEqual((count, end), (667, 196416))
        glyphs = b"".join(mask(i) for i in range(2000))
        written = len(book) + 20 * MASK
        for run, start in enumerate(range(0, 2000, count), 1):
            active = glyphs[start * MASK:(start + count) * MASK]
            payload = active + (pins[:15 * MASK] if run == 1 else b"")
            limit = end if run == 1 else count * MASK
            batch = refill(atlas, payload, limit)
            sizes.extend(batch)
            written += len(payload)
            full, tail = divmod(len(payload) - B_SIZE, 256)
            self.assertIn(f"| {run} | {len(active) // MASK} | {full} + {tail} | "
                          f"{len(payload):,} | {sum(batch):,} |", DOC)
            # Reconstruct the logical page before the next run may replace it.
            page = rows(atlas, 512, 0, 512, 256) + rows(atlas, 768, 256, 256, 256)
            self.assertEqual(page[:len(active)], active)
            self.assertEqual(page[count * MASK:end], pins[:15 * MASK])
            self.assertEqual(page[end:], b"\xcd" * 192)
            self.assertEqual(rows(atlas, 500, 0, 12, 480), pins[15 * MASK:])
            self.assertEqual(rows(atlas, 0, 0, 500, 512), b"\xcd" * (500 * 512))
            self.assertEqual(rows(atlas, 512, 256, 256, 256), book)
        self.assertEqual((len(sizes), written, sum(sizes)), (11, 651616, 769280))
        individual = 2000 * 24 * aligned(12, 256)
        self.assertGreater(individual, 6 * 1024**2)
        for value in (sum(sizes[2:]), written, sum(sizes), individual):
            self.assertIn(f"`{value:,} B`", DOC)

    def test_refuse_open_pass_and_rounded_destination_before_mutation(self):
        atlas = bytearray(b"\xcd" * (1024 * 512))
        original = bytes(atlas)
        limit = (SLOTS - 15) * MASK
        padded = aligned(limit, 256)
        self.assertEqual(padded - limit, 160)
        for length, pass_open in ((limit, True), (limit - 1, False),
                                  (limit + 1, False), (padded, False)):
            with self.assertRaises(ValueError):
                refill(atlas, bytes(length), limit, pass_open)
            self.assertEqual(atlas, original)

    def test_folded_pins_and_warm_refills(self):
        # The bottom-right separator at (499,499) is inside the SDF reserve.
        empty = bytearray(b"\xcd" * (1024 * 512))
        book = bytes((x + 11 * y) % 256 for y in range(256) for x in range(256))
        pins = b"".join(mask(i) for i in range(2000, 2035))
        stream = b"".join(mask(i) for i in range(2000))
        limit = 667 * MASK
        page = stream[:limit] + pins[:15 * MASK]
        direct = pins[15 * MASK:]
        folded, merged = empty.copy(), empty.copy()
        separate = cold(folded, page, book, direct, False)
        joined = cold(merged, page, book, direct, True)
        self.assertEqual(separate, [6144, 65536, 131072, 65280, 256])
        self.assertEqual(joined, [6144, 261632, 512])
        self.assertEqual(folded, merged)
        self.assertEqual(rows(merged, 0, 0, 512, 500), b"\xcd" * (512 * 500))
        self.assertEqual(rows(merged, 480, 500, 32, 12), b"\xcd" * (32 * 12))
        self.assertEqual(rows(merged, 512, 256, 256, 256), book)
        for n in range(20):
            self.assertEqual(rows(merged, n * 24, 500, 24, 12), mask(2015 + n))

        # Begin with resident C1, A and C2 pins but no valid streamed masks.
        warm = merged.copy()
        refill(warm, b"\xcd" * limit, limit)
        batches = []
        for run, start in enumerate(range(0, len(stream), limit)):
            active = stream[start:start + limit]
            batches.append(refill(warm, active, limit))
            if run:
                refill(merged, active, limit)
            self.assertEqual(merged, warm)
            decoded = rows(warm, 512, 0, 512, 256) + rows(warm, 768, 256, 256, 256)
            self.assertEqual(decoded[:len(active)], active)
            self.assertEqual(decoded[limit:], pins[:15 * MASK] + b"\xcd" * 192)
            self.assertEqual(rows(warm, 0, 0, 512, 512), rows(folded, 0, 0, 512, 512))
            self.assertEqual(rows(warm, 512, 256, 256, 256), book)
        self.assertEqual(decoded[666 * MASK:limit], mask(1333))
        rest = batches[1] + batches[2]
        for sizes, count, total in ((separate + rest, 11, 652544), (joined + rest, 9, 652544),
                                    (batches[0] + rest, 9, 576512)):
            self.assertEqual((len(sizes), sum(sizes)), (count, total))
            self.assertIn(f"`{total:,} B`", DOC)

    def test_cold_batch_preflight_and_partial_strip(self):
        atlas = bytearray(b"\xcd" * (1024 * 512))
        original = bytes(atlas)
        page = bytes(SLOTS * MASK)
        book = bytes(256**2)
        pin = mask(2015)
        for args in ((page, book, pin, True, True), (page, book, pin, True, False, True),
                     (memoryview(page * 2).cast("H"), book, pin, False),
                     (page, memoryview(book * 2).cast("H"), pin, True),
                     (page, book, memoryview(pin * 2).cast("H"), False),
                     (page[:-1], book, pin, True), (page + b"!", book, pin, True),
                     (page, book[:-1], pin, True), (page, book + b"!", pin, True),
                     (page, book, pin[:-1], True), (page, book, pin * 21, True)):
            with self.assertRaises(ValueError):
                cold(atlas, *args)
            self.assertEqual(atlas, original)
        for x, y, w, payload in ((0, 512, 24, pin), (0, -1, 24, pin), (0, 0, 0, pin),
                                 (1001, 0, 24, pin), (0, 501, 24, pin), (0, 0, 24, b"")):
            with self.assertRaises(ValueError):
                copy(atlas, x, y, w, payload)
            self.assertEqual(atlas, original)
        for count in range(21):
            # With 15–35 pins, only initialize occupied, newly leased columns.
            atlas[:] = original
            direct = b"".join(mask(2015 + n) for n in range(count))
            sizes = cold(atlas, page, book, direct, True)
            if count:
                self.assertEqual(sizes[0], 12 * aligned(24 * count, 256))
                self.assertEqual(rows(atlas, (count - 1) * 24, 500, 24, 12), mask(2014 + count))
            else:
                self.assertEqual(len(sizes), 2)
            width = 512 - count * 24
            self.assertEqual(rows(atlas, count * 24, 500, width, 12), b"\xcd" * (width * 12))

    def test_last_copy_boundaries(self):
        for count in (456, 464, 666, 667, 682):
            atlas = bytearray(b"\xcd" * (1024 * 512))
            payload = bytes(count * MASK)
            sizes = refill(atlas, payload, SLOTS * MASK)
            self.assertEqual(sum(sizes), aligned(len(payload), 256))
            self.assertEqual(len(sizes), 2 if count in (456, 464) else 3)
            actual = rows(atlas, 512, 0, 512, 256) + rows(atlas, 768, 256, 256, 256)
            self.assertEqual(actual, payload.ljust(B_SIZE + C2_SIZE, b"\xcd"))

    def test_draw_limit_counts_clip_splits(self):
        def pages(clip_ids):
            # One distinct, uncached mask per quad. No palette or binding splits.
            counts, clips = [0], set()
            for clip in clip_ids:
                if counts[-1] == 667 or (clip not in clips and len(clips) == 64):
                    counts.append(0)
                    clips.clear()
                counts[-1] += 1
                clips.add(clip)
            return counts

        self.assertEqual(pages([n % 64 for n in range(2000)]), [667, 667, 666])
        self.assertEqual(pages(list(range(65)) + [64] * 1935), [64, 667, 667, 602])
        self.assertLess(64 + 2 * 667, 2000)
        # A 65th distinct clip on a mandatory run boundary costs no extra draw.
        self.assertEqual(pages([n % 64 for n in range(667)] + [64] * 1333), [667, 667, 666])

    def test_combined_reservation(self):
        def reserve(start, credit, texture_bytes, quads):
            cursor = aligned(start, 256) + texture_bytes
            uniforms = [cursor + i * aligned(10304, 256) for i in range(3)]
            instances = uniforms[-1] + aligned(10304, 256)
            end = instances + quads * 24
            if end - start > credit:
                raise ValueError("short staging reservation")
            return uniforms, instances, end

        for texture_bytes, total in ((769280, 853568), (652544, 736832),
                                     (576512, 660800), (908544, 992832)):
            slots, base, end = reserve(0, total, texture_bytes, 2200)
            self.assertEqual(end, total)
            self.assertTrue(all(offset % 256 == 0 for offset in slots + [base]))
            self.assertEqual(base + 2199 * 24 + 12, end - 12)  # last payload A
            self.assertIn(f"`{total:,} B`", DOC)
            self.assertEqual(reserve(0, total + 864, texture_bytes, 2236)[2], total + 864)
            for start, credit, count in ((0, total - 1, 2200), (1, total, 2200),
                                         (0, total + 863, 2236)):
                with self.assertRaises(ValueError):
                    reserve(start, credit, texture_bytes, count)

    def test_xz_slice_mapping_and_fresh_image(self):
        def xz(origin, size, pitch, rows_per_image, capacity, limit=1024):
            x, y, z = origin
            w, h, d = size
            if (min(x, z) < 0 or min(w, d) < 1 or x + w > 1024 or z + d > 512
                    or limit < 1024 or (y, h, rows_per_image) != (0, 1, 1)
                    or pitch != aligned(w, 256) or capacity < pitch * d):
                raise ValueError("invalid XZ page or staging slice")
            return [(z + row) * 1024 + x for row in range(d)]

        for x, z, width, depth in ((0, 0, 1024, 512), (0, 500, 480, 12),
                                   (512, 511, 320, 1), (768, 494, 96, 1)):
            pitch = aligned(width, 256)
            args = (x, 0, z), (width, 1, depth), pitch, 1, pitch * depth
            offsets = xz(*args)
            self.assertEqual(offsets, list(range(z * 1024 + x, (z + depth) * 1024 + x, 1024)))
            for invalid in (args + (256,), ((x, 1, z), *args[1:]),
                            ((x, 0, 513 - depth), *args[1:]),
                            (args[0], (width, 2, depth), *args[2:]),
                            (*args[:3], 2, pitch * depth), (*args[:4], pitch * depth - 1)):
                with self.assertRaises(ValueError):
                    xz(*invalid)

        # A complete first image replaces all five separate folded commands.
        fresh = bytearray(b"\xcd" * (1024 * 512))
        cold(fresh, bytes(SLOTS * MASK), bytes(256**2), bytes(20 * MASK), False)
        atlas = bytearray(1024 * 512)
        sizes = [copy(atlas, 0, 0, 1024, fresh)]
        self.assertEqual(atlas, fresh)
        for count in (667, 666):
            sizes.extend(refill(atlas, bytes(count * MASK), 667 * MASK))
        self.assertEqual((len(sizes), len(fresh) + 1333 * MASK, sum(sizes)), (7, 908192, 908544))

    def test_m5_page_controls_and_filter_footprint(self):
        with (Path(__file__).parent / "metal/apple_m5.csv").open(encoding="utf-8") as source:
            survey = {row["id"]: row for row in csv.DictReader(source)}
        for name, kind, dimensions, physical in (
            ("ui_pages", "2D", (1024, 512, 1, 1), 540672),
            ("ui_pages_array", "2DArray", (512, 512, 1, 2), 540672),
            ("ui_pages_xz", "3D", (1024, 1, 512, 1), 524288),
        ):
            row = survey[name]
            self.assertEqual((row["type"], row["format"], row["usage"], row["storage"]),
                             (kind, "R8Unorm", "ShaderRead", "Private"))
            self.assertEqual(tuple(int(row[k]) for k in ("width", "height", "depth", "array_length")),
                             dimensions)
            self.assertEqual(tuple(int(row[k]) for k in ("logical_bytes", "allocated_bytes", "heap_size")),
                             (524288, physical, physical))
        # At 4x scale, inspect both linear filter neighbors. Global clamp
        # protects only the leading atlas edge from sampling the separator.
        touches = 0
        for pixel in range(20 * 96):
            cell, local = divmod(pixel, 96)
            center = 25 * cell + (local + 0.5) / 4
            left = max(0, (center - 0.5) // 1)
            right = (center + 0.5) // 1
            touches += left < cell * 25 or right >= cell * 25 + 24
        self.assertEqual((touches, 1920**2 - (1920 - touches)**2), (78, 293436))


if __name__ == "__main__":
    unittest.main()
