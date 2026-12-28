"""Scalar oracles for D38 §4 and D39 §9.2. No driver or asset qualification."""

from csv import DictReader
from itertools import product
from pathlib import Path
import re
from struct import pack, unpack
import unittest


def design(number):
    root = Path(__file__).resolve().parents[1] / "subsystems"
    path, = root.glob(f"*/m7-d{number}-*.md")
    return path.read_text(encoding="utf-8")


def vat(vertex, time):
    return time, vertex & 7, vertex >> 3


def bmt(x, y, word):
    if y < 64:
        return 2*x + word, y & 7, 16 + (y >> 3)
    row = 4*(y-64) + (x >> 3)
    return 48 + 2*(x & 7) + word, row & 7, row >> 3


def f32(value):
    return unpack("<f", pack("<f", value))[0]


def unorm_load(word):
    # Reference unfiltered UNORM load followed by a WGSL f32 multiply.
    result = 0
    for mask, shift in ((1023, 0), (1023, 10), (1023, 20), (3, 30)):
        code = (word >> shift) & mask
        result |= round(f32(f32(code / mask) * mask)) << shift
    return result


class Swarm(unittest.TestCase):
    def test_shared_bank_and_time_guards(self):
        self.assertIn("64×8×24", design(38))
        space = set(product(range(64), range(8), range(24)))
        for v, t in product(range(128), range(48)):
            space.remove(vat(v, t))
            if t < 47:
                # A filtered time pair stays in one row, including the final guard.
                x, y, layer = vat(v, t)
                self.assertEqual(vat(v, t+1), (x+1, y, layer))
        for y, x, w in product(range(96), range(32), range(2)):
            space.remove(bmt(x, y, w))
        self.assertFalse(space)
        # Remove the guard and a non-looping pose could mix in a BMT word.
        self.assertEqual(bmt(0, 64, 0), (48, 0, 0))

    def test_unorm_fields_round_trip(self):
        for mask, shift in ((1023, 0), (1023, 10), (1023, 20), (3, 30)):
            for code in range(mask + 1):
                for rest in (0, 0xFFFFFFFF):
                    word = (rest & ~(mask << shift)) | (code << shift)
                    self.assertEqual(unorm_load(word), word)


def color(layout, level, layer, x, y, side):
    """Return physical mip, array slice, x, y for one in-range logical tap."""
    if layout == "square":
        return level, 0, x + (layer & 1)*side, y + (layer >> 1)*side
    if level:
        x += (layer & 1)*side
        y += (layer >> 1)*side
        layer = 4
    if layout == "trial":
        return 0, 8*layer + (y >> 3), x, y & 7
    return 0, layer, x, y


