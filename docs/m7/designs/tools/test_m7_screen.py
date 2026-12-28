"""Independent numeric checks for rendering, shot sampling and motion data."""

import csv
from fractions import Fraction
from math import sqrt
from pathlib import Path
import re
import struct
import unittest

RENDER = Path(__file__).resolve().parents[1] / "subsystems/02-rendering-and-world"


def clause(number, label):
    path, = RENDER.parent.glob(f"*/m7-d{number}-*.md")
    line, = (s for s in path.read_text(encoding="utf-8").splitlines() if label in s)
    return line.replace(",", "").replace("`", "")


def div_up(n, d):
    return (n + d - 1) // d


def tiled_focus(image, width, height, tile):
    """Reduce signed near/far radii by two stages, preserving incomplete tiles."""
    if type(tile) is not int or tile <= 0 or tile % 2 != 0:
        raise ValueError("tile must be a positive even integer")
    sx, sy = tile * 2, 4
    strips = {}
    for y in range(0, height, sy):
        for x in range(0, width, sx):
            footprint = [image[j * width + i]
                         for j in range(y, min(y + sy, height))
                         for i in range(x, min(x + sx, width))]
            strips[x // sx, y // sy] = (min(footprint), max(footprint))
    for y in range(div_up(height, sx)):
        for x in range(div_up(width, sx)):
            box = [strips[i, j] for i in range(x - 1, x + 2)
                   for j in range((y - 1) * (tile // 2), (y + 2) * (tile // 2))
                   if (i, j) in strips]
            yield x, y, min(a for a, _ in box), max(b for _, b in box)


def f32(x):
    return struct.unpack("<f", struct.pack("<f", x))[0]


def hi0_inventory():
    """Canonical HI0 ML resource inventory shared by test_m7_screen and test_m7_water (RT-19).

    GI1 v4 mobile planes are 16x8x32 (16,384 B, 1 M5 page each). The retired 64x16x4 plane holds
    the same bytes and takes 2 pages.
    """
    kib = 1024
    gi_plane = 16 * 8 * 32 * 4  # 16,384 B = 16 KiB per plane (2 cascades x 16x8x16)
    astc_color = 4 * sum((n // 8) ** 2 * 16 for n in (256, 128))
    probe_bank = 4 * 6 * sum((32 >> i) ** 2 * 4 for i in range(6))
    non_color_probe_textures = (
        [24 * kib] * 2
        + [gi_plane] * 2
        + [32**2 * 8, 32**2 * 2, 32**2 * 4, 128**2 * 2, 128**2 * 2, 256**2]
    )
    host_arena = (24 + 16 + 4) * kib + 3584
    device_arena = (36 + 24 + 80 + 1 + 2 + 8 + 4 + 2) * kib + 2 * 256
    return {
        "gi_plane": gi_plane,
        "astc_color": astc_color,
        "probe_bank": probe_bank,
        "non_color_probe_textures": non_color_probe_textures,
        "all_textures": non_color_probe_textures + [probe_bank, astc_color],
        "host_arena": host_arena,
        "device_arena": device_arena,
    }


class ScreenTests(unittest.TestCase):
    def test_linear_depth_chain_payloads(self):
        ao = clause(12, "prefiltered linear-Z pyramid")
        desktop = clause(14, "Desktop fused Reverse-Z")
        mobile = clause(14, "MH raster path.")
        capacity = (RENDER.parents[1] / "m7-capacity.md").read_text(encoding="utf-8")
        lifetimes, = (s.replace(",", "") for s in capacity.splitlines()
                      if "R16F chains for AO" in s)
        chains = [[(div_up(w, 2) >> i, div_up(h, 2) >> i) for i in range(4)]
                  for w, h in [(2560, 1440), (1920, 1080), (1600, 740)]]
        sizes = [2 * sum(x*y for x, y in levels) for levels in chains]
        self.assertIn(" / ".join("%d×%d" % levels[-1] for levels in chains[:2]), desktop)
        self.assertIn(" / ".join(f"{x}×{y}" for x, y in chains[2]), mobile)
        self.assertIn(" / ".join(map(str, sizes)) + " B", ao)
        self.assertIn(" / ".join(map(str, sizes[:2])) + " B", desktop)
        self.assertIn(f"{sizes[-1]} B", mobile)
        self.assertIn(" / ".join(str(2*n) for n in sizes) + " B", lifetimes)

    def test_folded_depth_repairs_and_queries(self):
        # Rebuild individual impulse images by gathering child texels. Compare
        # with propagating a single changed full-resolution coordinate upward.
        # Counts expose missing or duplicated taps even at a folded 3×3 corner.
        def groups(n, step, base):
            count = div_up(n, step) if base else max(1, n // step)
            for i in range(count):
                yield range(i*step, n if i+1 == count else (i+1)*step)

        for scale in (2, 4):  # linear-Z and Hi-Z use different base strides
            for width, height in [(1, 1), (3, 33), (37, 1), (35, 35), (73, 69)]:
                for px, py in [(0, 0), (width-1, 0), (0, height-1),
                               (width-1, height-1), (width//2, height//2)]:
                    x, y = px, py
                    data = [[int((i, j) == (x, y)) for i in range(width)]
                            for j in range(height)]
                    for level in range(4):
                        step = 2 if level else scale
                        xs = list(groups(len(data[0]), step, level == 0))
                        ys = list(groups(len(data), step, level == 0))
                        data = [[sum(data[j][i] for j in rows for i in cols)
                                 for cols in xs] for rows in ys]
                        x = min(x // step, len(xs)-1)
                        y = min(y // step, len(ys)-1)
                        self.assertEqual(sum(map(sum, data)), 1)
                        self.assertEqual(data[y][x], 1)
                        if scale == 4 and len(xs) == len(ys) == 1:
                            break

        rule = clause(14, "Depth footprints.")
        for src in (135, 185):
            dst = src // 2
            children = list(groups(src, 2, False))[-1]
            self.assertEqual(list(children), [src-3, src-2, src-1])
            if src == 185:
                self.assertIn(f"rows {children[0]}..{children[-1]} inclusive all feed row {dst-1}", rule)
            # A plain two-tap reduction loses the final impulse. Sampling at
            # normalized child centers misroutes the start of the folded row.
            depths = [1]*(src-1) + [0]
            self.assertEqual(min(depths[i] for i in children), 0)
            self.assertEqual(min(depths[2*(dst-1):2*dst]), 1)
            first = children[0]
            self.assertNotEqual((2*first+1)*dst // (2*src), dst-1)

    def test_crowd_varying_floor(self):
        layout = clause(14, "Vertex-stage offload")
        package = clause(14, "Three-tier GPU crowds")
        limit = 64 // 4 - 1  # M6 minimum Vulkan 1.1 phone fixture
        self.assertIn(f"max_inter_stage_shader_variables = {limit}", layout)
        for row in (layout, package):
            self.assertIn(f"7/{limit} user varyings", row)

    def test_packed_depth_and_history_extremes(self):
        wire = clause(12, "F4 wire.")
        low, high = map(int, re.search(r"key in (\d+)\.\.(\d+)", wire).groups())
        # At 50 km a 0.1 m near plane gives nonzero reverse-Z rounding to
        # zero. The nearest actor remains present even at a zero depth code.
        depth = Fraction(1, 500000)
        code = round(depth * 65535)
        self.assertEqual(code, 0)
        word = code | (7 << low) | (3 << 30)
        self.assertEqual((word & ((1 << (high+1))-1)) >> low, 7)
        self.assertLessEqual(abs(Fraction(code, 65535)-depth), Fraction(1, 2*65535))
        near, viewport, coefficient, a, b, shared = re.search(
            r"physical near plane is ([0-9.]+) m.*?scales depth by ([0-9.]+) "
            r".*?coefficient of ([0-9.]+) m.*?Both ([0-9.]+) m and ([0-9.]+) m round to (\d+)",
            wire).groups()
        px = clause(43, "Unshrunk-Shading Unified")
        self.assertEqual(Fraction(near) * Fraction(viewport), Fraction(coefficient))
        self.assertEqual(Fraction(re.search(r"d_clip = ([0-9.]+) / z", px)[1]), Fraction(coefficient))
        codes = [round(65535 * f32(f32(float(viewport)) * f32(float(near)/float(z))))
                 for z in (a, b)]
        self.assertEqual(codes, [int(shared)] * 2)
        self.assertEqual(codes, [118, 118])
        # Verify zero-VRAM 4-range F4 surface_key reactive partitioning covers 1..16383 contiguously.
        ranges = [(int(lo), int(hi)) for lo, hi in re.findall(r"\[(\d+)\.\.(\d+)\]", wire)]
        self.assertEqual(ranges, [(1, 10239), (10240, 12287), (12288, 14335), (14336, 16383)])
        history = clause(12, "Temporal contract & zero-VRAM reactive disambiguation")
        self.assertIn("piecewise-JND tone-compressed curve", history)
        self.assertIn("<=0.28%", history)
        clip = int(re.search(r">=(\d+) highlight clipping", history).group(1))
        self.assertEqual(clip, 1024)
        self.assertEqual([round(1023 * sqrt(v / (1 + v))) for v in (clip, 2 * clip)], [1023, 1023])

    def test_late_wall_and_masked_leaf(self):
        wire = clause(12, "F4 wire.")
        shift, end = map(int, re.search(r"key in (\d+)\.\.(\d+)", wire).groups())
        key_mask = (1 << (end - shift + 1)) - 1
        flags = sum(1 << int(bit) for bit in re.findall(r"BIT in bit (\d+)", wire))
        self.assertEqual(flags, 3 << 30)
        self.assertIn("entire packed word", clause(12, "F4 scene winner."))
        self.assertIn("nearest and nearest non-hair", clause(14, "M6 diagnostic only."))
        self.assertIn("canonical direct M7", clause(14, "S25 occlusion."))

        # One reverse-Z sample. Only the moving fringe carries both flags.
        # Each tuple holds depth, packed normal/key/flags and desktop velocity.
        eye = (2, 1 << shift | 11, 1)
        lid = (3, 2 << shift | 22, 1)
        fringe = (6, 3 << shift | 33 | flags, 5)
        wall = (8, 4 << shift | 44, 0)
        leaf = (9, 5 << shift | 55, -2)

        def resolve(early, late):
            winner = (0, 0, 0)
            for surface, covered in early + late:
                if covered and surface[0] > winner[0]:
                    winner = surface
            # Re-test even candidates behind the omitted hair for C6.
            crop = max(s for s, covered in early + late if covered and s != fringe)
            front = (winner[1] >> shift) & key_mask
            underlying = (crop[1] >> shift) & key_mask
            overlay = front == 3 and underlying == 1
            return winner, overlay

        blocked = []
        for closed in (False, True):
            early = [(eye, True), (lid, closed), (fringe, True)]
            # A wall behind the fringe can still be in front of the eye.
            between = (4, wall[1], wall[2])
            self.assertEqual(resolve(early, [(between, True)]), (fringe, False))
            for wall_present in (True, False):
                for covered in (False, True):
                    late = [(wall, wall_present), (leaf, covered)]
                    direct = sorted((s for s, hit in early + late if hit), reverse=True)
                    expected = leaf if covered else wall if wall_present else fringe
                    self.assertEqual(direct[0], expected)
                    overlay = expected == fringe and not closed
                    for order in (late, late[::-1]):
                        winner, through = resolve(early, order)
                        self.assertEqual((winner, through), (direct[0], overlay))
                        if expected != fringe:
                            self.assertEqual(winner[1] & flags, 0)
                            self.assertNotEqual(winner[2], fringe[2])
                    if wall_present and not covered:
                        # Identical M7 scene result, different M6 non-hair IDs.
                        chars = [s for s in direct if s in (fringe, eye, lid)]
                        blocked.append((direct[0], chars[0], chars[1]))
        self.assertEqual(blocked, [(wall, fringe, eye), (wall, fringe, lid)])

    def test_eye_winners_and_crop_coverage(self):
        # Same P03 winner, different C6 answers. Foreign hair remains a blocker.
        fringe = (7, "hair")
        eye = (7, "eye")
        for underneath in (eye, (7, "lid"), (8, "hair"), (8, "hand"), (0, "wall")):
            surfaces = [fringe, underneath, eye]
            self.assertEqual(surfaces[0], fringe)
            visible = next(s for s in surfaces if s != fringe)
            self.assertEqual(visible == eye, underneath == eye)
        crop = clause(12, "C6 crop backing.")
        inner, = re.findall(r"disjoint (\d+)×", crop)
        outer = int(re.search(r"(\d+)² R32Uint", crop)[1])
        inner = int(inner)
        guard = (outer - inner) // 2
        self.assertEqual(guard, 2)
        for span in (1, inner, inner+1, 2*inner-1, 385):
            pages = div_up(span, inner)
            out = []
            for i in range(pages):
                origin = inner*i - guard
                for x in range(origin+guard, min(span, origin+outer-guard)):
                    self.assertTrue(0 <= x-origin-2 <= x-origin+2 < outer)
                    out.append(x)
            self.assertEqual(out, list(range(span)))
        admission = clause(12, "C6 admission.")
        self.assertEqual(2*outer**2*4 + 2*16,
                         int(re.search(r"costs (\d+) B", admission)[1]))

    def test_signed_focus_dilation(self):
        proof = clause(12, "Conservative tile culling")
        tile = int(re.search(r"reduces (\d+)×2", proof)[1])
        self.assertEqual(3 * (3 * tile // 2), 72)
        for bad_tile in (0, -2, 1, 3, True):
            with self.assertRaises(ValueError):
                list(tiled_focus([0], 1, 1, bad_tile))
        for test_tile in (tile, 8):
            sx = 2 * test_tile
            for width, height in [(1, 1), (32, 7), (97, 65), (65, 1080), (101, 1081)]:
                image = [0] * (width * height)
                for k in [0, 30, 31, 32, 33, 63, 64, len(image) - 2]:
                    if 0 <= k < len(image) - 1:
                        image[k:k+2] = [-3, 7]
                result = list(tiled_focus(image, width, height, test_tile))
                self.assertEqual(len(result), div_up(width, sx) * div_up(height, sx))
                for x, y, near, far in result:
                    region = [sample
                              for j in range(max(0, sx*y - sx), min(height, sx*y + 2*sx))
                              for sample in image[j*width + max(0, sx*x - sx):
                                                  j*width + min(width, sx*x + 2*sx)]]
                    self.assertEqual((near, far), (min(region), max(region)))

    def test_exr_strips_cover_whole_blocks(self):
        row = clause(13, "Striped async readback")
        readings = re.findall(r"(\d+)-row \(([\d.]+) MiB", row)
        self.assertEqual(len(readings), 3)
        for (height, mib), block in zip(readings, (16, 32, 64)):
            height = int(height)
            self.assertEqual(height % block, 0)
            self.assertEqual(f"{3*3840*height*108/2**20:.3f}", mib)
            tail = 2160 % height
            self.assertEqual(tail, {16: 0, 32: 16, 64: 48}[block])
        # An exactly divisible frame can still split tiles in its interior.
        self.assertEqual(2160 % 48, 0)
        self.assertEqual(48 % 32, 16)

    def test_shutter_order(self):
        # The ordered rule and the numerical witnesses now have separate rows.
        self.assertIn("every serial addition", clause(13, "Ordered shutter accumulation"))
        example = clause(13, "Grouping can give")
        fixture = re.search(r"(\d+) and fifteen copies of 2⁻¹² \| Sum ([0-9.]+) \| "
                            r"Grouping can give ([0-9.]+)", example)
        self.assertIsNotNone(fixture, example)
        self.assertEqual(fixture[1], "4096")
        start, serial, grouped = map(float, fixture.groups())
        terms = [start] + [2**-12] * 15
        sums = []
        for order in (terms, reversed(terms)):
            total = f32(0)
            for value in order:
                total = f32(total + value)
            sums.append(total)
        self.assertEqual(sums, [serial, grouped])
        self.assertEqual(f32(start + 15 * 2**-12), grouped)  # one fused k * x
        self.assertEqual(serial, start)
        self.assertNotEqual(serial, grouped)

    def test_tap_upload_ring(self):
        ring = clause(13, "Bounded tap uploads")
        producer = clause(10, "quantized centerline strands").replace("*", "")
        size = int(re.search(r"(\d+) B DH slice with", producer)[1])
        self.assertEqual(size * 16, int(re.search(r"cost ([\d,]+) B", ring)[1].replace(",", "")))
        stride = div_up(size, 256) * 256
        cap = 128 * 1024 - 1
        self.assertEqual(cap // stride, int(re.search(r"max (\d+) slices/view", ring)[1]))
        self.assertLess(cap, 16 * size)
        self.assertEqual(16 * 16, 256)
        self.assertAlmostEqual((1 - 256 / (16 * size)) * 100, 99.8, places=1)
        self.assertIn("256 B", ring)
        self.assertIn("<=4 KiB", ring)
        self.assertIn("−99.8%", ring)
        self.assertIn("0 new SSBOs", ring)

    def test_shutter_endpoints_and_audio_tail(self):
        clock = clause(13, "Rational clock:")
        frames, samples = map(int, re.search(r"(\d+) frames (\d+) samples", clock).groups())
        self.assertEqual(frames, 7200 * 24000 // 1001)
        self.assertEqual(samples, frames * 48000 * 1001 // 24000)
        fixture = clause(13, "Canonical trajectory")
        lo, hi = map(Fraction, re.search(r"span ticks ([0-9.]+)–([0-9.]+)", fixture).groups())
        for n in range(1, 17):
            for frame in range(-3, 4):
                taps = [Fraction((4*n*frame + n + 2*i + 1)*60, 4*n*24) for i in range(n)]
                self.assertEqual(sum(taps) / n, Fraction(5*(2*frame + 1), 4))
                self.assertTrue(all(frame <= t * 24/60 < frame+1 for t in taps))
                if n == 8 and frame == 0:
                    self.assertEqual((taps[0], taps[-1]), (lo, hi))

    def test_cut_during_fast_owner_and_stem_range(self):
        control = clause(13, "Control boundaries.")
        cut = int(re.search(r"at sample (\d+)", control)[1])
        self.assertEqual(cut, 48000*1001 // 24000)
        # On the second of two owed ticks, crossing 1/200 reaches the cut.
        tick, offset = divmod(cut, 800)
        event = 800*tick + int(800*(Fraction(1, 2) + Fraction(1, 400)))
        self.assertEqual(offset, 402)
        self.assertEqual(event, cut)
        self.assertNotEqual(cut, (tick+1)*800)
        # Identical-source occurrences can be distinct at the same sample.
        # Process expiry before admission and cancel zero-duration starts.
        active, starts, stops = {7}, {8, 9}, {7, 9}
        naive = (active - stops) | starts
        admitted = (active - stops) | (starts - stops)
        self.assertEqual(admitted, {8})
        self.assertNotEqual(admitted, naive)
        # Nonempty sample intervals can collapse in both subtitle formats.
        for scale in (1000, 100):
            self.assertEqual(round(Fraction(cut*scale, 48000)),
                             round(Fraction((cut+1)*scale, 48000)))
        delivery = clause(13, "Delivery stems, captions")
        magnitude = Fraction(re.search(r"Opposing buses \+([0-9.]+)", delivery)[1])
        for bits in (16, 24):
            extent = 1 << (bits-1)
            stems = [round(v*extent) for v in (magnitude, -magnitude)]
            self.assertEqual(sum(stems), 0)
            self.assertTrue(all(v < -extent or v >= extent for v in stems))

    def test_pose_search_blocks_and_ties(self):
        layout = clause(16, "Index layout.")
        rows = 10 * 60 * 30
        boxes = div_up(rows, 16) + div_up(rows, 64)
        payload = rows * 16 + boxes * 32 + div_up(rows, 16) * 8
        self.assertEqual(payload, int(re.search(r"= (\d+) B before headers", layout)[1]))
        self.assertEqual(342 * 1024 - payload, int(re.search(r"have (\d+) B remaining", layout)[1]))
        self.assertEqual(rows % 64, 16)
        # Cluster order is reversed. The first source ordinal wins a tie even
        # when the best score first appears in the final partial block.
        components = [63] * rows
        components[0], components[-1] = -1, 1
        scores = [(value**2, i) for i, value in enumerate(components)]
        best = (float("inf"), rows)
        for first in reversed(range(0, rows, 64)):
            block = components[first:first + 64]
            closest = min(max(0, min(block)), max(block))
            if closest**2 > best[0]:
                continue
            best = min(best, min(scores[first:first + 64]))
        self.assertEqual(best, min(scores))
        # Phase-dependent penalties invalidate the smallest-prefix shortcut.
        phase = [(0.0, 2.0), (1.0, 0.0)]
        self.assertNotEqual(min(phase), min(phase, key=sum))
        # A common large suffix can round distinct prefixes to the same score.
        self.assertEqual(2.0**60 + 1, 2.0**60 + 2)

    def test_vfx_mesh_records(self):
        layout = clause(17, "particle rows for both worlds")
        legacy = 576 * 176
        spells, particles = re.findall(r"([0-9/]+) × \d+ B (?:spell|particle) rows", layout)
        sizes = [int(s) for s in spells.split("/")]
        counts = [int(n) for n in particles.split("/")]
        self.assertEqual(sizes[0] + counts[0], 576)
        packed = [s * 176 + n * 4 * 16 for s, n in zip(sizes, counts)]
        payload, saved = re.findall(r"(\d+\.\d+(?: / \d+\.\d+){3}) KiB", layout)
        for actual, expected in ((packed, payload), ([legacy-x for x in packed], saved)):
            self.assertEqual([x / 1024 for x in actual], list(map(float, expected.split("/"))))

    def test_conservative_tile_transmission(self):
        controls = clause(17, "q16 =")
        threshold = int(re.search(r"q16 = (\d+)", controls)[1])
        self.assertEqual(threshold, 65535 * 4 // 100)
        self.assertIn("255 − b_min_byte", clause(17, "Culling proof."))
        # Never understate surviving light. Floor rounding fails at this gate.
        t = 65535
        for b in [1, 2, 63, 124, 178, 204, 233, 254, 255]:
            bound = div_up(t * (255 - b), 255)
            exact = Fraction(t * (255 - b), 255)
            self.assertGreaterEqual(bound, exact)
            t = bound
        for t in range(threshold, 65536):
            for factor in (17, 128, 254):
                remaining = t * factor
                if remaining // 255 == threshold and remaining % 255:
                    self.assertGreater(div_up(remaining, 255), threshold)
                    return
        self.fail("missing below-threshold truncation witness")

    def test_vfx_tile_effective_opacity(self):
        threshold = int(re.search(r"q16 = (\d+)", clause(17, "q16 ="))[1])

        def upper(t, samples):
            # Each state includes coverage, opacity drive, fade and additive share.
            minimum = min((a * drive * fade * (1-k)
                           for a, drive, fade, k in samples), default=0)
            return div_up(t * (255 - int(255*minimum)), 255)

        half = Fraction(1, 2)
        # A black front layer with full mask coverage. Using mask alpha
        # would hide a unit rear light for every k, including pure additive.
        naive = div_up(65535 * (255-255), 255)
        self.assertLessEqual(naive, threshold)
        for k, expected in [(0, 0), (half, 32896), (1, 65535)]:
            bound = upper(65535, [(1, 1, 1, k)])
            self.assertEqual(bound, expected)
            self.assertGreaterEqual(bound, 65535*k)
            self.assertEqual(bound > threshold, k != 0)

        # Every reachable tap and drive must qualify. An unknown domain,
        # hole, zero fade or additive state contributes no occlusion.
        core = (1, 1, 1, 0)
        for state in [(0, 1, 1, 0), (1, 0, 1, 0), (1, 1, 0, 0), (1, 1, 1, 1)]:
            self.assertEqual(upper(4200, [core, state]), 4200)
        self.assertEqual(upper(4200, []), 4200)
        self.assertEqual(upper(65535, [core, (1, half, half, half)]), 224*257)
        # Rounding the minimum to nearest would spuriously cross the gate.
        fade = Fraction(491, 512)
        self.assertLessEqual((255-round(255*fade))*257, threshold)
        self.assertGreater(upper(65535, [core, (1, 1, fade, 0)]), threshold)

    def test_vfx_r8_blend_rounds(self):
        controls = clause(17, "q16 =")
        threshold = int(re.search(r"q16 = (\d+)", controls)[1])
        layers = int(re.search(r"K_max = ([\d /]+)", controls)[1].split("/")[-1])

        def stored(factors):
            code = 255
            for factor in factors:
                code = round(Fraction(code * factor, 255))
            return code

        # At the ML cap, even a ceiling at each q16 step misses the
        # accumulated rounding of an R8 attachment with b = 106/255.
        q16 = 65535
        for _ in range(layers):
            q16 = div_up(q16 * (255-106), 255)
        r8 = stored([255-106] * layers)
        self.assertEqual((q16, r8), (2609, 11))
        self.assertLessEqual(q16, threshold)
        self.assertGreater(257*r8, threshold)
        # A certified one-code error per blend suffices here.
        self.assertGreaterEqual(q16 + layers*257, r8*257)
        # Rounding in culling order can disagree with painter order.
        front = [12, 235, 243]
        self.assertLessEqual(stored(front)*257, threshold)
        self.assertGreater(stored(reversed(front))*257, threshold)

    def test_vfx_additive_mask_and_bloom(self):
        self.assertIn("1−T", clause(17, "Mask independence."))
        # A black additive over skin is indistinguishable from an empty
        # run in soft color and transmission. Its main-pass mask survives.
        def over_skin(samples):
            c, t, share = 0, 1, 0
            for light, a, fade, k in samples:
                b = a * fade * (1-k)
                c, t = light + (1-b)*c, (1-b)*t
                share = a + (1-a)*share
            # Exposed grey 2, world/skin thresholds 1/3 with 1/4 knees.
            # Both are outside the knees. Mix before Karis weighting.
            grey = c + 2*t
            bloom = share*max(0, grey-1) + (1-share)*max(0, grey-3)
            return (c, t), share, bloom

        empty = over_skin([])
        additive = over_skin([(0, 1, 1, 1)])
        self.assertEqual(empty, ((0, 1), 0, 0))
        self.assertEqual(additive, ((0, 1), 1, 1))
        self.assertEqual(over_skin([(0, 1, 0, 0)]), additive)
        # Four original mask samples, only one covered. Reconstructing
        # from 1-T would erase even the resolved quarter-share.
        samples = [additive, empty, empty, empty]
        self.assertEqual(sum(m for _, m, _ in samples)/4, 0.25)
        self.assertEqual(sum(1-t for (_, t), _, _ in samples)/4, 0)

    def test_world_layout_and_planar_pairs(self):
        budget = clause(39, "Final binding budget.")
        receiver = list(map(int, re.search(r"receiver Group 2 @([0-9/]+)", budget)[1].split("/")))
        # M6 terrain_fetch and foliage + grass_trail place unlike resource
        # types in 2..8. Reusing 4..6 is invalid on both pipelines.
        terrain = {2, 3, 4, 5, 6, 7, 8}
        field = {0, 1, 2, 3, 4, 5, 6, 7, 8}
        self.assertEqual(len(set(receiver)), 3)
        self.assertFalse(set(receiver) & (terrain | field))
        lifetime = clause(39, "Planar lifetime.")
        expected = re.search(r"pay ([0-9.]+) / ([0-9.]+) MiB", lifetime).groups()
        for (w, h), mib in zip([(2560, 1440), (1920, 1080)], expected):
            texels = div_up(w, 4) * div_up(h, 4)
            # Current and prior pairs of Rgba16Float color and Depth32Float depth.
            self.assertEqual(f"{2*texels*(8+4)/2**20:.3f}", mib)

    def test_water_and_mobile_post_views(self):
        water = clause(39, "Water views.")
        groups = re.findall(r"G([023]) @([0-9/]+)", water)
        self.assertEqual(groups, [("0", "5/6/12/15/17/23/29/32"), ("2", "1/2/4"),
                                  ("3", "0/1"), ("2", "6/7"), ("2", "8"), ("2", "9")])
        views = [(g, k) for g, keys in groups for k in keys.split("/")]
        self.assertEqual(len(set(views[:-1])), 16)
        self.assertEqual(len(set(views[:13])), 13)
        self.assertIn("vertex-only", water)
        # FM-04 eliminates G2 @10 slice-depth via sparse 64x36x33 RGBA16F residual (594.0 KiB = 608,256 B,
        # 33 prefix edges, nonnegative τ_total in alpha), retaining G0 @32 (WL8) at 16/16 direct,
        # 15/16 via G3 @0/1 Texture2DArray, and 10–11/16 full Texture2DArray (zero 17th view).
        variants = clause(39, "Water fog variants")
        self.assertEqual(64 * 36 * 33 * 8, 608256)
        self.assertIn("G0 @32", variants)
        self.assertIn("G2 @10", variants)
        self.assertIn("64×36×33", variants)
        self.assertIn("594.0 KiB", variants)
        self.assertIn("608256 B", variants)
        self.assertIn("τ_total", variants)
        self.assertIn("10–11/16", variants)
        self.assertIn("15/16", variants)
        self.assertIn("16/16", variants)
        shared = set(views[:-1])
        depth = ("2", "10")
        self.assertNotIn(depth, shared)
        self.assertEqual(len(shared | {depth}), 17)
        self.assertEqual(len(shared - {("2", "8")}), 15)
        inputs = clause(12, "Step `17D` ML — 1-MRT")
        self.assertIn("3/16 sampled textures", inputs)
        self.assertIn("canonical RGBA16F", inputs)
        self.assertIn("FM4 AOV tap", inputs)
        self.assertIn("omits both producer and sampled binding", clause(17, "Unifies arched"))
        mips = clause(12, "ML mip extents.")
        extents = [(640 >> i, 295 >> i) for i in range(4)]
        self.assertEqual(extents, [(int(w), int(h)) for w, h in re.findall(r"(\d+)×(\d+)", mips)])
        self.assertEqual(sum(w*h*4 for w, h in extents), int(re.search(r"or (\d+) B", mips)[1]))
        self.assertEqual([n*n*256//1024 for n in (16, 32)], [64, 256])

    def test_light_admission(self):
        doc = clause(39, "Transient light admission.")
        effect, total = [list(map(int, s.split("/"))) for s in re.findall(
            r"(\d+/\d+/\d+/\d+) (?:cap|respecting)", doc)]
        sizes = list(map(int, re.search(r"@1 ([\d /]+) B maximum", doc)[1].split("/")))
        self.assertEqual(sizes, [64*n for n in total])
        for transient, capacity in zip(effect, total):
            self.assertLessEqual(transient, capacity)
            reserved = capacity-transient+1
            combat = list(range(transient+1))
            world = list(range(transient+1, 2*transient+2))
            admitted = (combat+world)[:transient][:capacity-reserved]
            self.assertEqual(len(admitted), transient-1)
            self.assertLess(max(admitted), world[0])
        self.assertEqual(16*8*4, 512)

    def test_water_action_schema_and_owner(self):
        row = clause(39, "AQ1 water action v1.*")
        abi = clause(39, "Water adapter.")
        modes = clause(8, "Preserve [M6 TraversalMode]")
        for name in ("Swimming=3", "Diving=4"):
            self.assertIn(name, abi)
            self.assertIn(name, modes)
        self.assertIn("Climbing=1", modes)
        fields = re.findall(r"(\w+):u(\d+)", row)
        self.assertEqual(fields, [("generation", "32"), ("phase_step", "16"),
                                  ("subphase", "8"), ("flags", "8")])
        record = struct.Struct("<IHBB")
        self.assertEqual(record.size * 64, 512)
        self.assertEqual(record.size * 256 + 2048, 4096)
        self.assertIn("64 × 8 = 512 B", row)
        self.assertIn("256 × 8 + 2048 = 4096 B", row)
        for action in ("Idle=0", "UnderwaterDash=1", "WaterToLedgeClimb=2"):
            self.assertIn(action, row)
            self.assertIn(action, clause(8, "HI3 actions."))

        def valid(blob, mode, generation, duration=100):
            owner, step, phase, flags = record.unpack(blob)
            if mode not in (3, 4):
                return False  # water action decoder only
            if phase == 0:
                return blob == bytes(record.size)
            return (phase in (1, 2) and mode == {1: 4, 2: 3}[phase] and
                    owner == generation and flags == 0 and step < duration)

        dash = record.pack(23, 99, 1, 0)
        self.assertTrue(valid(dash, 4, 23))
        self.assertFalse(valid(dash, 4, 24))  # stale actor slot
        self.assertFalse(valid(dash, 3, 23))  # already surfaced
        self.assertTrue(valid(record.pack(23, 0, 2, 0), 3, 23))
        self.assertTrue(valid(bytes(8), 4, 23))
        for bad in (record.pack(23, 0, 0, 0), record.pack(23, 0, 1, 1),
                    record.pack(23, 100, 1, 0), record.pack(23, 0, 3, 0)):
            self.assertFalse(valid(bad, 4, 23))
        for mode in (0, 1, 2, 5, 9, 10, 11, 255):
            self.assertFalse(valid(dash, mode, 23))

    def test_immersion_and_single_press(self):
        # An intact sheet blocks new entry, but a covered diver stays wet.
        def eligible(mode, frozen, deep, supported, floor_room=True):
            return (deep and floor_room and
                    (mode in (3, 4) or (not frozen and not supported)))

        for mode in (9, 10):
            self.assertFalse(eligible(mode, True, True, True))
            self.assertFalse(eligible(mode, False, False, False))
            self.assertFalse(eligible(mode, False, True, False, False))
            self.assertTrue(eligible(mode, False, True, False))
        self.assertTrue(eligible(4, True, True, False))
        self.assertIn("No entry through intact ice", clause(39, "Forced immersion."))
        self.assertIn("press cannot mantle", clause(39, "Press arbitration."))

        def jump(state, press, carry):
            mode, cursor = state
            if not carry or press <= cursor:
                return state
            # Assume a reachable mantle with all ownership checks satisfied.
            return {4: 3, 3: 1}[mode], press

        paused = jump((4, 6), 7, False)
        self.assertEqual(paused, (4, 6))
        surfaced = jump(paused, 7, True)
        self.assertEqual(surfaced, (3, 7))
        self.assertEqual(jump(surfaced, 7, True), surfaced)
        self.assertEqual(jump(surfaced, 8, True), (1, 8))

    def test_flight_outruns_fine_gi(self):
        spec = clause(39, "*Row control.*")
        budget = int(re.search(r"(\d+) full X rows per plane", spec)[1])
        self.assertEqual(budget * 16, 192)
        # The canonical 16x8x16 cascade, then the legacy 16x6x16 fixture.
        for height, claim in ((8, r"touches (\d+) rows"), (6, r"has (\d+) versus")):
            rows = int(re.search(claim, spec)[1])
            self.assertEqual(rows, len({(y,z) for y in range(height) for z in range(16)}))
            frames = div_up(rows, budget)
            self.assertEqual(frames, {8: 11, 6: 8}[height])
            displacement = Fraction(150, 30) * frames
            self.assertIn(f" {displacement} m", spec)
            self.assertGreater(displacement, 16*4//2)

    def test_portal_depth_and_color_overlap(self):
        atlas = clause(12, "Portal depth.")
        charge = re.search(r"Charge ([0-9 /]+) 16 KiB pages", atlas)[1]
        pages = list(map(int, charge.split("/")))
        extents = [(int(w), int(h)) for w, h in re.findall(r"(\d+)×(\d+)", atlas)]
        # The clause repeats the ML extent for the color that matches the depth.
        self.assertEqual(extents, [(1280, 720), (960, 540), (800, 370), (640, 295), (640, 295)])
        extents.pop()
        self.assertEqual(pages, [div_up(w*h*4, 16384) for w, h in extents])
        # Every scene capture is Rgba16Float with Depth32Float, so the ML color
        # takes twice the logical bytes of its depth.
        w, h = extents[-1]
        color = w*h*8
        self.assertEqual((w*h*4, color), (755_200, 1_510_400))
        portal = clause(28, "One-hop view atlas (")
        for text in (atlas, portal):
            self.assertIn("Rgba16Float", text)
            self.assertIn(f"{color} B", text)
        rule = clause(17, "ML+Exp pooling and Rule 4.")
        # Retain separate logical and physical checks. The M5 survey
        # includes alignment/tiling that the plane dimensions cannot infer.
        survey = Path(__file__).resolve().parent / "metal" / "apple_m5.csv"
        with survey.open(encoding="utf-8", newline="") as data:
            depth, = (r for r in csv.DictReader(data) if r["id"] == "ml_portal_depth")
        self.assertEqual((depth["success"], depth["format"]), ("1", "Depth32Float"))
        self.assertEqual((int(depth["width"]), int(depth["height"])), extents[-1])
        self.assertEqual(int(depth["logical_bytes"]), extents[-1][0]*extents[-1][1]*4)
        physical = div_up(int(depth["allocated_bytes"]), 16384)
        self.assertGreater(physical, pages[-1])
        self.assertIn(f"{pages[-1]} logical pages {physical} in the M5 survey", rule)
        # Even with compatible M0, each additional simultaneous half-size
        # view would need its own stored color until the portal aperture draw.
        w, h = extents[-1]
        full = w*h*8
        for views in (1, 2, 8):
            full_views = full + (views-1)*full
            self.assertEqual(full_views, 1_510_400*views)
            # A single atlas can instead hold eight disjoint scaled tiles.
            tiles = [(i%4*w//4, i//4*h//2, (i%4+1)*w//4, (i//4+1)*h//2)
                     for i in range(views)]
            for i, (l, t, r, b) in enumerate(tiles):
                self.assertTrue(0 <= l < r <= w and 0 <= t < b <= h)
                for x, y, xx, yy in tiles[:i]:
                    self.assertTrue(xx <= l or x >= r or yy <= t or y >= b)

    def test_gi_full_row_packing(self):
        # GI1 v3 mobile 2x16x8x16 non-straddling 4x4x4 Morton bricks packed as 64x16x4
        # (16,384 B of texels a plane, 2 M5 pages a plane; retired for 16x8x32).
        spec = clause(39, "| Mobile packed |")
        width, height, depth = map(int, spec.split("|")[2].split("×"))
        self.assertEqual((width, height, depth), (64, 16, 4))
        self.assertEqual(width*4, 256)
        self.assertEqual(width*height*depth*4, 16_384)
        self.assertIn(f"x+16⌊z/{depth}⌋ 8c+y z mod {depth}", spec)

        def address(x, y, z):
            return x + 16*(z//depth), y, z%depth

        volume = {address(x, y, z): (x, y, z)
                  for z in range(16) for y in range(16) for x in range(16)}
        self.assertEqual(len(volume), 2*16*8*16)
        self.assertEqual(len(volume), width*height*depth)
        for x, y, z in volume.values():
            X, Y, Z = address(x, y, z)
            self.assertTrue(0 <= X < width and 0 <= Y < height and 0 <= Z < depth)
            # Hardware repeat on a packed row crosses into the wrong block
            # at every logical X wrap and every fourth physical Z slice.
            right = volume[(X+1)%width, Y, Z]
            back = volume[X, Y, (Z+1)%depth]
            self.assertEqual(right != ((x+1)%16, y, z), x == 15)
            self.assertEqual(back != (x, y, (z+1)%16), Z == depth-1)
            other_y = 8*(y//8) + (y+1)%8
            diagonal = (x+1)%16, other_y, (z+1)%16
            self.assertEqual(volume[address(*diagonal)], diagonal)

    def test_hi0_independent_backings(self):
        kib, page = 1024, 16384
        admission = clause(39, "Physical admission.")
        cap = int(re.search(r"separate (\d+) B reservation", admission)[1])
        self.assertEqual(div_up(cap, page)*page - cap, 5632)
        stop = clause(39, "pkg-hi0)")
        self.assertIn(f"> {cap} B outside Pool 5 or > 5632 B inside it", stop)
        # Count distinct sampled textures and capture targets, rounding
        # each independently. Only compatible ASTC layers share storage.
        inv = hi0_inventory()
        texture_pages = sum(div_up(n, page) for n in inv["all_textures"])
        self.assertEqual(texture_pages, 30)
        cpu = inv["host_arena"]
        buffers = inv["device_arena"]
        request = clause(39, "Device buffer, ten pages.")
        self.assertIn(f"Request {buffers} B", request)
        self.assertEqual(div_up(buffers+1, page), 10)
        self.assertEqual(div_up(160*kib+1, page), 11)
        total = page*(texture_pages + div_up(cpu, page) + div_up(buffers, page))
        gate = clause(39, "modeled total outside Pool 5")
        self.assertEqual(total, int(re.search(r"is (\d+) B", gate)[1]))
        self.assertEqual(cap - total, int(re.search(r"leaving (\d+) B", gate)[1]))
        # A separate page, or the unpacked two 48 KiB planes, breaks HI0.
        self.assertGreater(total + page, cap)
        self.assertEqual(total + 2*(48*kib - page), 47*page)

    def test_gi_and_probe_pitches(self):
        allocation = clause(39, "ML logical payload")
        physical = 2 * 6 * 16
        self.assertIn(f"{physical} rows per plane at 256 B", allocation)
        self.assertIn(f"{physical * 2 * 256 // 1024} KiB for two", allocation)
        self.assertIn(f"ML logical payload is {physical * 2 * 16 * 4 // 1024} KiB", allocation)
        totals = [int(n) for n in re.search(r"routes cost (\d+) (\d+) and (\d+) KiB", allocation).groups()]
        self.assertEqual([96+40, 48+40, 2*16+40], totals)
        self.assertEqual(physical // 16 * 2 * 256, 6 * 1024)
        transposed = 2 * 16 * 16 * 256
        self.assertIn(f"{transposed // 1024} KiB for both planes", allocation)
        self.assertIn(f"49 pages ({41*16384 + transposed} B)", allocation)
        views = clause(39, "Publish one conservative")
        self.assertIn("512 B in the frame lane", views)
        self.assertIn("6144 B in environment and effects", views)
        probes = clause(39, "Capture ledger.")
        face = sum((32 >> i)**2 * 4 for i in range(6))
        totals = [int(x) for x in re.search(r"Mobile levels .*occupy (\d+) / (\d+) B", probes).groups()]
        self.assertEqual([face * n * 6 for n in (6, 4)], totals)
        staging = 16 * 256
        capture = 32 * 32 * 8
        packed = 32 * 32 * 4
        self.assertEqual(div_up(totals[1], 1024) * 1024 + capture + packed + staging + 4096,
                         148 * 1024)


if __name__ == "__main__":
    unittest.main()
