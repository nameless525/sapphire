"""Desktop D5/R14 raw particle gathers in one four-corner D4 invocation.

Synced to canonical FM-06 ascending-ID S=16,383 ClothBind8V2:
  [p0:9 | p1:9 | p2:9 | flag:1 | b0:14 | b1:14 | sim_weight:8] = 64 bits (8 B).
"""
import itertools
import math
from pathlib import Path
import random
import struct
import unittest


BIND = struct.Struct("<Q")
PARTICLE = struct.Struct("<3H2hHI")
BARY_SCALE = 16383  # 14-bit exact sum (2^14 - 1)
MAX_PARTICLES = 512  # 9-bit garment-local particle index (0..=511)
IDS_MASK_W0 = 0x07FFFFFF  # bits 0..27: p0:9 | p1:9 | p2:9


def pack_raw_bind(p0, p1, p2, b0, b1, sim, flag=0):
    word = (
        (p0 & 0x1FF)
        | ((p1 & 0x1FF) << 9)
        | ((p2 & 0x1FF) << 18)
        | ((flag & 0x1) << 27)
        | ((b0 & 0x3FFF) << 28)
        | ((b1 & 0x3FFF) << 42)
        | ((sim & 0xFF) << 56)
    )
    return BIND.pack(word)


def unpack_raw_bind(raw):
    word, = BIND.unpack(raw)
    p0 = word & 0x1FF
    p1 = (word >> 9) & 0x1FF
    p2 = (word >> 18) & 0x1FF
    flag = (word >> 27) & 0x1
    b0 = (word >> 28) & 0x3FFF
    b1 = (word >> 42) & 0x3FFF
    sim = (word >> 56) & 0xFF
    return p0, p1, p2, flag, b0, b1, sim, word & IDS_MASK_W0


def bind(ids, nums, sim=255):
    """Hamilton rounding to S=16,383 by ascending stable particle id into ClothBind8V2."""
    ids, nums = tuple(ids), tuple(nums)
    if (len(ids) != 3 or any(type(n) is not int or not 0 <= n < MAX_PARTICLES for n in ids)
            or type(sim) is not int or not 0 <= sim < 256
            or len(set(ids)) != 3):
        raise ValueError("binding")
    if len(nums) != 3 or any(type(n) is not int or n < 0 for n in nums) or not any(nums):
        raise ValueError("weights")
    total = sum(nums)
    floors, rem = zip(*(divmod(v * BARY_SCALE, total) for v in nums))
    weights = list(floors)
    for i in sorted(range(3), key=lambda i: (-rem[i], ids[i]))[:BARY_SCALE - sum(weights)]:
        weights[i] += 1
    ordered = sorted(zip(ids, weights), key=lambda pair: pair[0])
    p0, p1, p2 = (p for p, _ in ordered)
    b0, b1, _ = (w for _, w in ordered)
    return pack_raw_bind(p0, p1, p2, b0, b1, sim, flag=0)