class MacroMaps(unittest.TestCase):
    def test_all_height_words(self):
        self.assertIn("128×8×32", design(39))
        for plane, y, x in product(range(2), range(128), range(128)):
            layer = 16*plane + (y >> 3)
            self.assertEqual((layer*8 + (y & 7))*128 + x, (plane*128 + y)*128 + x)

    def test_block_origins_and_filtered_joins(self):
        for layout, size, block, stride in (
            ("square", 256, 8, 16), ("five", 256, 8, 16), ("trial", 64, 1, 4)
        ):
            # Initialize distinct source blocks. Use their logical positions to
            # identify every texel within each block after physical relocation.
            memory = {}
            for level, layer in product(range(2), range(4)):
                n = size >> level
                for x, y in product(range(0, n, block), repeat=2):
                    m, z, u, v = color(layout, level, layer, x, y, n)
                    w, h, layers = {"square": (2*n, 2*n, 1), "five": (size, size, 5),
                                    "trial": (64, 8, 40)}[layout]
                    self.assertTrue(0 <= u <= w-block and 0 <= v <= h-block and 0 <= z < layers)
                    self.assertEqual((m, u % block, v % block), (level if layout == "square" else 0, 0, 0))
                    memory[m, z, u, v] = level, layer, x, y
            self.assertEqual(len(memory)*stride, 81920)

            for level in range(2):
                n = size >> level
                for image in (0, 1, 2):  # two repeating maps and one double-height trim
                    height = 2*n if image == 2 else n
                    for x, y in product((-1, 0, n//2-1, n-1), range(-1, height)):
                        expected = actual = 0
                        for dx, dy in product(range(2), repeat=2):
                            # Bilinear weights 1/4 and 3/4. Match every contributing
                            # tap even if signed errors might cancel in the result.
                            weight = (1 if dx else 3) * (3 if dy else 1)
                            if image == 2:
                                a = min(n-1, max(0, x+dx))
                                b = min(height-1, max(0, y+dy))
                            else:
                                a, b = (x+dx) % n, (y+dy) % n
                            expected += weight * (b*n + a)
                            m, z, u, v = color(layout, level, image + b//n, a, b % n, n)
                            source_mip, bank, bx, by = memory[m, z, u-u%block, v-v%block]
                            got = bx + u%block, (bank-image)*n + by + v%block
                            self.assertEqual((source_mip, *got), (level, a, b))
                            actual += weight * (got[1]*n + got[0])
                        self.assertEqual(actual, expected)


def probe(face, level, x, y):
    if level == 5:
        return 16 + face % 16, 6 + face // 16, 127
    side = 32 >> level
    row, col = divmod(face, 32 // side)
    v = (0, 768, 960, 1008, 1020)[level] + side*row + y
    return side*col + x, v % 8, v // 8


class ProbeBank(unittest.TestCase):
    def test_ten_strips_preserve_face_and_padding(self):
        # Render point samples from the upper-left 32² aperture into a single
        # cleared pack target, then locate the copy sources independently.
        offsets = []
        pack_words = {}
        left = 0
        for m in range(6):
            width = 32 >> m
            for start in range(0, width, 8):
                offsets.append(left)
                for y, x in product(range(min(width, 8)), range(width)):
                    pack_words[left + x, y] = (m, x << m, (y + start) << m)
                left += width
        self.assertEqual(left, 175)
        self.assertEqual(len(pack_words), 1365)
        self.assertTrue(all(x < 175 and y < 8 for x, y in pack_words))
        self.assertIn(",".join(map(str, offsets)), design(39))

        for capture_width in (32, 33):
            capture = {(x, y): (x, y) if max(x, y) < 32 else None
                       for x, y in product(range(capture_width), range(33))}
            copies = pitch = 0
            seen = set()
            for face, m in product(range(24), range(6)):
                width = 32 >> m
                h = min(width, 8)
                for start in range(0, width, 8):
                    left = (0, 128, 160, 168, 172, 174)[m] + (start//8)*width
                    copies += 1
                    pitch += h*256
                    self.assertLessEqual(h*256, 2048)
                    u, v, layer = probe(face, m, 0, start)
                    self.assertLessEqual(v + h, 8)
                    for x, y in product(range(width), range(h)):
                        level, a, b = pack_words[left + x, y]
                        self.assertEqual((level, capture[a, b]), (m, (x << m, (start + y) << m)))
                        dest = u + x, v + y, layer
                        self.assertEqual(dest, probe(face, m, x, start+y))
                        seen.add(dest)
            self.assertEqual((copies, pitch, len(seen)), (240, 387072, 32760))

    def test_all_strip_copies_and_sample_addresses(self):
        self.assertIn("32×8×128", design(39))
        free = set(product(range(32), range(8), range(128)))
        copies = pitched = 0
        for face, level in product(range(24), range(6)):
            side = 32 >> level
            for start in range(0, side, 16):
                h, count = min(8, side), 2 if side >= 16 else 1
                self.assertLessEqual(count*h*256, 4096)
                copies += 1
                pitched += count*h*256
                u, v, layer = probe(face, level, 0, start)
                for i, y, x in product(range(count), range(h), range(side)):
                    dest = u + x, v + y, layer + i
                    free.remove(dest)
                    self.assertEqual(dest, probe(face, level, x, start + i*h + y))
        self.assertEqual(free, {(x, 7, 127) for x in range(24, 32)})
        self.assertEqual((copies, pitched), (168, 24*16128))
        # An in-bounds physical neighbor can belong to a different probe.
        x, y, layer = probe(5, 5, 0, 0)
        self.assertEqual((x+1, y, layer), probe(6, 5, 0, 0))


PAGE = 16384


def rounded(n):
    return (n + PAGE - 1) // PAGE * PAGE


TONE = slice(140*1024, 141*1024)
OPTICS = slice(TONE.stop, 143*1024)


def view_uniforms(staging, commands, queued=()):
    """Execute a single submit. Each pass here has one draw."""
    device = memoryview(bytearray(161280))
    reads = []
    active = None
    for op, view in [*(("copy", v) for v in queued), *commands]:
        if op == "copy" and active is None:
            device[TONE], device[OPTICS] = staging[view]
        elif op in ("17B", "17D") and active is None:
            active = op
            reads.append((view, op, bytes(device[OPTICS]),
                          bytes(device[TONE]) if op == "17D" else None))
        elif op == "end" and active:
            active = None
        else:
            raise ValueError("illegal pass or transfer")
    if active:
        raise ValueError("open pass")
    return reads


class Admission(unittest.TestCase):
    def test_two_views_share_one_set_through_final_reader(self):
        staging = {0: (b"T"*1024, b"W"*2048), 1: (b"t"*1024, b"w"*2048)}
        self.assertEqual(sum(len(data) for pair in staging.values() for data in pair), 6144)
        end = ("end", None)
        a, b = ("copy", 0), ("copy", 1)
        game = [("17B", 0), end, ("17D", 0), end]
        inset = [("17B", 1), end, ("17D", 1), end]
        expected = [(v, op, optics, tone if op == "17D" else None)
                    for v, (tone, optics) in staging.items() for op in ("17B", "17D")]
        self.assertEqual(view_uniforms(staging, [a, *game, b, *inset]), expected)
        # If both copies refer to the same reused staging slice the game
        # already sees the inset bytes, even with the correct pass order.
        reused = view_uniforms([staging[1]]*2, [a, *game, b, *inset])
        self.assertEqual(reused[1][2:], expected[3][2:])
        # Interleaving is possible with an explicit restore before 17D.
        restored = view_uniforms(staging, [a, *game[:2], b, *inset, a, *game[2:]])
        self.assertEqual(restored, [expected[i] for i in (0, 2, 3, 1)])
        # A queued pair flushes together before either draw. An early encoded
        # copy after 17B corrupts just the game's final composite.
        queued = view_uniforms(staging, game + inset, queued=(0, 1))
        early = view_uniforms(staging, [a, *game[:2], b, *game[2:], *inset])
        self.assertEqual(queued[0][2], staging[1][1])
        self.assertEqual(early[0], expected[0])
        for reads in (queued, early):
            self.assertEqual(reads[1][2:], expected[3][2:])
            self.assertNotEqual(reads[1], expected[1])
        with self.assertRaises(ValueError):
            view_uniforms(staging, [a, *game[:-1], b, end])

        # Padded trial, including textures and host. Half-size tones are
        # arithmetic only and require separate binding and layout evidence.
        other = 491520 + 49152
        duplicate = 161280 + OPTICS.stop - TONE.start
        self.assertEqual(duplicate, 164352)
        self.assertEqual(rounded(duplicate + 4), 11*PAGE)
        self.assertEqual(other + rounded(duplicate + 4), 715264 + 5632)
        self.assertEqual(other + rounded(duplicate - 2*512 + 4), 704512)

    def test_buffer_ranges_and_independent_pages(self):
        # wgpu 30.0.2 VERTEX adds one byte before 4-byte alignment.
        ranges = [k*1024 for k in (36, 24, 80, 1, 2, 8, 4, 2)] + [256, 256]
        self.assertTrue(all(size % 256 == 0 for size in ranges))
        self.assertEqual(sum(ranges), 161280)
        device = rounded(sum(ranges) + 4)
        self.assertEqual(device, 10*PAGE)
        self.assertEqual(rounded(10*PAGE + 4), 11*PAGE)
        host = rounded((24 + 16 + 4)*1024 + 3584)
        self.assertEqual(host, 3*PAGE)

        with (Path(__file__).parent / "metal/apple_m5.csv").open(encoding="utf-8") as f:
            sizes = {r["id"]: int(r["allocated_bytes"]) for r in DictReader(f) if r["success"] == "1"}
        shared = ["cr3_shared", "gi1_native_rgb", "gi1_native_dir", "hi5_heights",
                  "hi8_snow", "rf1_depth", "rf1_pack"]
        doc = design(39)
        for color, capture in product(("hi57_mip5", "hi57_trial8"), ("rf1_r11", "rf1_rgba16")):
            common = [host, device, *(sizes[k] for k in shared + [color, capture])]
            for bank, pages in (("rf1_cube", 45), ("rf1_array", 45), ("rf1_bank32", 43)):
                live = common + [sizes[bank]]
                total = sum(map(rounded, live))
                self.assertEqual(total, pages*PAGE)
                self.assertLessEqual(rounded(sum(live)), 715264)
                self.assertGreater(total + PAGE, 715264)
                field = f"`{sum(live):,} /" if capture == "rf1_r11" else f"/ {sum(live):,} B`"
                self.assertIn(field, doc)

    def test_padded_attachments_keep_full_device_reservation(self):
        with (Path(__file__).parent / "metal/apple_m5.csv").open(encoding="utf-8") as f:
            rows = {r["id"]: r for r in DictReader(f) if r["success"] == "1"}
        fixed = ["cr3_shared", "gi1_native_rgb", "gi1_native_dir", "hi5_heights",
                 "hi8_snow", "rf1_bank32"]
        for color, capture in product(("hi57_mip5", "hi57_trial8"), ("r11", "rgba16")):
            w = 33 if capture == "r11" else 32
            trio = ["rf1_strip_" + capture, f"rf1_strip_depth{w}", "rf1_strip_pack"]
            for key, shape in zip(trio, ((w, 33), (w, 33), (175, 9))):
                self.assertEqual((int(rows[key]["width"]), int(rows[key]["height"])), shape)
            self.assertEqual(rows[trio[1]]["storage"], "Memoryless")
            live = [int(rows[k]["allocated_bytes"]) for k in fixed + [color] + trio]
            self.assertEqual(live[-3:], [32768, 0, 16384])
            self.assertEqual(sum(live), 30*PAGE)
            self.assertEqual(sum(map(rounded, live)), 30*PAGE)
            total = sum(live) + rounded(161280 + 4) + 3*PAGE
            self.assertEqual(total, 704512)
            self.assertEqual(total + rounded(w*33*2), 720896)
        self.assertEqual(32*33*8 + 175*9*4 + 2048 + 4096 - 20*1024, 412)

    def test_gate_cannot_borrow_between_owners(self):
        limits = re.search(r"backing above `([0-9,]+) B` outside Pool 5 or `([0-9,]+) B` within it", design(39))
        outside, pool = (int(s.replace(",", "")) for s in limits.groups())
        self.assertEqual(outside + pool, 44*PAGE)
        # Both would pass an aggregate ceiling. Neither can pass its own gate.
        for backing, slice17 in ((44*PAGE, 0), (43*PAGE, 5633)):
            self.assertLessEqual(backing + slice17, outside + pool)
            self.assertFalse(backing <= outside and slice17 <= pool)


if __name__ == "__main__":
    unittest.main()
