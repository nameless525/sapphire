"""D19 fresh image with one immutable strip dictionary across three draws.

Run --probe FILE to emit two diagnostic screen ranges and a four-tap oracle
for metal/ui_strips.m. All construction and differential checks are offline.
"""
from hashlib import sha256, shake_256
from pathlib import Path
from struct import pack_into, unpack_from
import sys
import unittest

if __package__:
    from . import test_m7_grid_ring as ring, test_m7_ui_pages as ui
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_grid_ring as ring
    import test_m7_ui_pages as ui


STREAM, IMAGE = 667*ui.MASK, 1024*512
TAG = 1 << 30
N = 2000
EXTRAS = 236  # widgets, book, 35 persistent pins before the 2,000 glyphs
BASES = (0, 903, 1570)
STRIDE = 24
SIZE = 995840
RECORDS = 908544 + 3*10496
SCREEN_HASH = "f1691d3f2ac56bd83a7dfefa986c4608a4ce72fc56d3d0ce0763a6ddd6653917"
DENSE_HASH = "d81090da0760ba97d2d23226eb24ae65f6b97147f431d1f251d7b1ffc97226c6"
MIXED_HASH = "737ba7bbd9b71e71893683dd8329a5747b4b2da6769340d412853872d8799b91"


def split(masks, width):
    """Intern by complete bytes, in first-use order. Width in packed bytes."""
    if (type(masks) is not bytes or len(masks) != N*ui.MASK
            or type(width) is not int or not 1 <= width < 12):
        raise ValueError("packed screen or split")
    return _emit(masks, bytes([width])*N)


def _parts(mask, width):
    return (b"".join(mask[y:y+width] for y in range(0, ui.MASK, 12)),
            b"".join(mask[y+width:y+12] for y in range(0, ui.MASK, 12)))


def _emit(masks, widths):
    strips, table, addresses = bytearray(), {}, []
    for i, width in enumerate(widths):
        word = TAG | (width << 26)
        for part, shift in zip(_parts(masks[i*ui.MASK:(i+1)*ui.MASK], width), (0, 13)):
            if part not in table:
                if len(strips) + len(part) > STREAM:
                    raise BufferError("dictionary full")
                table[part] = len(strips)//24
                strips.extend(part)
            word |= table[part] << shift
        addresses.append(word)
    return bytes(strips), tuple(addresses)


def _column_count(masks):
    # For a dictionary made by concatenating whole strips, every distinct
    # vertical column needs at least one column in a stored strip.
    seen = set()
    for base in range(0, len(masks), ui.MASK):
        for x in range(12):
            seen.add(masks[base+x:base+ui.MASK:12])
        if 24*len(seen) > STREAM:
            break
    return len(seen)


def adaptive(masks):
    """Optional second cook after fixed widths fail. Same shader and ABI.

    Score each candidate using the exact average bytes per occurrence if
    everyone took that cut. Mixed cuts can change reuse. Only the measured
    byte count from _emit can admit the result.
    """
    if type(masks) is not bytes or len(masks) != N*ui.MASK:
        raise ValueError("packed screen")
    if 24*_column_count(masks) > STREAM:
        raise BufferError("too many distinct columns")
    best = [(13, 1)]*N
    widths = bytearray(N)
    for w in range(1, 12):
        counts = {}
        pairs = []
        for base in range(0, len(masks), ui.MASK):
            pair = _parts(masks[base:base+ui.MASK], w)
            pairs.append(pair)
            for part in pair:
                counts[part] = counts.get(part, 0)+1
        for i, (left, right) in enumerate(pairs):
            a, b = counts[left], counts[right]
            num, den = w*b + (12-w)*a, a*b
            if num*best[i][1] < best[i][0]*den:
                best[i] = num, den
                widths[i] = w
    return _emit(masks, widths)