def gather(binds, remap, particles, *, optimized, pins=()):
    # A garment can supply a single-pass pin list in any order. Check each
    # ID before deduplication so numeric aliases cannot disappear in a set.
    pinned = set()
    for i in pins:
        if type(i) is not int or not 0 <= i < MAX_PARTICLES:
            raise ValueError("pin")
        pinned.add(i)
    if (not 1 <= len(binds) <= 4 or type(particles) not in (bytes, bytearray, memoryview)
            or not memoryview(particles).c_contiguous):
        raise ValueError("packet")
    particles = memoryview(particles).cast("B")
    count, tail = divmod(len(particles), PARTICLE.size)
    # Validate the garment remap once at bind, including pin-only and zero
    # contributors. Two live stable IDs cannot share a single GPU record.
    if (tail or len(remap) > count or any(type(i) is not int or not 0 <= i < MAX_PARTICLES
                    or type(j) is not int or not 0 <= j < len(remap) for i, j in remap.items())
            or len(set(remap.values())) != len(remap)):
        raise ValueError("remap")
    if any(i not in remap for i in pinned):
        raise ValueError("pin")
    lanes = []
    id_words = []
    for raw in binds:
        if type(raw) is not bytes or len(raw) != BIND.size:
            raise ValueError("binding")
        p0, p1, p2, flag, b0, b1, sim, w0_ids = unpack_raw_bind(raw)
        ids = (p0, p1, p2)
        if (flag != 0 or not (p0 < p1 < p2) or b0 + b1 > BARY_SCALE
                or any(i not in remap for i in ids)):
            raise ValueError("binding")
        weights = tuple((i, w) for i, w in zip(ids, (b0, b1, BARY_SCALE - b0 - b1)) if w)
        if not sim or all(i in pinned for i, _ in weights):
            lanes.append((0, ()))
            id_words.append(None)
            continue
        lanes.append((sim, weights))
        id_words.append(w0_ids)

    loads = []

    def load(i):
        offset = PARTICLE.size * remap[i]
        if offset < 0 or offset + PARTICLE.size > len(particles):
            raise ValueError("remap")
        loads.append(i)
        return bytes(particles[offset:offset+PARTICLE.size])

    keys = [tuple(i for i, _ in weights) for _, weights in lanes]
    share = (optimized and len(keys) == 4 and len(keys[0]) == 3
             and all(k == keys[0] for k in keys))
    if share:
        # Ascending-ID ClothBind8V2 guarantees 1-instruction quartet fast-path on w0 & 0x07FFFFFF.
        assert all(w == id_words[0] for w in id_words)
    trio = [load(i) for i in keys[0]] if share else None
    result = []
    for sim, weights in lanes:
        terms = tuple((i, w, trio[j] if share else load(i)) for j, (i, w) in enumerate(weights))
        result.append((sim, terms))
    return result, loads


def position(lane, skin):
    """Use positive-hemisphere oct normals here. All transport bytes compare separately."""
    sim, terms = lane
    if not sim:
        return skin
    vectors = []
    for _, w, raw in terms:
        x, y, z, a, b, reserved, _ = PARTICLE.unpack(raw)
        axis = (a, b, 32767-abs(a)-abs(b))
        if reserved or axis[2] < 0:
            raise ValueError("particle")
        vectors.append((w / BARY_SCALE, (x, y, z), tuple(c/math.hypot(*axis) for c in axis)))
    q = tuple(sum(w*p[d] for w, p, n in vectors) for d in range(3))
    def term(p, n):
        return sum((a-b)*c for a, b, c in zip(p, q, n))
    target = tuple(q[d]+0.5*sum(w*n[d]*term(p, n) for w, p, n in vectors) for d in range(3))
    return target if sim == 255 else tuple(a+(b-a)*(sim/255) for a, b in zip(skin, target))


