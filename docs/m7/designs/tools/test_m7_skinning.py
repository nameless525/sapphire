"""CPU wire and history checks for the D4–D6 development contracts."""
import itertools
import math
from pathlib import Path
import random
import re
import struct
import sys
import unittest

if __package__:
    from .experiments import deformation as layout, pose
    from .test_m7_post import Center, Primary
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import deformation as layout, pose
    from test_m7_post import Center, Primary


BASE = Path(__file__).resolve().parents[1] / "subsystems" / "01-character-and-physics"
D4 = (BASE / "m7-d4-deformation.md").read_text(encoding="utf-8")
D5 = (BASE / "m7-d5-garments.md").read_text(encoding="utf-8")
D6 = (BASE / "m7-d6-face-skin-shadows.md").read_text(encoding="utf-8")


def fields(document, pattern):
    match = re.search(pattern, document)
    if not match:
        raise ValueError(f"Missing wire fields for {pattern}")
    return tuple(map(int, match.groups()))


def bits(words, at, width):
    """WGSL-compatible extraction without a 32-bit shift or speculative load."""
    lane, shift = divmod(at, 32)
    value = words[lane] >> shift
    if width > 32 - shift:
        value |= words[lane + 1] << (32 - shift)
    return value & ((1 << width) - 1)


def hamilton(values, total):
    if not 1 <= len(values) <= 4 or min(values) < 0 or sum(values) <= 0:
        raise ValueError("influences")
    values = list(values) + [0] * (4 - len(values))
    quotients, remainders = zip(*(divmod(v * total, sum(values)) for v in values))
    weights = list(quotients)
    for i in sorted(range(4), key=lambda i: -remainders[i])[:total - sum(weights)]:
        weights[i] += 1
    return sorted(weights, reverse=True)


def unpack_weights(word, widths, total):
    a, b, c, t = [bits([word], sum(widths[:i]), w) for i, w in enumerate(widths)]
    d = total - a - b - c
    if not a >= b >= c >= d >= 0:
        raise ValueError("noncanonical weights")
    return [a, b, c, d], t


def pack_velocity(delta, scale, widths, exponent_bits):
    if not all(map(math.isfinite, (*delta, scale))) or scale <= 0:
        raise ValueError("nonfinite or invalid scale")
    last = (1 << exponent_bits) - 1
    for e in range(last + 1):
        span = math.ldexp(scale, e - last)
        if max(map(abs, delta)) <= span:
            word = e << sum(widths)
            for i, w in enumerate(widths):
                q = round(delta[i] * ((1 << (w - 1)) - 1) / span)
                word |= (q % (1 << w)) << sum(widths[:i])
            return word
    raise ValueError("unfunded displacement")