def physical(i):
    """Physical linear byte in the logical XY view of XZ."""
    if i < ui.B_SIZE:
        return 1024*(i//512) + 512 + i%512
    j = i-ui.B_SIZE
    return (256 + j//256)*1024 + 768 + j%256


def packed(image, address):
    """Shader-equivalent integer loads. Validate both complete spans first."""
    if (type(address) is not int or address >> 30 != 1 or type(image) is not bytes
            or len(image) != IMAGE):
        raise ValueError("strip tag or image")
    width = (address >> 26) & 15
    left = (address & 8191)*24
    right = ((address >> 13) & 8191)*24
    if (not 1 <= width < 12 or left + 24*width > STREAM
            or right + 24*(12-width) > STREAM):
        raise ValueError("strip range")
    return bytes(image[physical(left+y*width+x if x < width
                                else right+y*(12-width)+(x-width))]
                 for y in range(24) for x in range(12))


def _pin(slot):
    if slot < 15:
        return (667+slot)*ui.MASK
    return (3 << 30) | (500 << 16) | (slot-15)*24


def _record(data, index, word):
    pack_into("<I", data, index*STRIDE+12, word)


def _address(data, index):
    return unpack_from("<I", data, RECORDS+index*STRIDE+12)[0]


def _screen(chunks):
    staged = bytearray(SIZE)
    ring._screen(staged, chunks)
    return bytes(staged)


def _read(atlas):
    return ui.rows(atlas, 512, 0, 512, 256) + ui.rows(atlas, 768, 256, 256, 256)


def dense_pairs(count):
    def strip(i, width):
        return shake_256(bytes([width])+i.to_bytes(2, "little")).digest(24*width)
    masks = bytearray()
    for k in range(N):
        left, right = strip(k % count, 2), strip(k % 401, 10)
        for y in range(24):
            masks.extend(left[y*2:y*2+2]+right[y*10:y*10+10])
    return bytes(masks)


def mixed_pairs():
    """1,000 distinct lefts then 1,000 distinct rights, 200 shared opposites each."""
    masks = bytearray()
    for i in range(N):
        short = shake_256(b"s"+i.to_bytes(2, "little")).digest(48)
        long = shake_256(b"l"+bytes((i//1000, i%200))).digest(240)
        for y in range(24):
            a, b = short[2*y:2*y+2], long[10*y:10*y+10]
            masks.extend(a+b if i < 1000 else b+a)
    return bytes(masks)


def trial(*, dense=False, mixed=False):
    """Compare the existing ring's masks and page order with the cooked variant.

    Only the mask addresses in the random instance fixture gain meaning.
    The original screen hash is verified independently before substitution.
    """
    if type(dense) is not bool or type(mixed) is not bool or (dense and mixed):
        raise ValueError("unknown screen")
    source = ring._fresh()
    ring._check_screen(memoryview(_screen(source)), source)
    image, second, third = source[:3]
    if dense or mixed:
        masks = mixed_pairs() if mixed else dense_pairs(1997)
        first = bytearray(image)
        ui.refill(first, masks[:STREAM], STREAM)
        image, second, third = bytes(first), masks[STREAM:2*STREAM], masks[2*STREAM:]
    else:
        masks = _read(image)[:STREAM] + second + third
    strips, words = adaptive(masks) if mixed else split(masks, 2)
    if tuple(unpack_from("<I", b)[0] for b in source[3:6]) != BASES:
        raise ValueError("page order")
    original = bytearray(source[6])
    for i in range(35):
        _record(original, 201+i, _pin(i))
    for i in range(N):
        _record(original, EXTRAS+i, (i % 667)*ui.MASK)
    control = _screen((image, second, third, *source[3:6], original, source[7]))
    encoded = original.copy()
    for i, address in enumerate(words):
        _record(encoded, EXTRAS+i, address)

    fresh = bytearray(image)
    ui.refill(fresh, strips.ljust(STREAM, b"\0"), STREAM)
    # Retain the entire original writer interval, alignments and debit.
    # After the pass publish run 3 plus the one surviving run 2 slot.
    final = third + second[-ui.MASK:]
    candidate = _screen((bytes(fresh), final, bytes(len(third)), *source[3:6], encoded, source[7]))
    return control, candidate, masks, len(strips)


def validate(control, candidate, masks):
    """Offline readback before approving an immutable cooked screen."""
    if (any(type(b) is not bytes or len(b) != SIZE for b in (control, candidate))
            or type(masks) is not bytes or len(masks) != N*ui.MASK):
        raise ValueError("screen shape")
    old = bytearray(control[:IMAGE])
    fresh = candidate[:IMAGE]
    expected = bytearray(control)
    if (_read(old)[:STREAM] != masks[:STREAM] or control[IMAGE:IMAGE+STREAM] != masks[STREAM:2*STREAM]
            or control[IMAGE+192256:IMAGE+192256+666*ui.MASK] != masks[2*STREAM:]):
        raise ValueError("original masks")
    for i in range(N):
        if i and i % 667 == 0:
            start = IMAGE if i == 667 else IMAGE+192256
            ui.refill(old, control[start:start+min(STREAM, (N-i)*ui.MASK)], STREAM)
        k = EXTRAS+i
        address = _address(candidate, k)
        if (_address(control, k) != (i%667)*ui.MASK
                or packed(fresh, address) != masks[i*ui.MASK:(i+1)*ui.MASK]):
            raise ValueError("mask mismatch")
        pack_into("<I", expected, RECORDS+k*STRIDE+12, address)
    if (candidate[908544:] != expected[908544:] or any(candidate[IMAGE+192256:908544-192])
            or candidate[908544-192:908544] != b"\xfe"*192
            or candidate[IMAGE+STREAM:IMAGE+192256] != b"\xfe"*160):
        raise ValueError("other records or bindings changed")
    result = bytearray(fresh)
    sizes = ui.refill(result, candidate[IMAGE:IMAGE+STREAM], STREAM)
    if result != old or sum(sizes) != 192256:
        raise ValueError("pins, book, SDF or publication changed")


def taps(masks):
    """Unpacked TL/TR/BL/BR bytes for every clamped neighborhood."""
    out = bytearray()
    for base in range(0, len(masks), ui.MASK):
        data = masks[base:base+ui.MASK]
        samples = [(b >> shift) & 15 for b in data for shift in (0, 4)]
        for y in range(24):
            for x in range(24):
                a = 24*y+x
                b = a + (x < 23)
                d = 24*(y < 23)
                out.extend((samples[a], samples[b], samples[a+d], samples[b+d]))
    return out


class Strips(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.control, cls.candidate, cls.masks, cls.size = trial()

    def test_fresh_one_pass_and_publication(self):
        self.assertEqual(self.size, 2000*48+240)
        self.assertEqual(STREAM, 8004*24)
        self.assertEqual(IMAGE+STREAM, 716384)
        validate(self.control, self.candidate, self.masks)
        self.assertEqual(sha256(self.candidate).hexdigest(), SCREEN_HASH)
        self.assertEqual((1280*590*4*4, 1280*590*8*4), (12083200, 24166400))
        for slot in range(35):
            self.assertNotEqual(_pin(slot) >> 30, 1)
        self.assertTrue(all(slot*ui.MASK < TAG for slot in range(ui.SLOTS)))

    def test_dense_limit_and_incompressible_cases(self):
        # 1,997 random left and 401 right strips fit to the last byte.
        # All 2,000 pairs are unique. The dictionary extends through C2.
        control, candidate, data, size = trial(dense=True)
        self.assertEqual(sha256(candidate).hexdigest(), DENSE_HASH)
        self.assertEqual(size, STREAM)
        validate(control, candidate, data)
        body, words = split(data, 2)
        self.assertEqual((len(body), len(set(words))), (STREAM, N))
        atlas = bytearray(b"\xcd"*IMAGE)
        ui.refill(atlas, body, STREAM)
        sealed = bytes(atlas)
        self.assertEqual(b"".join(packed(sealed, w) for w in words), data)
        self.assertRaises(BufferError, split, dense_pairs(1998), 2)
        dense = shake_256(b"unshared").digest(N*ui.MASK)
        for width in range(1, 12):
            self.assertRaises(BufferError, split, dense, width)
            uniform, codes = split(bytes(len(dense)), width)
            self.assertEqual(len(uniform), 144 if width == 6 else 288)
            self.assertEqual(len(set(codes)), 1)
            # Rotate the boundary through every packed byte, including
            # equal-width but distinct left and right strips.
            sample = dense[:ui.MASK]
            pair, words = split(sample*N, width)
            ui.refill(atlas, pair.ljust(STREAM, b"\0"), STREAM)
            self.assertEqual(packed(bytes(atlas), words[0]), sample)

    def test_invalid_aliases_and_boundaries(self):
        for width in (True, 0, 12, 2.0):
            self.assertRaises(ValueError, split, self.masks, width)
        for data in (bytearray(self.masks), self.masks[1:], self.masks+b"!"):
            self.assertRaises(ValueError, split, data, 2)
        image = self.candidate[:IMAGE]
        good = TAG | (2 << 26)
        for bad in (-1, 0, 1 << 31, 3 << 30, good | 1 << 32, TAG,
                    TAG | 12 << 26, good | 8003, good | (7995 << 13)):
            self.assertRaises(ValueError, packed, image, bad)
        self.assertEqual(len(packed(image, good | 8002 | (7994 << 13))), ui.MASK)
        for index in (physical(0), physical(STREAM), 0, 256*1024+512,
                      500*1024, IMAGE+STREAM-1, RECORDS+12, RECORDS+EXTRAS*24+12):
            mutated = bytearray(self.candidate)
            mutated[index] ^= 1
            self.assertRaises(ValueError, validate, self.control, bytes(mutated), self.masks)

    def test_mixed_cuts_fit_without_any_change_to_the_shader(self):
        control, candidate, masks, size = trial(mixed=True)
        self.assertEqual(sha256(candidate).hexdigest(), MIXED_HASH)
        self.assertEqual(sha256(control).hexdigest(),
                         "e41143f3fd94e8812b8e95f7633bc751ba37e4b59bd059d1f95e009a5afc26b0")
        self.assertEqual(size, 192000)
        self.assertEqual([(_address(candidate, EXTRAS+i) >> 26) & 15 for i in range(N)],
                         [2]*1000+[10]*1000)
        validate(control, candidate, masks)
        for width in range(1, 12):
            self.assertRaises(BufferError, split, masks, width)
        # Independent lower bound, counting distinct 24-byte column vectors
        # from row tuples rather than comparing interned strips.
        columns = set()
        for i in range(0, len(masks), ui.MASK):
            columns.update(zip(*(masks[y:y+12] for y in range(i, i+ui.MASK, 12))))
        self.assertEqual(size, len(columns)*24)
        for changes in (dict(mixed=1), dict(dense=1), dict(dense=True, mixed=True)):
            self.assertRaises(ValueError, trial, **changes)

    def test_column_lower_bound_cannot_authorize_a_screen(self):
        self.assertEqual(_column_count(dense_pairs(1998)), 8006)
        self.assertRaisesRegex(BufferError, "columns", adaptive, dense_pairs(1998))
        # Only 256 distinct columns, but the full row patterns rarely repeat.
        random = shake_256(b"scramble").digest(N*12)
        scrambled = b"".join(random[i:i+12]*24 for i in range(0, len(random), 12))
        self.assertEqual(_column_count(scrambled), 256)
        self.assertRaisesRegex(BufferError, "dictionary full", adaptive, scrambled)
        self.assertRaises(ValueError, adaptive, self.masks[:-1])
        self.assertRaises(ValueError, adaptive, bytearray(self.masks))
        self.assertEqual(adaptive(dense_pairs(1997)), split(dense_pairs(1997), 2))

    def test_fixed_writer_lease_and_deadline(self):
        writer = ring.writer
        row = writer.grid.plan(writer.grid.permit("early"))[24]
        slots, finish = writer._windows(row, 0)
        self.assertEqual((row.mesh, row.mapping, row.ui), (33024, 1028864, SIZE))
        self.assertEqual((ring.s.UI.ready, slots[-1][-1], finish), (800000, 807813, 811168))
        self.assertEqual((row.submitted, row.fence, row.remapped), (825000, 830400, 832400))
        self.assertEqual(ring.s.UI.last_reader, row.fence)
        self.assertEqual(row.fence-row.submitted-writer.CAP.submit, 5000)


def cost():
    """Offline construction only. Prefabricated masks, no display work."""
    from statistics import median
    from time import process_time_ns
    import tracemalloc

    for name, masks, split_may_overflow, adaptive_may_overflow in (
            ("ring", trial()[2], False, False),
            ("dense", dense_pairs(1997), False, False),
            ("mixed", mixed_pairs(), True, False),
            ("overflow", dense_pairs(1998), True, True)):
        def cook(fallback):
            try:
                return len(split(masks, 2)[0])
            except BufferError:
                if not split_may_overflow:
                    raise
            if fallback:
                try:
                    return len(adaptive(masks)[0])
                except BufferError:
                    if not adaptive_may_overflow:
                        raise
            return 0

        times = ([], [])
        for j in range(10):
            for arm in (j%2, 1-j%2):
                start = process_time_ns()
                cook(arm)
                if j:
                    times[arm].append((process_time_ns()-start)/1e6)
        for arm in range(2):
            tracemalloc.start()
            try:
                size = cook(arm)
                peak = tracemalloc.get_traced_memory()[1]
            finally:
                tracemalloc.stop()
            print(name, "retry" if arm else "fixed", size or "reject",
                  round(median(times[arm]), 3), "ms", peak, "peak B")


if __name__ == "__main__":
    if sys.argv[1:] == ["--cost"]:
        cost()
    elif sys.argv[1:2] == ["--probe"] and len(sys.argv) >= 3 and sys.argv[3:] in (
            [], ["--dense"], ["--mixed"]):
        old, new, masks, _ = trial(dense=sys.argv[3:] == ["--dense"], mixed=sys.argv[3:] == ["--mixed"])
        validate(old, new, masks)
        Path(sys.argv[2]).write_bytes(old+new+taps(masks+b"".join(map(ui.mask, range(2000, 2035)))))
    else:
        unittest.main()