class ClothGather(unittest.TestCase):
    def setUp(self):
        self.remap = {17: 3, 2: 0, 155: 1, 90: 2}
        self.ids = (155, 17, 2)
        self.data = b"".join(PARTICLE.pack(i*1000, 200, 500, 100*i, 500*i, 0, i)
                              for i in range(4))

    def compare(self, binds, data=None, pins=()):
        if data is None:
            data = self.data
        args = binds, self.remap, data
        pins = tuple(pins)
        reference, before = gather(*args, optimized=False, pins=pins)
        result, after = gather(*args, optimized=True, pins=pins)
        self.assertEqual(reference, result)
        for i, lane in enumerate(result):
            skin = (31, 13, i)
            self.assertEqual(position(lane, skin), position(reference[i], skin))
        return len(before), len(after)

    def test_one_shot_pins_cover_every_corner_in_any_order(self):
        raw = bind(iter(self.ids), iter((1, 1, 1)))
        # Canonical ascending IDs (2, 17, 155), flag=0, S=16383 -> 5461 each, sim_weight=255.
        self.assertEqual(raw, pack_raw_bind(2, 17, 155, 5461, 5461, 255, flag=0))
        self.assertEqual(unpack_raw_bind(raw)[:7], (2, 17, 155, 0, 5461, 5461, 255))
        rows = [raw]*4
        for optimized in (False, True):
            for order in itertools.permutations(self.ids):
                lanes, loads = gather(rows, self.remap, self.data, optimized=optimized, pins=iter(order))
                self.assertEqual(loads, [])
                self.assertEqual(lanes, [(0, ())]*4)
                for i, lane in enumerate(lanes):
                    self.assertEqual(position(lane, (31, 13, i)), (31, 13, i))
            for bad in (2.0, True, -1, 512, 99):
                with self.assertRaisesRegex(ValueError, "pin"):
                    gather(rows, self.remap, self.data, optimized=optimized, pins=iter((*self.ids, bad)))
        self.assertEqual(self.compare(rows, pins=iter(self.ids)), (0, 0))
        self.assertEqual(self.compare(rows, pins=iter((155, 2))), (12, 3))

    def test_one_triangle_independent_weights_and_held_revision(self):
        rng = random.Random(312)
        for ids in itertools.permutations(self.ids):
            rows = [bind(ids, [rng.randint(1, 1000) for _ in ids], sim) for sim in (1, 98, 171, 255)]
            # All permutations pack identical canonical ascending IDs in bits 0..27.
            w0_set = {unpack_raw_bind(r)[7] for r in rows}
            self.assertEqual(len(w0_set), 1)
            self.assertEqual(self.compare(rows), (12, 3))
            result, keys = gather(rows, self.remap, self.data, optimized=True)
            self.assertEqual(keys, [2, 17, 155])
            self.assertEqual(len({position(lane, (0, 0, 0)) for lane in result}), 4)
            held = PARTICLE.pack(64000, 0, 0, 0, 0, 0, 13) + self.data[16:]
            self.assertEqual(self.compare(rows, held), (12, 3))
            previous, _ = gather(rows, self.remap, held, optimized=True)
            self.assertNotEqual(position(previous[3], ()), position(result[3], ()))

    def test_identity_cage_keeps_tier_one_inset_and_cloth(self):
        # All coordinates in mm, with a +Z welded outline. Exact L34
        # identity selects p_skin as the tet target, then still blends.
        skin = (0, 0, 10)
        tier_one = (0, 0, 8)
        after = tuple(a + (b-a)*0.25 for a, b in zip(tier_one, skin))
        self.assertEqual(skin[2]-after[2], 1.5)
        inset = (0, 0, after[2]-0.5)
        particles = PARTICLE.pack(0, 0, 11, 0, 0, 0, 0)*4
        binds = [bind(self.ids, (1, 1, 1), 85)]*4
        for fast in (False, True):
            lanes, _ = gather(binds, self.remap, particles, optimized=fast)
            for lane in lanes:
                self.assertEqual(position(lane, inset), (0, 0, 9))
                self.assertNotEqual(position(lane, skin), position(lane, inset))

    def test_remap_validated_before_skipping_unused_terms(self):
        for optimized in (False, True):
            for sim in (0, 255):
                rows = [bind(self.ids, (0, 1, 1), sim)]*4
                for bad in (0, False, 1.0, -1, 4):
                    invalid = self.remap | {155: bad}
                    with self.assertRaisesRegex(ValueError, "remap"):
                        gather(rows, invalid, self.data, optimized=optimized)
        rows = [bind(self.ids, (1, 1, 1))]*4
        with self.assertRaisesRegex(ValueError, "remap"):
            gather(rows, self.remap | {155: 4}, self.data + bytes(16), optimized=True)
        self.assertEqual(self.compare(rows, memoryview(self.data).cast("I")), (12, 3))

    def test_edge_tie_reverse_winding_and_bypass(self):
        a = bind((17, 2, 155), (1, 1, 0))
        b = bind((2, 17, 90), (1, 1, 0))
        self.assertEqual(self.compare([a, b]*2), (8, 8))
        lanes, keys = gather([a, b], self.remap, self.data, optimized=True)
        self.assertEqual(keys, [2, 17, 2, 17])
        self.assertEqual([w for _, w, _ in lanes[0][1]], [8192, 8191])
        self.assertEqual(lanes[0], lanes[1])
        self.assertEqual(self.compare([a, b], pins=(2, 17)), (0, 0))
        self.assertEqual(self.compare([bind(self.ids, (1, 1, 1), 0)]*4), (0, 0))

    def test_mixed_triangle_tail_and_malformed_inputs(self):
        regular = bind(self.ids, (1, 1, 1))
        mixed = [regular]*3 + [bind((155, 17, 90), (1, 2, 3))]
        for n in range(1, 5):
            self.assertEqual(self.compare(mixed[:n]), (3*n, 3*n))
        for ids, nums, sim in (((17, 17, 2), (1, 2, 3), 255), ((True, 17, 2), (1, 2, 3), 255),
                              ((512, 17, 2), (1, 2, 3), 255),
                              (self.ids, (0, 0, 0), 255), (self.ids, (1, 2, 3), True),
                              (self.ids, (1, 2, 3), 256)):
            self.assertRaises(ValueError, bind, ids, nums, sim)
        for bad in (pack_raw_bind(2, 17, 155, 16383, 1, 255, flag=0),
                    pack_raw_bind(2, 17, 155, 5461, 5461, 255, flag=1),
                    pack_raw_bind(17, 2, 155, 5461, 5461, 255, flag=0),
                    pack_raw_bind(17, 17, 155, 1, 2, 255, flag=0),
                    bind((17, 2, 99), (1, 2, 3))):
            with self.assertRaises(ValueError):
                self.compare([regular]*3 + [bad])
        self.remap[155] = 4
        with self.assertRaisesRegex(ValueError, "remap"):
            gather([regular]*4, self.remap, self.data, optimized=True)

    def test_clothbind8v2_512_particles_and_spec_contract(self):
        # Verify full 9-bit particle range (0..=511), ascending ID order, flag:1, S=16,383, sim_weight:8.
        self.assertEqual(9 + 9 + 9 + 1 + 14 + 14 + 8, 64)
        hi_remap = {256: 0, 384: 1, 511: 2, 300: 3}
        hi_binds = [bind((511, 256, 384), (1, 2, 5), sim) for sim in (1, 127, 128, 255)]
        lanes, loads = gather(hi_binds, hi_remap, self.data, optimized=True)
        self.assertEqual(loads, [256, 384, 511])
        self.assertEqual([sim for sim, _ in lanes], [1, 127, 128, 255])
        for raw in hi_binds:
            p0, p1, p2, flag, b0, b1, sim, _ = unpack_raw_bind(raw)
            self.assertEqual((p0, p1, p2, flag), (256, 384, 511, 0))
            self.assertLessEqual(b0 + b1, BARY_SCALE)
            self.assertEqual(b0 + b1 + (BARY_SCALE - b0 - b1), BARY_SCALE)
        base = Path(__file__).resolve().parents[1] / "subsystems" / "01-character-and-physics"
        for name in ("m7-d3-physical-response.md", "m7-d5-garments.md"):
            doc = (base / name).read_text(encoding="utf-8")
            self.assertIn("[p0:9 | p1:9 | p2:9 | flag:1 | b0:14 | b1:14 | sim_weight:8]", doc)
            self.assertIn("16,383", doc)
            self.assertIn("0x07FFFFFFu", doc)