class SkinningContract(unittest.TestCase):
    def test_paired_descriptor_and_typed_plane_extents(self):
        planes = layout._inputs(random.Random(17), 5, 2, 4, True, True)
        typed = [memoryview(p).cast("H") for p in planes]
        encoded = layout._store(typed, 2)
        self.assertEqual(encoded, layout._store(planes, 2))
        desc = layout._Descriptor(0, (4, 7, 10, 12), True)
        layout._verify_draw(memoryview(encoded).cast("I"), typed, desc)
        for base in (-4, 1, 4.0, False, layout.LIMIT // 4 - 12):
            bad = layout._Descriptor(base, tuple(base + w for w in desc.plane_words), True)
            with self.assertRaisesRegex(AssertionError, "descriptor domain"):
                layout._verify_draw(encoded, planes, bad)
        for missing in (b"", planes[0][:-1], planes[0] + b"x"):
            with self.assertRaisesRegex(AssertionError, "reference extent"):
                layout._verify_draw(encoded, [missing] + planes[1:], desc)
        with self.assertRaises(ValueError):
            layout._store([typed[0][::2]] + typed[1:], 2)

    def test_header_at_end_rejected_before_first_upload(self):
        pool = layout._Placement(True)
        pool.submit(random.Random(0), False)
        pool.retire(pool.reader)
        pool.data[pool.ranges[-1].start] ^= 1
        before = bytes(pool.data), pool.descriptors
        with self.assertRaisesRegex(AssertionError, "immutable header"):
            pool.submit(random.Random(1), True)
        self.assertEqual((pool.data, pool.descriptors), before)
        self.assertIsNone(pool.reader)

    def test_invalid_range_map_rejected_before_first_upload(self):
        ranges = layout._Placement(True).ranges
        last = ranges[-1]
        for name, bad in (
                ("alias", ranges[:1] * 2 + ranges[2:]),
                ("short", ranges[:-1] + (last._replace(end=last.end - 4),)),
                ("overrun", ranges[:-1] + (last._replace(end=last.end + 4),)),
                ("unaligned", ranges[:-1] + (last._replace(start=last.start + 4),)),
                ("missing", ranges[:-1])):
            with self.subTest(name=name):
                pool = layout._Placement(True)
                before = bytes(pool.data)
                pool.ranges = bad
                rng = random.Random(1)
                opening = rng.getstate()
                with self.assertRaisesRegex(AssertionError, "range"):
                    pool.submit(rng, False)
                self.assertEqual(rng.getstate(), opening)
                self.assertEqual(pool.data, before)
                self.assertFalse(pool.descriptors)
                self.assertIsNone(pool.reader)

    def test_raw_metric_sdf_derivative(self):
        # The residual slope and the analytic base must be restored before
        # applying inverse transpose. The stencil is anisotropic in metres.
        signs = [(1, 1, 1), (1, -1, -1), (-1, 1, -1), (-1, -1, 1)]
        step = [0.005, 0.003, 0.007]
        residual = [0.001 - 0.2 * sx * step[0] for sx, _, _ in signs]
        base = [1, 0, 0]
        g = [base[i] + sum(sign[i] * d for sign, d in zip(signs, residual)) / (4 * h)
             for i, h in enumerate(step)]
        for actual, expected in zip(g, (0.8, 0, 0)):
            self.assertAlmostEqual(actual, expected)
        d_mm, expected_mm = fields(D4, r"d = (\d+) mm. and .g = .*?yield (\d+) mm")
        for scale in (1, 2, -2):
            v = (g[0] / scale, g[1], g[2])
            self.assertAlmostEqual(d_mm / math.hypot(*v), expected_mm * abs(scale))
        self.assertNotEqual(d_mm / math.hypot(*[x / math.hypot(*g) for x in g]), expected_mm)

    def test_release_and_spike_boundaries(self):
        release = float(re.search(r"<([\d.]+)%` release stretch", D5).group(1))
        stop, = fields(D5, r"spike stop at .*?>(\d+)%` stretch")
        for value, passed, stopped in [(0.899, True, False), (0.9, False, False),
                                        (10, False, False), (10.001, False, True)]:
            self.assertEqual((value < release, value > stop), (passed, stopped))

    def test_react_drive_mapping(self):
        body = D6.split("pub struct ReactDrive {", 1)[1].split("}", 1)[0]
        scalars = re.findall(r"pub (\w+): f32", body)
        pairs = re.findall(r"\((\w+), (\w+)\)", D6.split("Words 0–5:", 1)[1].splitlines()[0])
        self.assertEqual(pairs[0], ("upper_flush", "joint_flush"))
        self.assertCountEqual([v for pair in pairs for v in pair],
                              scalars + ["head_ao"] + [f"crease{i}" for i in range(4)])
        self.assertNotIn("pub flush:", body)
        for upper, joint in ((1, 0), (0, 1), (0.125, 0.75)):
            word, = struct.unpack("<I", struct.pack("<ee", upper, joint))
            decoded = [struct.unpack("<e", struct.pack("<H", bits([word], off, 16)))[0]
                       for off in (0, 16)]
            self.assertEqual(decoded, [upper, joint])

    def test_scoped_mask_revoke_and_restore(self):
        # A stale saturated layer cannot be repaired by subtracting a mark.
        ordinary = ("actor#1", None)
        old, new = ("actor#1", "grant-1"), ("actor#1", "grant-2")
        checkpoint = [(ordinary, 0.625), (old, 0.875), (old, 0.25)]
        def rebuild(authorized, upload):
            merged = {}
            for scope, amount in checkpoint:
                if scope in authorized:
                    merged[scope] = min(1, merged.get(scope, 0) + amount)
            previous = {ordinary, old}
            if not upload:
                return 1 if previous <= authorized else 0
            return max(merged.values(), default=0)
        self.assertEqual(rebuild({ordinary, old}, True), 1)
        for authorized in ({ordinary}, {ordinary, new}):
            self.assertEqual(rebuild(authorized, False), 0)
            self.assertEqual(rebuild(authorized, True), 0.625)

    def test_load_sharing_includes_rigid_contacts(self):
        # Stable support identity deduplicates a repeated left knee.
        def pressure(supports):
            weights = dict(supports)
            return 60 * weights["left"] / sum(weights.values()) * 9.81 / (1000 * 0.01)
        pair = [("left", 1), ("right", 1)]
        self.assertAlmostEqual(pressure(pair), 29.43)
        self.assertEqual(pressure(pair), pressure(pair + [pair[0]]))
        self.assertAlmostEqual(pressure(pair + [("floor", 1)]), 19.62)

    def test_patch_readers_without_surface_stream(self):
        header, = fields(D4, r"SurfaceFrame. has a (\d+) B header")
        limit, stride = fields(D4, r"up to (\d+) × (\d+) B .Presser")
        span, = fields(D4, r"Reserve (\d+) B per full sample")
        self.assertEqual((header, stride, limit), (32, 32, 16))
        self.assertEqual(header + limit * stride, span)
        # G2 @0 fixed prefix, weights, shading, then two full packets.
        weights = bytes([0, 1, 127, 255, 128, 0])
        base = 12
        scene = bytearray(4 * base) + weights.ljust(16, b"\0")
        shading = len(scene) // 4
        scene.extend(struct.pack("<4h", 0, 32767, -385, 100) * len(weights))
        # G2 @2 changes backing for analytic patches. Only XYZ comes from Pool 1.
        source = 4
        pool = bytes(4 * source) + b"".join(
            struct.pack("<3f", 0, 0.125 * i, 0) for i in range(len(weights)))

        def packet(depths):
            if len(depths) > limit:
                raise ValueError("presser count")
            row = len(scene) // 16
            scene.extend(struct.pack("<4I2f2I", base, len(weights), len(depths),
                                     3, 0.025, 1.0, source, shading))
            for depth in depths:
                scene.extend(struct.pack("<8f", 0, 0, 0, 0, 0.02, 0.04, depth, 0))
            scene.extend(bytes((limit - len(depths)) * stride))
            return row

        held, current = packet([]), packet([0.01] * limit)
        self.assertEqual((current - held) * 16, span)
        with self.assertRaises(ValueError):
            packet([0.01] * (limit + 1))
        words = struct.unpack(f"<{len(scene) // 4}I", scene)

        def center_height(row, i):
            offset, n, count, revision = words[4 * row:4 * row + 4]
            if revision != 3 or count > limit or not 0 <= i < n:
                raise ValueError("patch index")
            src, attr = words[4 * row + 6:4 * row + 8]
            x, y, z = struct.unpack_from("<3f", pool, 4 * (src + 3 * i))
            self.assertEqual((x, z), (0, 0))
            self.assertEqual(struct.unpack_from("<2h", scene, 4 * (attr + 2 * i + 1)), (-385, 100))
            weight = bits(words, 32 * offset + 8 * i, 8) / 255
            depths = [struct.unpack_from("<f", scene, 16 * row + header + j * stride + 24)[0]
                      for j in range(count)]
            return y - weight * sum(d ** 4 for d in depths) ** 0.25

        for i, w in enumerate(weights):
            self.assertEqual(center_height(held, i), 0.125 * i)
            self.assertAlmostEqual(center_height(current, i), 0.125 * i - 0.02 * w / 255)
        for i in (-1, len(weights)):
            with self.assertRaises(ValueError):
                center_height(current, i)

    def test_patch_edge_refinement_and_saturation(self):
        depth, shoulder = fields(D4, r"flat = depth = (\d+) mm., .L = (\d+) mm")

        def sink(rho, count=1, maximum=35):
            if rho >= shoulder:
                return 0
            value = depth * (1 - (max(0, rho) / shoulder) ** 2) ** 2
            return min(maximum, value * count ** 0.25)

        def gap(a, b, t):
            return abs(sink(a + (b - a) * t) - ((1 - t) * sink(a) + t * sink(b)))

        self.assertAlmostEqual(gap(0, 30, 0.5), 2.8564453125)
        self.assertGreater(gap(0, 30, 0.5), 2)
        self.assertLess(max(gap(a, a + 15, i / 100)
                            for a in (0, 15) for i in range(101)), 2)
        self.assertAlmostEqual(sink(0, 2) / depth, 2 ** 0.25)
        self.assertEqual(sink(0, 2, 21), 21)
        self.assertEqual(sink(shoulder), 0)

    def test_nine_source_sets_cover_all_cut_ranges(self):
        # Half-open source spans. Reuse of an asset never aliases actor outputs.
        count, size, duplicates, shared = fields(
            D4.replace(",", "").replace("`", ""), r"(\d+) × (\d+) − (\d+) × (\d+) vertices")
        core = (count * size - duplicates * shared) * 16
        self.assertEqual(core, 6_028_800)
        # A colossus appended to the core. It fits the current ML Pool 1 spare, not the retired one.
        self.assertEqual(24_576 * 16 - 192_704, 200_512)
        self.assertEqual((8_388_608 - 7_854_400) - 24_576 * 16, 140_992)
        self.assertIn("`+534,208 B` adversarial spare with `+140,992 B` remaining", D4)
        spans = [(0, "A", 0, 24000), (1, "B", 0, 24000), (2, "C", 0, 24576)]
        spans.extend((actor, source, 0, 8000)
                     for actor, source in enumerate("DEFGDE", start=3))
        blocks, n, narrow = fields(
            D4.replace(",", ""), r"(\d+) × (\d+) = (\d+)` narrow corners")
        for actor, source in enumerate("AB"):
            start = 24000
            for _ in range(blocks):
                spans.append((actor, source, start, n))
                start += n
            self.assertEqual(start, 24000 + shared + 416)
            self.assertEqual(start - 24000, narrow)
        for actor in range(9, 60):
            start = 24576
            lengths = [1344]
            if 9 <= actor <= 45:
                lengths.append(1344)
            if actor == 46:
                lengths.append(1712)
            for n in lengths:
                spans.append((actor, "C", start, n))
                start += n
        spans.extend([(9, "H", 0, size), (10, "I", 0, size)])
        self.assertEqual(set(x[0] for x in spans), set(range(60)))
        self.assertEqual(set(x[1] for x in spans), set("ABCDEFGHI"))
        self.assertEqual(len(spans), 128)
        self.assertEqual(sorted(x[-1] for x in spans[9:-2]), [1344] * 116 + [1712])
        self.assertTrue(all(0 <= start < start + n <= size for _, _, start, n in spans))
        self.assertEqual(sum(x[-1] for x in spans), 374_192)
        self.assertEqual(sum(x[-1] for x in spans[:-2]), 278_192)
        self.assertEqual(sum(x[-1] for x in spans[:3]), 72_576)

    def test_post_face_pair_lock(self):
        limit, = fields(D6, r"error_B ≤ min\((\d+) mm")

        def endpoint(angle):
            theta = math.radians(angle)
            return (50 * math.cos(theta), 50 * math.sin(theta))

        gap = math.dist(endpoint(0), endpoint(10))
        self.assertAlmostEqual(gap, 8.72, places=2)
        self.assertGreater(gap, limit)
        # A half edit appears safe until both partners' remaining errors are charged.
        half_gap = math.dist(endpoint(0), endpoint(5))
        self.assertLess(half_gap + 0.4, limit)
        self.assertGreater(half_gap + 2 * 0.4, limit)
        self.assertGreater(math.dist(endpoint(-5), endpoint(5)), limit)

    def test_rigid_transform_components_cross_words(self):
        q, t = fields(D4, r"Rigid16 stores three biased q(\d+) fields,.*?biased t(\d+) fields")
        widths = [q, q, q, 2, t, t, t, 3]
        self.assertEqual(sum(widths), 128)
        rng = random.Random(44)
        for _ in range(256):
            # Largest code in each signed field is reserved.
            values = [rng.randrange((1 << w) - 1) for w in widths]
            values[3] = rng.randrange(4)
            values[-1] = 0
            packed = sum(value << sum(widths[:i]) for i, value in enumerate(values))
            words = struct.unpack("<4I", packed.to_bytes(16, "little"))
            offsets = [0, 20, 40, 60, 62, 83, 104, 125]
            self.assertEqual([bits(words, offset, width)
                              for offset, width in zip(offsets, widths)], values)

    def test_weight_residual_and_tuple(self):
        # Canonical SkinWord4V2 (S = 510 ML / S = 2040 Desktop-MH, superseding retired S = 511):
        ml_widths = fields(D4, r"\[q0:(\d+) \| q1:(\d+) \| q2:(\d+) \| tuple_idx:(\d+)\]")
        ml_total, = fields(D4, r"q3 = (\d+) - q0 - q1 - q2")
        self.assertEqual(ml_widths, (9, 8, 8, 7))
        self.assertEqual(sum(ml_widths), 32)
        self.assertEqual(1 << ml_widths[3], 128)
        self.assertEqual(ml_total, 510)
        for values in itertools.product(range(8), repeat=4):
            if not any(values):
                continue
            q = hamilton(values, ml_total)
            self.assertLessEqual(q[1], 255)
            self.assertLessEqual(q[2], 170)
            for t in (0, 63, 127):
                word = q[0] | q[1] << 9 | q[2] << 17 | t << 25
                self.assertEqual(unpack_weights(word, ml_widths, ml_total), (q, t))
        # Exact lossless M6 byte-weight migration: w << 1 has zero residue across all compositions.
        for a, b, c, d in ((255, 0, 0, 0), (128, 127, 0, 0), (85, 85, 85, 0), (64, 64, 64, 63)):
            q = [a << 1, b << 1, c << 1, d << 1]
            word = q[0] | q[1] << 9 | q[2] << 17 | (127 << 25)
            self.assertEqual(unpack_weights(word, ml_widths, ml_total), (q, 127))
            self.assertEqual([x >> 1 for x in q], [a, b, c, d])
        for word in (0, 510 | 1 << 9, 254 | 255 << 9, 511):
            with self.assertRaises(ValueError):
                unpack_weights(word, ml_widths, ml_total)

        # Canonical Desktop/MH SkinWord4V2 (S = 2040 = 8 * 255, [q0:11 | q1:10 | q2:10 | flag:1]):
        dt_widths = fields(D4, r"\[q0:(\d+) \| q1:(\d+) \| q2:(\d+) \| flag:(\d+)\]")
        dt_total, = fields(D4, r"S = (\d+) = 8 × 255")
        self.assertEqual(dt_widths, (11, 10, 10, 1))
        self.assertEqual(sum(dt_widths), 32)
        self.assertEqual(dt_total, 2040)
        for flag in (0, 1):
            q = [1024, 512, 504, 0]
            word = q[0] | q[1] << 11 | q[2] << 21 | flag << 31
            self.assertEqual(unpack_weights(word, dt_widths, dt_total), (q, flag))
        for word in (0, 2040 | 1 << 11, 1019 | 1020 << 11, 2041):
            with self.assertRaises(ValueError):
                unpack_weights(word, dt_widths, dt_total)

    def test_l6_v41_tier_split_planar6_and_cartesian_morphs(self):
        # Verify L6 v4.1 tier-split outputs (ML SkinnedPlanar6 + DT/MH SkinnedVtx12) and
        # RomFacialMorphSlab v2 4-byte-aligned Cartesian normal deltas are canonical in D4.
        self.assertIn("L6 v4.1", D4)
        self.assertIn("SkinnedPlanar6", D4)
        self.assertIn("RomFacialMorphSlab v2", D4)
        self.assertIn("Wendland", D4)
        # ML Pool 2 usable = 208 * 16 KiB = 3,407,872 B; retired 12 B ML overflows, 6 B planar fits.
        ml_usable = 208 * 16_384
        self.assertGreater(374_192 * 12, ml_usable)
        self.assertLess(374_192 * 6, ml_usable)

    def test_velocity_round_trip_and_no_clamping(self):
        e, *widths = fields(D4, r"E(\d+)S(\d+)S(\d+)S(\d+)")
        self.assertEqual(sum(widths) + e, 16)
        rng = random.Random(403)
        for exponent in range(8):
            s = 2.0 ** (exponent - 7)
            for _ in range(100):
                delta = (rng.choice([-s, s]), rng.uniform(-s, s), rng.uniform(-s, s))
                word = pack_velocity(delta, 1, widths, e)
                self.assertEqual(word >> 13, exponent)
                for v, offset, maximum in zip(delta, [0, 4, 9], [7, 15, 7]):
                    code = word >> offset & (2 * maximum + 1)
                    q = code if code <= maximum else code - 2 * maximum - 2
                    self.assertLessEqual(abs(q), maximum)
                    self.assertLessEqual(abs(q * s / maximum - v), s / (2 * maximum))
        self.assertEqual(pack_velocity((0, 0, 0), 0.05, widths, e), 0)
        for value in (math.nextafter(1.0, 2.0), -1.1, math.inf, math.nan):
            with self.assertRaises(ValueError):
                pack_velocity((0, value, 0), 1, widths, e)

    def test_position_coverage_and_wide_word_crossing(self):
        narrow = fields(D4, r"OutPos. \((\d+)/(\d+)/(\d+) unsigned bits")
        wide = fields(D4, r"(\d+)/(\d+)/(\d+) unsigned bits, explicit extent")
        self.assertEqual(sum(narrow), 32)
        self.assertLess(min((2 ** w - 1) / 4096 for w in narrow), 0.25)
        self.assertEqual(sum(wide), 64)
        self.assertLessEqual(max(40000 / (2 ** w - 1) for w in wide), 0.0191)
        for xyz in itertools.product(*[(0, 1, (1 << w) - 1) for w in wide]):
            words = struct.unpack("<II", struct.pack("<Q", xyz[0] | xyz[1] << 21 | xyz[2] << 42))
            self.assertEqual(tuple(bits(words, sum(wide[:i]), w) for i, w in enumerate(wide)), xyz)

    def test_partial_ping_pong_requires_range_owner(self):
        # Only limb A is dirty. The old back half of B still contains an older pose.
        front, back = [10, 20], [1, 2]
        back[0] = 11
        expected = [(11, 10), (20, 20)]
        self.assertNotEqual(list(zip(back, front)), expected)
        selected = [(back[i] if dirty else front[i], front[i])
                    for i, dirty in enumerate([True, False])]
        self.assertEqual(selected, expected)
        # Without separate selectors every member needs a fresh writer.
        back[1] = front[1]
        self.assertEqual(list(zip(back, front)), expected)

    def test_unpresented_writer_and_view_history(self):
        a, b, c, motion = fields(
            D4, r"present A at (\d+) px, submit B at (\d+) px.*?present C at (\d+) px\. Require (\d+) px")
        self.assertEqual((a, b, c, motion), (0, 4, 8, 8))
        # Here B is known unpresented. Delayed feedback is covered in test_m7_post.
        for submitted in (("cmd_A",), ("cmd_A", "cmd_B")):
            with self.subTest(submitted=submitted):
                # Plane references are (physical half, allocation generation).
                first, rejected, replacement = (0, 1), (1, 1), (1, 2)
                planes = [(1, a), None]
                accepted = {"game": (first, 0), "preview": (first, 12)}
                leases = {}

                def write(ref, x):
                    half, generation = ref
                    held = {slot for slot, _ in accepted.values()}
                    for readers in leases.values():
                        held.update(readers)
                    if any(slot == half for slot, _ in held):
                        raise BufferError("still referenced")
                    planes[half] = generation, x

                def position(ref):
                    half, generation = ref
                    resident, x = planes[half]
                    if resident != generation:
                        raise BufferError("stale generation")
                    return x

                def draw(view, ref, camera, command):
                    previous, old_camera = accepted[view]
                    flow = position(ref) + camera - position(previous) - old_camera
                    leases[ref, command] = {previous, ref}
                    return flow

                write(rejected, b)  # ordered cmd_A write survives an abort
                for command in submitted:
                    draw("game", rejected, 2, command)
                self.assertEqual(accepted["game"], (first, 0))
                for command in submitted:
                    with self.assertRaises(BufferError):
                        write(replacement, c)
                    del leases[rejected, command]
                self.assertEqual(draw("game", rejected, 0, "retry"), b - a)
                del leases[rejected, "retry"]
                write(replacement, c)
                with self.assertRaises(BufferError):
                    draw("game", rejected, 0, "stale")
                self.assertEqual(draw("game", replacement, 0, "cmd_A"), motion)
                leases.pop((rejected, "cmd_A"), None)  # late retirement of B
                with self.assertRaises(BufferError):
                    write((1, 3), b)
                draw("game", replacement, 0, "cmd_B")
                accepted["game"] = replacement, 0  # confirmed C
                del leases[replacement, "cmd_A"]
                del leases[replacement, "cmd_B"]
                self.assertEqual(draw("game", replacement, 12, "pan"), 12)
                del leases[replacement, "pan"]
                # The preview still holds half 0 after every fence has retired.
                with self.assertRaises(BufferError):
                    write((0, 2), c)
                self.assertEqual(draw("preview", replacement, 12, "tap"), motion)
                self.assertEqual(accepted["preview"], (first, 12))

    def test_settled_upload_cannot_choose_the_display_predecessor(self):
        game = Primary(Center((1, 1, "game", 1), 0, 0., 1., 0., None))
        preview = Primary(Center((1, 1, "preview", 1), 0, 0., 1., 0., None))
        words = pose._DirtyWords(1)
        data = [(0, 4, 0)]
        words.mark(0)
        self.assertEqual(words.flush(data, 1), [(0, [(0, 4, 0)])])
        lost = (1, 1, "game", 2)
        self.assertEqual(game.select_and_present(lost, 4, .1, None), 4)
        self.assertTrue(game.receipt(lost, "lost"))
        # The renderer owns B and has already settled its instance bytes.
        self.assertEqual(words.flush(data, 1), [(0, [(4, 4, 0)])])
        self.assertEqual(words.flush(data, 1), [])
        data[0] = (4, 8, 0)
        words.mark(0)
        [(base, [(old, current, _)])] = words.flush(data, 1)
        self.assertEqual((base, current - old), (0, 4))
        shown = (1, 1, "game", 3)
        self.assertEqual(game.select_and_present(shown, current, .2, None), 8)
        self.assertTrue(game.receipt(shown, "shown"))
        self.assertEqual(words.flush(data, 1), [(0, [(8, 8, 0)])])
        # Same local geometry. Game pans by three pixels, preview stays fixed.
        self.assertEqual(game.select_and_present((1, 1, "game", 4), current + 3, .3, None), 3)
        self.assertEqual(preview.select_and_present((1, 1, "preview", 2), current, .3, None), 8)

    def test_dormant_preview_allows_game_progress_and_retry(self):
        a, _, c, _ = fields(
            D4, r"present A at (\d+) px, submit B at (\d+) px.*?present C at (\d+) px\. Require (\d+) px")
        d, game_flow, preview_flow = fields(
            D4, r"Test D at (\d+) px.*?game motion of (\d+) px and preview motion of (\d+) px")
        self.assertEqual((d, game_flow, preview_flow), (12, 4, 12))
        # Identical palette translations, distinct immutable displacement inputs.
        # Both views share the current sample and keep their cameras fixed.
        packets = {"A": (1, 0, a), "C": (2, 0, c), "D": (3, 0, d)}
        for preview_on_loss in (False, True):
            with self.subTest(preview_on_loss=preview_on_loss):
                accepted = {"preview": "A", "game": "C"}
                planes = [("A", a), ("C", c)]
                held = {}
                readers = set()

                def transfer(key, packet):
                    if packets[key] != packet:
                        raise ValueError("replay generation or displacement mismatch")
                    held[key] = packet

                def write(half, key):
                    old = planes[half][0]
                    if readers or (old in accepted.values() and old not in held):
                        raise BufferError("live plane or no exact replay")
                    _, palette, displacement = packets[key] if key == "D" else held[key]
                    planes[half] = key, palette + displacement

                def draw(view, lease):
                    current, previous = planes
                    self.assertEqual((current[0], previous[0]), ("D", accepted[view]))
                    readers.add(lease)
                    return current[1] - previous[1]

                with self.assertRaises(ValueError):
                    transfer("A", (2, 0, a))
                with self.assertRaises(BufferError):
                    write(0, "D")
                transfer("A", packets["A"])
                transfer("C", packets["C"])
                write(0, "D")
                self.assertEqual(draw("game", "motion"), game_flow)
                self.assertEqual(draw("game", "late"), game_flow)
                readers.remove("motion")
                with self.assertRaises(BufferError):
                    write(1, "A")
                readers.remove("late")
                if preview_on_loss:
                    write(1, "A")
                    self.assertEqual(draw("preview", "tap"), preview_flow)
                    with self.assertRaises(BufferError):
                        write(1, "C")
                    readers.remove("tap")

                # D was submitted but reported lost. Keep D in half 0. Its
                # resident predecessor may now be A instead of C.
                self.assertEqual(accepted, {"preview": "A", "game": "C"})
                if planes[1][0] != accepted["game"]:
                    write(1, accepted["game"])
                self.assertEqual(draw("game", "retry"), game_flow)
                readers.remove("retry")
                accepted["game"] = "D"
                write(1, "A")
                self.assertEqual(draw("preview", "later"), preview_flow)
                readers.remove("later")
                self.assertEqual(accepted, {"preview": "A", "game": "D"})

    def test_ml_velocity_retry_with_different_predecessors(self):
        # One physical velocity plane, two immutable display records. Use exact
        # projections to separate history mistakes from quantization error.
        e, *widths = fields(D4, r"E(\d+)S(\d+)S(\d+)S(\d+)")
        scale = 15 / 256
        def encode(current, previous):
            return pack_velocity((0, (current - previous) / 256, 0), scale, widths, e)

        def flow(word):
            exponent, y = word >> 13, bits([word], 4, 5)
            return (y - 32 if y >= 16 else y) * math.ldexp(scale, exponent - 7) / 15 * 256

        class Plane:
            # The simulation sees which writes happened, the renderer does not.
            def __init__(self):
                self.words = [(8, 0), encode(8, 0)]
                self.writer = (8, 0)
                self.pending = None

            def issue(self, key, previous, writes=None):
                if self.pending:
                    raise BufferError("unretired attempt")
                target = [(12, previous), encode(12, previous)]
                self.pending = key
                self.writer = target[0] if writes is None else None
                for i in (range(2) if writes is None else writes):
                    self.words[i] = target[i]

            def draw(self, previous):
                if self.writer != (12, previous):
                    raise BufferError("no proven writer for this view")
                descriptor, word = self.words
                if descriptor != self.writer:
                    raise AssertionError("stale descriptor")
                return flow(word)

            def retire(self, key):
                if key == self.pending:
                    self.pending = None

        for writes in (None, (), (0,), (1,), (0, 1)):
            with self.subTest(writes=writes):
                game = Primary(Center((1, 1, "game", 3), 8, 0., 1., 0., None))
                preview = Primary(Center((1, 1, "preview", 1), 0, 0., 1., 0., None))
                first, retry = (1, 1, "game", 4), (1, 1, "game", 5)
                tap = (1, 1, "preview", 2)
                plane = Plane()
                plane.issue(first, game.accepted.px, writes)
                plane.retire(game.accepted.key)  # previous attempt's fence
                with self.assertRaises(BufferError):
                    plane.issue(tap, preview.accepted.px)
                if writes is None:
                    self.assertEqual(plane.words[1], (6 << 13) | (8 << 4))
                    self.assertEqual(game.select_and_present(first, 12, .1, None), plane.draw(8))
                    self.assertTrue(game.receipt(first, "lost"))
                    plane.retire(first)
                    plane.issue(tap, preview.accepted.px)
                    self.assertEqual(plane.words[1], (7 << 13) | (12 << 4))
                    self.assertEqual(plane.draw(0), 12)
                    plane.retire(tap)
                else:
                    # Unknown submit before present. Even both writes landing
                    # cannot prove the resident generation to the renderer.
                    self.assertFalse(game.receipt(first, "shown"))
                    with self.assertRaises(BufferError):
                        plane.draw(8)
                    plane.retire(first)  # independent proof of retirement
                self.assertEqual((game.accepted.px, preview.accepted.px), (8, 0))
                with self.assertRaises(BufferError):
                    plane.draw(8)
                plane.issue(retry, game.accepted.px)
                self.assertEqual(game.select_and_present(retry, 12, .2, None), plane.draw(8))
                self.assertEqual(plane.draw(8), 4)
                self.assertFalse(game.receipt(first, "shown"))
                self.assertTrue(game.receipt(retry, "shown"))
                self.assertEqual(flow(encode(12, preview.accepted.px)), 12)
                self.assertEqual((game.accepted.px, preview.accepted.px), (12, 0))

    def test_concurrent_history_lower_bounds(self):
        section = D4.split("**Pool 2 limits for concurrent histories.**")[1].split("\n")[0]
        section = section.replace(",", "").replace("`", "")
        desktop, mh = fields(section, r"over usable by (\d+) B and (\d+) B respectively")
        for n, limit, deficit in ((8 * 120_000 + 53 * 23_424 + 23_528, 46, desktop),
                                  (6 * 48_000 + 56 * 8_000, 16, mh)):
            count, stride, extra = fields(section, rf"({n}) × (\d+) = (\d+) B")
            self.assertEqual((stride, extra), (6, count * 6))
            self.assertEqual(n * 18 + extra - (limit << 20), deficit)
            self.assertGreater(deficit, 0)
        count, pairs, stride, extra, deficit = fields(
            section, r"\((\d+) − (\d+)\) × (\d+) = (\d+) B over usable by (\d+) B")
        self.assertEqual((count, pairs, stride), (374_192, 16_000, 2))
        self.assertEqual(extra, (count - pairs) * stride)
        self.assertEqual(3_390_040 + extra - 208 * 16_384, deficit)
        self.assertGreater(deficit, 0)

    def test_concurrent_velocity_requires_whole_compatible_ranges(self):
        pool = layout._Placement(True)
        # The default contiguous header layout has no alternate plane pointer.
        # Find the cost of duplicating one smooth range and then a second.
        smooth = [r for r in pool.ranges if r.n == 1344]
        self.assertEqual(len(smooth), 116)
        spare = layout.LIMIT - pool.reserved
        for count, expected in ((1, 7064), (2, -3704)):
            copies = sum(r.end - r.start for r in smooth[:count])
            self.assertEqual(spare - copies, expected)
            self.assertEqual(copies, count * (16 + 1344 * 8))
            # Just the velocity bytes would make both look admissible.
            self.assertGreater(spare - count * 1344 * 2, 0)

    def test_lost_predecessor_requires_rebuild_or_spatial(self):
        # ML has one current output. Failed B may overwrite A while the held
        # inputs remain in a separate generation. Never borrow B or a stale ID.
        accepted = (1, "A")
        for backing, replay, expected in (
            ({accepted: 0}, {}, 8), ({(1, "B"): 4}, {accepted: 0}, 8),
            ({(1, "B"): 4}, {}, None), ({(2, "A"): 0}, {}, None),
        ):
            held = backing.get(accepted, replay.get(accepted))
            flow = None if held is None else 8 - held
            self.assertEqual(flow, expected)
        # A held packet + submitted B + retry C exceed the ordinary pair.
        span, = fields(D4, r"Reserve (\d+) B per full sample")
        pair, = fields(D4.replace(",", ""), r"(\d+) B for current and held full samples")
        self.assertEqual(3 * span - pair, 544)

    def test_pressure_table_needs_per_edge_ramps(self):
        widths = fields(D5, r"lo:(\d+).*?hi:(\d+).*?demand:(\d+).*?ramp:(\d+).*?0:(\d+)")
        self.assertEqual(sum(widths), 32)
        region, = fields(D5, r"Charge up to (\d+) B per region")
        self.assertEqual(region, 4 * (2 + 8 + 4))

        def pressure(u, word):
            lo, hi, demand, ramp = [bits([word], sum(widths[:i]), w)
                                    for i, w in enumerate(widths[:4])]
            edge = min(u - lo, hi - u)
            if edge < 0:
                return 0
            x = min(edge / ramp, 1) if ramp else 1
            return demand * x * x * (3 - 2 * x)

        # Both points are in the first 1/32 band. One constant byte would be wrong.
        layers = [0x060C1400, 0x000A1E04]
        self.assertEqual(sum(pressure(3, w) for w in layers), 6)
        self.assertEqual(sum(pressure(6, w) for w in layers), 22)
        self.assertEqual(sum(pressure(26, w) for w in layers), 10)

    def test_zone_boundaries_and_rank_before_bin(self):
        count, width = fields(D6.replace("`", ""), r"(\d+) × (\d+)-bit logical proxy IDs")
        ids = [(31 - i) % 32 for i in range(count)]
        words = struct.unpack("<4I", sum(v << (i * width) for i, v in enumerate(ids)).to_bytes(16, "little"))
        self.assertEqual([bits(words, i * width, width) for i in range(count)], ids)
        self.assertEqual(6 * count * 4 + 16, 592)
        selected = [0, 2, 31, 32, 33, 63, 64, 74, 95, 96, 126, 127]
        mask = sum(1 << i for i in selected)
        for i in selected:
            # An isolated candidate in a bin can have any rank in the original mask.
            prefix = mask & ((1 << i) - 1)
            self.assertEqual(bin(prefix).count("1"), selected.index(i))
            self.assertEqual(bin(prefix & (1 << i)).count("1"), 0)


if __name__ == "__main__":
    unittest.main()