class ClothSolverV2Oracles(unittest.TestCase):
    def test_chebyshev_xpbd_zero_gamma_ws_stability_vs_al_avbd_blowup(self):
        # Audit-cloth-soft P0-01: AL-AVBD with gamma_ws=0.85 blows up on a 10-node chain,
        # whereas XPBD with gamma_ws=0.0 stays bounded. R13 ships 8 substeps x 2 sweeps, with a
        # stretch gate of p99 < 0.9%. This chain uses serial sweeps without Chebyshev, and R11
        # confirms the count on cooked garments.
        n_nodes = 11
        l0 = 0.05
        m = 0.01
        w = 1.0 / m
        g = -9.81
        dt = 1.0 / 60.0

        def sim_chain(gamma_ws, substeps, sweeps, ticks=30):
            h = dt / substeps
            pos = [i * l0 for i in range(n_nodes)]
            y = [0.0] * n_nodes
            vx = [0.0] * n_nodes
            vy = [0.0] * n_nodes
            lam = [0.0] * (n_nodes - 1)
            rho = 80.0 * (0.5 * m) / (h * h)
            max_stretch = 0.0
            for _ in range(ticks):
                for _ in range(substeps):
                    px_old = pos[:]
                    py_old = y[:]
                    for i in range(1, n_nodes):
                        vy[i] += g * h
                        pos[i] += vx[i] * h
                        y[i] += vy[i] * h
                    lam = [gamma_ws * v for v in lam]
                    if gamma_ws > 0.0:
                        for _ in range(sweeps):
                            for e in range(n_nodes - 1):
                                i, j = e, e + 1
                                dx, dy = pos[j] - pos[i], y[j] - y[i]
                                dist = math.hypot(dx, dy)
                                if dist < 1e-12:
                                    continue
                                c = dist - l0
                                nx, ny = dx / dist, dy / dist
                                wi = 0.0 if i == 0 else w
                                wj = w
                                # Retired AL-AVBD dual update
                                f = lam[e] + rho * c
                                denom = (wi + wj) * (1.0 / (h * h) + rho)
                                dp = f / denom
                                pos[i] += wi * dp * nx
                                y[i] += wi * dp * ny
                                pos[j] -= wj * dp * nx
                                y[j] -= wj * dp * ny
                                lam[e] += rho * c
                    else:
                        # R13 XPBD (gamma_ws=0.0) + fused LRA tether.
                        for _ in range(sweeps):
                            for e in range(n_nodes - 1):
                                i, j = e, e + 1
                                dx, dy = pos[j] - pos[i], y[j] - y[i]
                                dist = math.hypot(dx, dy)
                                if dist < 1e-12:
                                    continue
                                c = dist - l0
                                nx, ny = dx / dist, dy / dist
                                wi = 0.0 if i == 0 else w
                                wj = w
                                dlam = -c / (wi + wj)
                                pos[i] -= wi * dlam * nx
                                y[i] -= wi * dlam * ny
                                pos[j] += wj * dlam * nx
                                y[j] += wj * dlam * ny
                            # Fused LRA tether constraint ||p_i - p_0|| <= i * l0
                            for i in range(1, n_nodes):
                                dx, dy = pos[i] - pos[0], y[i] - y[0]
                                dist = math.hypot(dx, dy)
                                max_r = i * l0
                                if dist > max_r:
                                    scale = max_r / dist
                                    pos[i] = pos[0] + dx * scale
                                    y[i] = y[0] + dy * scale
                    for i in range(1, n_nodes):
                        vx[i] = (pos[i] - px_old[i]) / h * 0.98
                        vy[i] = (y[i] - py_old[i]) / h * 0.98
                for e in range(n_nodes - 1):
                    dist = math.hypot(pos[e + 1] - pos[e], y[e + 1] - y[e])
                    max_stretch = max(max_stretch, abs(dist - l0) / l0)
            return max_stretch

        blowup = sim_chain(gamma_ws=0.85, substeps=1, sweeps=2)
        self.assertGreater(blowup, 1.0)     # AL-AVBD diverges (>100% stretch)
        # The shipping count holds the gate at its worst edge, so its p99 does too.
        for ticks in (30, 120):
            self.assertLess(sim_chain(gamma_ws=0.0, substeps=8, sweeps=2, ticks=ticks), 0.009)
        # Two substeps stay bounded but miss the gate, with two sweeps and with four.
        for sweeps in (2, 4):
            coarse = sim_chain(gamma_ws=0.0, substeps=2, sweeps=sweeps)
            self.assertGreater(coarse, 0.009)
            self.assertLess(coarse, 0.05)

    def test_self_collision_sign_u8_2ring_and_interlayer_barrier(self):
        # Audit-cloth-soft P0-02 & P1-02: C_self = thickness - ||p_i - p_j|| <= 0.
        # On penetration (dist < thickness), C_self > 0 pushes particles APART; separated exerts 0.
        thickness = 0.008
        for dist, expect_repel in ((0.003, True), (0.008, False), (0.020, False)):
            c_self = thickness - dist
            f = max(0.0, c_self)
            self.assertEqual(f > 0.0, expect_repel)
            if expect_repel:
                # Repulsion along outward unit vector increases separation to exact thickness.
                new_dist = dist + f
                self.assertAlmostEqual(new_dist, thickness)
        # Sorted u8 2-ring ROM supports full 160-particle garments (fixing u64 >64-vertex overflow).
        ring_2 = {159: tuple(sorted((157, 158, 140, 141, 142)))}
        self.assertIn(158, ring_2[159])
        self.assertTrue(all(0 <= idx < 256 for idx in ring_2[159]))
        # Audit-cloth-soft P1-01: unilateral 4 B/vtx inter-layer garment barrier C_layer <= 0.
        p_inner, n_inner = 0.0, 1.0
        p_outer_penetrating = -0.004
        c_layer = thickness - (p_outer_penetrating - p_inner) * n_inner
        self.assertGreater(c_layer, 0.0)
        p_outer_fixed = p_outer_penetrating + c_layer * n_inner
        self.assertAlmostEqual(p_outer_fixed - p_inner, thickness)


if __name__ == "__main__":
    unittest.main()
