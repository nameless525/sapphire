"""Executable boundary checks for D21–25. No engine or timing assumptions."""
from collections import deque
from copy import deepcopy
from decimal import Decimal, localcontext
from fractions import Fraction
from functools import cmp_to_key
from heapq import heapify, heappop, heappush
from math import ceil, exp, sqrt
from pathlib import Path
from random import Random
import re
import struct
import sys
import unittest

if __package__:
    from .experiments import world
    from .test_m7_frontier_mask import cases as transit_cases
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import world
    from test_m7_frontier_mask import cases as transit_cases


def design(index):
    directory = Path(__file__).resolve().parents[1] / "subsystems" / "03-living-world"
    (path,) = directory.glob(f"m7-d{index}-*.md")
    return path.read_text(encoding="utf-8").replace(",", "")


def fields(description):
    """Measure the declared LE fields, never the host struct layout."""
    widths = {"u8": 1, "u16": 2, "u32": 4, "u64": 8}
    return sum(widths[k] * int(n or "1") for k, n in
               re.findall(r":\[?(u\d+)(?:;(\d+)\])?", description))


def sigmoid_table():
    with localcontext() as ctx:
        ctx.prec = 60
        p = [1 / (1 + (-Decimal(i) * 3 / 8).exp()) for i in range(33)]
        values = [round(y * (1 << 24)) for y in p]
        slopes = [round(y * (1 - y) * 3 / 8 * (1 << 16)) for y in p]
        return values, slopes


def sigmoid_q16(x, values, slopes):
    if x < 0:
        return 65536 - sigmoid_q16(-x, values, slopes)
    if x >= 12 * 65536:
        return 65536
    width = 24576
    k, r = divmod(x, width)
    # Four cubic Hermite basis terms over a common denominator.
    l = width - r
    num = (values[k] * (width + 2 * r) * l * l
           + values[k + 1] * (width + 2 * l) * r * r
           + 256 * (slopes[k] * r * l * l - slopes[k + 1] * l * r * r))
    return (num + 128 * width**3) // (256 * width**3)


def nomination(gap, rate, key):
    # Scalar fixtures use an integer tie rank. Integrated events carry
    # (phase, realm, kernel, stable ID, sequence) in the same comparison.
    # D28 limits time_scale_q16 to 365x. Global time uses 1x.
    if (type(gap) is not int or abs(gap) >= 1 << 128
            or type(rate) is not int or not 0 <= rate <= 365 * 65536
            or not (type(key) is int or (type(key) is tuple and len(key) == 5
                                         and all(type(k) is int for k in key)))):
        raise ValueError("invalid crossing input")
    if gap <= 0:
        return (0, 0, 0, 1, key)
    if rate == 0:
        return None
    q, a = divmod(gap, rate)
    return (q + bool(a), q, a, rate, key)


def compare_crossings(lhs, rhs):
    _, q, a, rate, key = lhs
    _, p, b, other_rate, other_key = rhs
    if type(key) is not type(other_key):
        raise ValueError("mixed tie key formats")
    return (q - p or a * other_rate - b * rate or (key > other_key) - (key < other_key))


class RouteWindow:
    """Scalar WS2 oracle. Only logical continuation fields survive a slice."""

    def __init__(self, arcs, target, deadline, retries):
        self.arcs = arcs
        self.target = target
        self.deadline = deadline
        self.retries = retries
        self.tick = 0
        self.blocked = set()
        self.outgoing = {}
        undirected = {}
        for i, (u, v, _) in enumerate(arcs):
            self.outgoing.setdefault(u, []).append(i)
            undirected.setdefault(u, set()).add(v)
            undirected.setdefault(v, set()).add(u)
        # Include even those arcs that have never been open.
        self.component = {0}
        pending = [0]
        while pending:
            for v in undirected.get(pending.pop(), set()) - self.component:
                self.component.add(v)
                pending.append(v)
        self.restart()

    def restart(self):
        self.labels = {0: (0, 0, 0)}
        self.settled = set()
        self.current = None
        self.result = None

    def search(self):
        frontier = [(*value, node) for node, value in self.labels.items()
                    if node not in self.settled]
        heapify(frontier)
        inspected = extracted = 0
        while max(inspected, extracted) < 1800:
            if self.current is None:
                if not frontier:
                    self.result = "Unreachable"
                    return
                cost, hops, first, u = heappop(frontier)
                if u in self.settled:
                    continue
                extracted += 1
                self.settled.add(u)
                if u == self.target:
                    self.result = self.labels[u]
                    return
                self.current = u, 0
                if extracted == 1800:
                    break
            u, offset = self.current
            edges = self.outgoing.get(u, ())
            if offset == len(edges):
                self.current = None
                continue
            i = edges[offset]
            self.current = u, offset + 1
            inspected += 1
            if i in self.blocked:
                continue
            _, v, weight = self.arcs[i]
            cost, hops, first = self.labels[u]
            new = (cost + weight, hops + 1, first if hops else i)
            if v not in self.labels or new < self.labels[v]:
                self.labels[v] = new
                heappush(frontier, (*new, v))

    def advance(self, toggles=()):
        self.tick += 1
        self.blocked.symmetric_difference_update(toggles)
        if self.tick > 1 and any(self.arcs[i][0] in self.component for i in toggles):
            if self.retries == 0:
                return "Expired"
            self.retries -= 1
            self.restart()
        if self.result is None:
            self.search()
        if self.tick == self.deadline:
            return self.result or "Expired"
        return "Pending"


FACT_LOW = (1 << 29) - 1
PRESENT = 1 << 29
REVOKED = 1 << 31
MAX_GEN = (1 << 35) - 1
HIGH_GEN_MASK = (1 << 19) - 1


def require_fact(identity, slots):
    """Decode only native D23 48-bit FactIds ([zero:16 | gen:35 | slot:13])."""
    if not (0 <= identity < (1 << 48) and 0 < identity >> 13 <= MAX_GEN
            and identity & 8191 < slots):
        raise ValueError("invalid fact identity")
    return identity


def checked_fact_column(links, high_bytes, bindings, slots, roots=False):
    """Check untrusted u32 links + u24 (3 B LE) high-19-bit companions against owners."""
    if len(high_bytes) != 3 * len(links) or len(bindings) != len(links):
        raise ValueError("companion count")
    ids = []
    for i, (word, binding) in enumerate(zip(links, bindings)):
        high = int.from_bytes(high_bytes[3 * i:3 * i + 3], "little")
        if not word and not high and binding is None:
            ids.append(None)
            continue
        if high > HIGH_GEN_MASK:
            raise ValueError("invalid high generation bits")
        if not word & PRESENT or word & (1 << 30) or word & REVOKED and not roots:
            raise ValueError("invalid link flags")
        identity = require_fact((high << 29) | (word & FACT_LOW), slots)
        if identity != binding:
            raise ValueError("stale or misordered link")
        ids.append(identity)
    return ids


class GovernorContracts(unittest.TestCase):
    def test_sculpt_source_layouts(self):
        doc = design(22)
        position = struct.Struct("<3HBB")
        normals = struct.Struct("<4h")
        mobile = struct.Struct("<3Hbb")
        point = (300, 64000, 521)
        face = 173
        joints = bytes(range(8))
        aux = bytes(range(8, 16))
        ml = mobile.pack(*point, -35, 99)
        wide = position.pack(*point, face, 0) + normals.pack(-3, 7, 9, 11)
        for n in (500, 2000):
            self.assertIn(str(n * len(ml)), doc)
            self.assertIn(str(n * len(wide)), doc)
        self.assertEqual(len(ml + aux), 16)
        self.assertEqual(len(wide + joints), 24)
        original = position.pack(4, 5, 6, face, 0) + bytes(normals.size) + joints
        dirty = bytearray(original)
        dirty[:8] = position.pack(*point, dirty[6], 0)
        dirty[8:16] = normals.pack(-3, 7, 9, 11)
        self.assertEqual(dirty, wide + joints)
        # A mobile update corrupts the wide face field and leaves both normals stale.
        wrong = ml + original[8:]
        self.assertNotEqual(wrong[6:8], dirty[6:8])
        self.assertNotEqual(wrong[8:16], dirty[8:16])

    def test_welded_face_lock(self):
        # Planar ZX restriction of the shortest-arc quaternion at canonical +Z.
        # Rotations preserve the independent split angles of the artist normals.
        def rotation(gradient, strength):
            if not gradient or not strength:
                return 1
            e = gradient / abs(gradient)
            if 1 + e.real <= 2**-20:
                return 1
            arc = (1 + e) / abs(1 + e)
            weighted = (1 - strength) + strength * arc
            return (weighted / abs(weighted))**2

        twins = [complex(sqrt(3) / 2, sign / 2) for sign in (-1, 1)]
        for target in (0, 1, -1, 1j, -1j):
            for strength in (0, .25, .5, 1):
                turn = rotation(target, strength)
                self.assertAlmostEqual(abs(turn), 1)
                self.assertAlmostEqual(abs(turn * twins[0] - turn * twins[1]), 1)
                if not strength or target in (0, 1, -1):
                    self.assertEqual(turn, 1)
                elif strength == 1:
                    self.assertAlmostEqual(turn, target)
        bad = [rotation(n.conjugate(), 1) for n in twins]
        self.assertAlmostEqual(abs(bad[0] - bad[1]), 1)

    def test_route_publication_under_churn(self):
        chain = [(u, u + 1, 1) for u in range(1801)]
        arcs = chain + [(1802, 1803, 1)]
        window = RouteWindow(arcs, 1801, 12, 0)
        self.assertEqual(window.advance([1801]), "Pending")
        self.assertIsNone(window.result)
        restored = deepcopy(window)
        for route in (window, restored):
            self.assertEqual(route.advance([1801]), "Pending")
            self.assertEqual(route.result, (1801, 1801, 0))
            for _ in range(9):
                self.assertEqual(route.advance([1801]), "Pending")
        self.assertEqual(window.advance([1801]), (1801, 1801, 0))
        # A final-step relevant edit invalidates even a completed search.
        self.assertEqual(restored.advance([1800]), "Expired")
        # A dormant one-way bridge makes the other road relevant.
        joined = RouteWindow(arcs + [(1802, 0, 1)], 1801, 12, 1)
        self.assertEqual(joined.advance([1801, 1802]), "Pending")
        self.assertEqual(joined.advance([1801]), "Pending")
        self.assertEqual(joined.advance([1801]), "Expired")
        # A reopening invalidates a cached negative result.
        reopened = RouteWindow(arcs, 1801, 3, 1)
        reopened.advance([0])
        self.assertEqual(reopened.result, "Unreachable")
        reopened.advance([0])
        self.assertEqual(reopened.advance(), (1801, 1801, 0))

    def test_route_selector_and_partial_adjacency(self):
        doc = design(24)
        self.assertIn(f"{16 * (1800 + 1800) + 4095} ≤ 65536", doc)
        bound = 1 + 4096 // 1800 + 16384 // 1800
        self.assertIn(f"= {bound}` exclusive gameplay steps", doc)
        arcs = [(0, i % 4095 + 1, 1) for i in range(16384)]
        window = RouteWindow(arcs, 4095, bound, 0)
        window.advance()
        self.assertEqual(window.current, (0, 1800))
        for route in (window, deepcopy(window)):
            for _ in range(bound - 2):
                self.assertEqual(route.advance(), "Pending")
            self.assertEqual(route.advance(), (1, 1, 4094))
            self.assertEqual(len(route.settled), 4096)

    def check_packed_route(self, graph, goal, checkpoint=None, blocked=()):
        opened = [[arc for arc in row if arc[2] not in blocked] for row in graph]
        work = world._MaskWork()
        controls = list(world._route_slices(graph, goal, True, checkpoint=checkpoint,
                                             blocked=blocked))
        packed = list(world._route_slices(graph, goal, True, checkpoint=checkpoint,
                                         blocked=blocked, mask_work=work))
        self.assertEqual([key for step in packed for key in step.extracted],
                         world._heap_order(opened, goal))
        self.assertEqual(len(packed), len(controls))
        for step, control in zip(packed, controls):
            self.assertEqual(step[:2], control[:2])
            self.assertLessEqual(step.comparisons, control.comparisons)
            self.assertLessEqual(step.comparisons, 61_695)
        return [s.comparisons for s in packed], work

    def test_packed_route_work(self):
        expected = {
            "corridor": (29_132, 3_208, world._MaskWork(4106, 8189, 8182, 32716, 41373)),
            "fan-first": (4_102, 1_804, world._MaskWork(4095, 4095, 514, 4097, 529)),
            "fan-last": (32_760, 14_387, world._MaskWork(4095, 8189, 4608, 18426, 37375)),
        }
        for name, graph, goal in transit_cases():
            with self.subTest(name=name):
                comparisons, work = self.check_packed_route(graph, goal)
                self.assertEqual((sum(comparisons), max(comparisons), work), expected[name])
                restored, work = self.check_packed_route(graph, goal, 1800)
                self.assertEqual(work.restore_probes, 4096)
                self.assertEqual(restored[1:], comparisons[1:])
                self.assertEqual(restored[0] - comparisons[0], 8 if name == "corridor" else 1799)

    def test_packed_route_rebuild_and_in_place_decrease(self):
        # The winner of leaf 2 stays node 16 but it must displace node 9
        # at an ancestor after a decrease. Edge 5 can lower the key again.
        graph = [[] for _ in range(32)]
        graph[0] = [(1, 1, 1), (9, 5, 2), (16, 9, 3)]
        graph[1] = [(16, 1, 4), (9, 0, 5), (1, 0, 6)]
        for blocked in ((), (5,), (1, 2, 3)):
            for checkpoint in range(1, 7):
                self.check_packed_route(graph, 31, checkpoint, blocked)
        # A single packed leaf is also the root. All lanes except lane
        # zero can be open, even with a zero-weight self-loop.
        graph = [[(i, 0, i) for i in range(8)]] + [[] for _ in range(7)]
        for goal in range(8):
            self.check_packed_route(graph, goal, checkpoint=4)

    def test_packed_route_full_window_and_random_closures(self):
        graph = [[] for _ in range(4096)]
        graph[0] = [(1 + i % 4095, 1, i) for i in range(16_384)]
        costs, work = self.check_packed_route(graph, 4095, checkpoint=16_383)
        self.assertEqual(len(costs), 12)
        self.assertEqual(work.restore_probes, 4096)
        rng = Random(2468)
        for width in (8, 16, 32, 128, 256):
            for _ in range(8):
                graph = [[] for _ in range(width)]
                for edge in range(7 * width):
                    graph[rng.randrange(width)].append(
                        (rng.randrange(width), rng.choice((0, 1, 1, 32768, 2**32 - 1)), edge))
                blocked = {edge for edge in range(7 * width) if rng.randrange(5) == 0}
                self.check_packed_route(graph, rng.randrange(width),
                                        rng.randrange(1, 7 * width + 1), blocked)

    def test_routes_reject_nonintegral_keys_before_search(self):
        for goal, arc, blocked in ((1.0, (1, 2, 3), ()), (1, (True, 2, 3), ()),
                                   (1, (1, 0.5, 3), ()), (1, (1, 2, 3.0), ()),
                                   (1, (1, 2, 3), (False, 0))):
            graph = [[arc]] + [[] for _ in range(7)]
            with self.assertRaises(ValueError):
                next(world._route_slices(graph, goal, True, blocked=blocked))

    def test_frozen_tie_anchors(self):
        ids = list(reversed(range(1, 1025)))
        old, new, offset = 0, 512, 7
        target = ids[old + offset]
        self.assertNotEqual(ids[new + offset], target)
        ordinal = ids.index(target)
        self.assertFalse(0 <= ordinal - new < 512)
        mode1 = 0x8000 | (ordinal & 511) | (ordinal >> 9) << 16
        wire = mode1.to_bytes(3, "little")
        loaded = int.from_bytes(wire, "little")
        self.assertEqual(ids[(loaded & 511) | (loaded >> 16) << 9], target)

    def test_tie_csr_terminal_and_codebook(self):
        doc = design(23)
        subblock = struct.Struct("<H32B")
        self.assertEqual(subblock.size, 34)
        for population, pages, page_stride, subblocks, envelope, margin, unused in (
                (25000, 98, 1436, 782, 28224, 1440, 24),
                (100000, 391, 1440, 3125, 112576, 5544, 0)):
            self.assertEqual(pages, ceil(population / 256))
            self.assertEqual(subblocks, ceil(population / 32))
            self.assertEqual(subblocks * subblock.size + pages * 2 + margin, envelope)
            self.assertIn(f"{envelope} B", doc)
            self.assertIn(f"{pages * page_stride} B", doc)
            lengths = [2, 255, 3, 0] * (population // 4) + [0] * unused
            page_indices = []
            for p in range(pages):
                chunk = lengths[p * 256:(p + 1) * 256]
                page_buf = bytearray()
                local_base = 0
                for start in range(0, len(chunk), 32):
                    row = chunk[start:start + 32]
                    page_buf.extend(subblock.pack(local_base, *row))
                    local_base += sum(n for n in row if n != 255)
                page_buf.extend(struct.pack("<H", local_base))
                self.assertLessEqual(local_base, page_stride)
                self.assertEqual(struct.unpack_from("<H", page_buf, -2)[0], local_base)
                page_indices.append(bytes(page_buf))
            self.assertEqual(sum(len(pb) for pb in page_indices),
                             subblocks * subblock.size + pages * 2)
            # Growing a row inside page 0 touches zero downstream pages.
            before_downstream = page_indices[1:]
            mutated_chunk = lengths[:256]
            mutated_chunk[0] = 6
            mutated_page = bytearray()
            local_base = 0
            for start in range(0, 256, 32):
                row = mutated_chunk[start:start + 32]
                mutated_page.extend(subblock.pack(local_base, *row))
                local_base += sum(n for n in row if n != 255)
            mutated_page.extend(struct.pack("<H", local_base))
            page_indices[0] = bytes(mutated_page)
            self.assertEqual(page_indices[1:], before_downstream)
            self.assertEqual(struct.unpack_from("<H", page_indices[0], -2)[0], 324)
        self.assertEqual(64 * 6 + 12 * 8 * struct.calcsize("<hh") + 256, 1024)
        lanes = [axis % 8 for axis in range(12)]
        wire = sum(v << (4 * i) for i, v in enumerate(lanes)).to_bytes(6, "little")
        self.assertEqual([b >> n & 15 for b in wire for n in (0, 4)], lanes)

    def test_fact_namespace_retirement(self):
        doc = design(23)
        self.assertIn(str(MAX_GEN), doc)
        for slots in (4096, 8192):
            last = (MAX_GEN << 13) | (slots - 1)
            self.assertLess(last, 1 << 48)
            self.assertEqual(require_fact(last, slots), last)
            for invalid in (slots - 1, last + (1 << 13), last | (1 << 48), last | (1 << 63)):
                with self.assertRaises(ValueError):
                    require_fact(invalid, slots)
        with self.assertRaises(ValueError):
            require_fact(8192 + 4096, 4096)

    def test_fact_companions(self):
        def pack_u24(*vals):
            return b"".join(v.to_bytes(3, "little") for v in vals)

        ids = [65536 << 13, 131072 << 13, (MAX_GEN << 13) | 7, None]
        links = [PRESENT | REVOKED, PRESENT, PRESENT | (0xFFFF << 13) | 7, 0]
        high = pack_u24(1, 2, HIGH_GEN_MASK, 0)
        self.assertEqual(links[0], 0xA0000000)
        self.assertEqual(checked_fact_column(links, high, ids, 4096, True), ids)
        for bad in (high[:-1], high + bytes(3), pack_u24(2, 1, HIGH_GEN_MASK, 0),
                    pack_u24(1, 1 << 19, HIGH_GEN_MASK, 0), pack_u24(1, 2, HIGH_GEN_MASK, 1)):
            with self.assertRaises(ValueError):
                checked_fact_column(links, bad, ids, 4096, True)
        for bad in (0, 1 << 30 | PRESENT, REVOKED | PRESENT):
            with self.assertRaises(ValueError):
                checked_fact_column([bad], high[:3], ids[:1], 4096)
        # Generation 1 and 65,537 have identical private link bits.
        with self.assertRaises(ValueError):
            checked_fact_column([PRESENT | 8192], bytes(3), [65537 << 13], 4096)

    def test_fact_plane_and_pool(self):
        social, world = design(23), design(24)
        for slots, so, cg, ws, align, pages, legacy_2r, raw_compact in (
                (4096, 662144, 24384, 1091556, 476, 109, 59904, 62144),
                (4096, 749632, 35392, 1091556, 476, 115, 59904, 62144),
                (8192, 2883840, 140032, 3966096, 320, 427, 119808, 124288)):
            base_plane = bytearray(15 * slots // 8)
            ext_plane = bytearray(4 * slots // 8)
            plane_total = len(base_plane) + len(ext_plane)
            self.assertEqual(plane_total, 19 * slots // 8)
            roots = slots // 8
            root_comp = ceil(19 * roots / 8)
            parent_ext = ceil(4 * slots / 8)
            self.assertEqual(plane_total + 2 * roots + 12 * slots, legacy_2r)
            self.assertEqual(plane_total + root_comp + 12 * slots + parent_ext, raw_compact)
            self.assertIn(str(raw_compact), world)
            for links in (0, 1, 4097):
                sidecars = (plane_total + root_comp + slots * struct.calcsize("<IQ")
                            + parent_ext + ceil(19 * links / 8))
                self.assertEqual(sidecars, raw_compact + ceil(19 * links / 8))
            self.assertIn("19N/8 + ceil(19R/8) + 12A + ceil(4A/8) + ceil(19L/8)", world)
            self.assertIn(str(so), social)
            self.assertIn(str(so + cg + ws + align), world)
            self.assertEqual(ceil((so + cg + ws + align) / 16384), pages)
            self.assertIn(str(plane_total + 20 * slots + roots * 4 + slots // 4), social)
            touched = set()
            values = [(i * 71 + HIGH_GEN_MASK) & HIGH_GEN_MASK for i in range(slots)]
            for i, high in enumerate(values):
                lo15 = high & 32767
                hi4 = high >> 15
                start, shift = (i // 8) * 15, i % 8 * 15
                self.assertLessEqual(start + 15, len(base_plane))
                group = int.from_bytes(base_plane[start:start + 15], "little")
                group = (group & ~(32767 << shift)) | (lo15 << shift)
                base_plane[start:start + 15] = group.to_bytes(15, "little")
                touched.add((start // 512, (start + 14) // 512))
                nibble_shift = (i & 1) * 4
                ext_plane[i >> 1] = (ext_plane[i >> 1] & ~(15 << nibble_shift)) | (hi4 << nibble_shift)
            self.assertIn((0, 1), touched)
            bits = int.from_bytes(base_plane, "little")
            reconstructed = [
                ((bits >> (15 * i)) & 32767) | (((ext_plane[i >> 1] >> ((i & 1) * 4)) & 15) << 15)
                for i in range(slots)
            ]
            self.assertEqual(values, reconstructed)

    def test_fact_fifo_horizon(self):
        n = 40 * 366 * 86400 * 60 * 64
        k = (n + MAX_GEN - 1) // MAX_GEN
        self.assertEqual(k, 142)
        self.assertEqual(4096 - k, 3954)
        self.assertEqual(8192 - k, 8050)
        doc = design(23)
        self.assertIn(str(n), doc)
        self.assertIn(f"`{k}`", doc)
        self.assertIn("3954", doc)
        self.assertIn("8050", doc)
        self.assertLessEqual((n + k - 1) // k, MAX_GEN)
        self.assertGreater(n, (k - 1) * MAX_GEN)
        # Keep a varying number pinned, return older rows in reverse order,
        # and retire the first slot instead of recycling it.
        free = deque(range(k + 9))
        held, last = [], {}
        for step in range(k * 4):
            self.assertGreaterEqual(len(free), k)
            slot = free.popleft()
            if slot in last:
                self.assertGreaterEqual(step - last[slot], k)
            last[slot] = step
            if slot:
                held.append(slot)
            if len(free) == k - 1 or step % 17 == 0:
                free.extend(reversed(held))
                held.clear()
        self.assertNotIn(0, free)
        self.assertEqual(last[0], 0)

    def test_fact_owner_references(self):
        # The parent may self-reference only as a certified direct witness.
        def verify(parents, direct, expected_pins):
            pins = dict.fromkeys(parents, 0)
            for start in parents:
                seen = set()
                row = start
                while row not in direct:
                    if row in seen or row not in parents:
                        raise ValueError("orphan or cycle")
                    seen.add(row)
                    row = parents[row]
                if row not in parents or parents[row] != row:
                    raise ValueError("direct witness")
                pins[row] += 1
            if pins != expected_pins:
                raise ValueError("pin counts")

        direct, left, right = (65536 << 13) + 1, 8194, 8195
        parents = {direct: direct, left: direct, right: left}
        counts = {direct: 3, left: 0, right: 0}
        verify(parents, {direct}, counts)
        for invalid in (right, left, direct + (1 << 29)):
            with self.assertRaises(ValueError):
                verify({**parents, left: invalid}, {direct}, counts)
        with self.assertRaises(ValueError):
            verify(parents, {direct}, {**counts, direct: 0})

    def test_fact_save_domains(self):
        # The scope only stores a reference to the authoritative interval record.
        # Separate namespaces never share a header or borrow each other's rows.
        header = struct.Struct("<32sQIIII8x")
        entry = struct.Struct("<QQQ")
        self.assertEqual((header.size, entry.size), (64, 24))
        for capacity in (1, 64, 4096, 8192):
            span = header.pack(bytes(range(32)), 0, 8192, capacity, 0, 1) + bytes(capacity * entry.size)
            self.assertEqual(len(span), 64 + 24 * capacity)
            self.assertFalse(any(span[56:]))
        self.assertIn("64 + 24Q B", design(25))

    def test_srdl_extent_and_raw_limit(self):
        stripes = (2**32 - 1) // 518
        self.assertIn(f"{stripes * 512} B", design(25))
        self.assertGreater(518 * (stripes + 1), 2**32 - 1)
        day1 = bytes([7]) * 512
        for extent in (512, 513, 512, 0, 17):
            target = bytes([31]) * extent
            base = day1 if extent == len(day1) else bytes(extent)
            delta = bytes(a ^ b for a, b in zip(base, target))
            self.assertEqual(bytes(a ^ b for a, b in zip(base, delta)), target)
            if extent != len(day1):
                self.assertEqual(delta, target)

    def test_curve_domain(self):
        doc = design(24)
        spacing = int(re.search(r"([\d]+)`-unit interval", doc)[1])
        self.assertEqual(spacing * 32, 12 << 16)
        table = sigmoid_table()
        data = struct.pack("<33I33H", *table[0], *table[1])
        self.assertEqual(len(data), 198)
        last = 0
        worst = 0.0
        for x in range((12 << 16) + 1):
            y = sigmoid_q16(x, *table)
            if y < last or y > 65536:
                self.fail(f"nonmonotone at {x}: {last} -> {y}")
            worst = max(worst, abs(y / 65536 - 1 / (1 + exp(-x / 65536))))
            last = y
        self.assertLess(worst, 1.40e-5)
        self.assertEqual(sigmoid_q16(-(1 << 31), *table), 0)
        self.assertEqual(sigmoid_q16((1 << 31) - 1, *table), 65536)

    def test_mandatory_crossings_cannot_be_coalesced_by_nomination(self):
        d = 60 << 32
        increment = (1 << 16) * (365 << 16)

        def profile(phases):
            # Each boundary depends on the result of its predecessor.
            workload = []
            for _ in range(12):
                ticks = [divmod(r + increment, d) for r in phases]
                workload.append(1 + sum(n for n, _ in ticks))  # one unrelated mandatory wake
                phases = [r for _, r in ticks]
            return workload

        def admit_flow(req_flow, max_admitted_flow):
            # D25 floor-guarded ActivityFlowController: never silently dilate 1x below 65,536.
            if max_admitted_flow < 65536:
                raise ValueError("mandatory 1x schedule exceeds WU cap")
            return max(65536, min(req_flow, max_admitted_flow))

        aligned = profile([11 * d // 12] * 8)
        spread = profile([i * d // 8 for i in range(8)])
        self.assertEqual(aligned, [57] + [49] * 11)
        self.assertEqual((min(spread), max(spread), sum(spread)), (49, 50, sum(aligned)))
        self.assertGreater(max(aligned), 56)
        self.assertLessEqual(max(spread), 56)
        self.assertIn("65536", design(25))
        self.assertEqual(admit_flow(30 * 65536, 6 * 65536), 6 * 65536)
        self.assertEqual(admit_flow(65536, 65536), 65536)
        with self.assertRaises(ValueError):
            admit_flow(65536, 65535)

    def test_mixed_clock_crossings(self):
        doc = design(25)
        hz, shift = map(int, re.search(r"d = (\d+) × 2\^(\d+)", doc).groups())
        d = hz << shift
        # Compare a saved fixed-denominator clock with independent exact fractions.
        now = Fraction(4095 * 3 + 2, 3)
        whole, rem = divmod(int(now * d), d)
        max_crossings = 0
        for flow, realm, ticks in [(6, 0, 5), (1, 65536, 21), (30, 365 << 16, 50),
                                   (6, 27001, 120), (1, 0, 3), (6, 65536, 10)]:
            n = (flow << 16) * realm
            rate = Fraction(flow * realm, 60 << 16)
            for _ in range(ticks):
                if n:
                    # Nearest and next-revolution nominations must both survive wrap.
                    for dist in (1, 4096, 4097):
                        earliest = (dist * d - rem + n - 1) // n
                        self.assertEqual(earliest, ceil((whole + dist - now) / rate))
                jump, rem = divmod(rem + n, d)
                whole += jump
                now += rate
                max_crossings = max(max_crossings, jump)
                self.assertEqual(Fraction(whole * d + rem, d), now)
        self.assertEqual(max_crossings, int(re.search(r"cross .(\d+). second boundaries", doc)[1]))

    def test_same_step_deadline_order(self):
        doc = design(25)
        unit = 1 << 16
        d = 60 * unit**2
        fast = nomination(d, 365 * unit, 8)
        slow = nomination(d, 6 * unit, 1)
        cited = tuple(int(n) for n in re.findall(r"([0-9]+) U`", doc))
        self.assertIn(fast[0], cited)
        self.assertIn(slow[0], cited)
        self.assertLess(slow[0], 30 * unit)  # Both fit the same gameplay step.
        self.assertLess(compare_crossings(fast, slow), 0)
        self.assertIsNone(nomination(d, 0, 0))
        self.assertEqual(nomination(0, 0, 1)[0], 0)
        # Rounding a projected start on another clock destroys this exact tie.
        self.assertEqual(Fraction(d, 7) + d, Fraction(8 * d, 7))
        self.assertNotEqual(d % 7, 0)

        # Fractional crossings at 4.1, 4.5 and 4.9 U all nominate U=5.
        # A fourth is an exact tie, a fifth hits U=5 precisely.
        raw = [(49, 10, 0), (9, 2, 2), (41, 10, 4), (45, 10, 1), (5, 1, 3)]
        events = [nomination(*event) for event in raw]
        self.assertEqual({e[0] for e in events}, {5})
        large_gap = ((1 << 64) - 1) * d
        # Cross multiplication before division can overflow u128.
        raw += [(large_gap, (365 * unit) - 1, 6), (large_gap - 1, 365 * unit, 5)]
        self.assertGreater((large_gap * (30 * unit * 365 * unit)).bit_length(), 128)
        events = [nomination(*event) for event in raw]
        ordered = sorted(events, key=cmp_to_key(compare_crossings))
        reference = sorted((Fraction(g, rate), key) for g, rate, key in raw)
        self.assertEqual([e[-1] for e in ordered], [key for _, key in reference])
        for (_, q, a, rate, _), (instant, _) in zip(ordered, reference):
            for clock in (0, 6 * unit, 365 * unit):
                elapsed = q * clock + (a * clock) // rate
                self.assertLess(elapsed, 1 << 128)
                self.assertEqual(elapsed, int(instant * clock))

    def test_locked_step_exact_crossing_before_composite_ties(self):
        # Step 42 opens at 99 seconds plus (59 * 2**32 + 13) / d.
        # The appointment is slightly earlier than a closure at step end.
        rate = 1 << 16
        gap = rate**2 - 13
        keys = [(1, 7, 2, 42, 1), (1, 7, 2, 42, 0), (1, 7, 2, 41, 9),
                (1, 7, 1, 43, 9), (1, 6, 3, 44, 9), (0, 8, 4, 45, 9)]
        raw = [(gap * n, rate * n, key) for n, key in enumerate(keys, 1)]
        raw.append((rate**2, rate, (0, 0, 0, 0, 0)))
        events = [nomination(*event) for event in raw]
        self.assertEqual({event[0] for event in events}, {rate})
        self.assertEqual(events[0][1:4], (rate-1, rate-13, rate))
        ordered = sorted(events, key=cmp_to_key(compare_crossings))
        self.assertEqual([(q + Fraction(a, r), key) for _, q, a, r, key in ordered],
                         sorted((Fraction(g, r), key) for g, r, key in raw))
        self.assertEqual(compare_crossings(events[0], nomination(2*gap, 2*rate, keys[0])), 0)
        with self.assertRaises(ValueError):
            compare_crossings(events[0], nomination(gap, rate, 1))
        for event in ((True, rate, 0), (1 << 128, rate, 0), (0, -1, 0), (1, False, 0),
                      (1, 365*rate+1, 0), (0, rate, True), (0, rate, (0, 1)),
                      (1, rate, (0, 0, 0, 1, False))):
            with self.assertRaises(ValueError):
                nomination(*event)

    def test_governor_split_on_already_reserved_lanes(self):
        # D25 Branchless u64 TZCNT Single-Lane Governor (<= 0.78 µs serial worst-phase)
        # eliminates the legacy 2-lane fork/join Deck cliff (1.325 > 1.23 µs).
        doc = design(25)
        for token in ("0.78 µs", "0.59 µs", "0.72 µs", "0.015 µs", "1.325 µs", "1.23 µs", "1.40 µs"):
            self.assertIn(token, doc)
        serial_tzcnt, a, b, fold, estimate, cap = 780, 590, 720, 15, 1230, 1400  # ns
        self.assertLessEqual(serial_tzcnt, estimate)
        self.assertGreater(a + b + fold, estimate)
        # Branchless TZCNT loop over all 40 kernel wake bits matches exact index order.
        due_mask = (1 << 40) - 1
        visited = []
        m = due_mask
        while m:
            k = (m & -m).bit_length() - 1
            visited.append(k)
            m &= m - 1
        self.assertEqual(visited, list(range(40)))
        sparse_mask = sum(1 << k for k in (0, 5, 15, 16, 27, 39))
        sparse = []
        m = sparse_mask
        while m:
            k = (m & -m).bit_length() - 1
            sparse.append(k)
            m &= m - 1
        self.assertEqual(sparse, [0, 5, 15, 16, 27, 39])

        def finish(releases, extra=0):
            # Legacy 2-lane comparator proving why serial TZCNT eliminates the 625 ns cliff.
            first, *rest = sorted(releases)
            end_b = first + b
            start_a = min([end_b] + rest)
            return max(end_b, start_a + a) + fold + extra

        for delay in range(cap + 1):
            lanes = (950, delay, 1500, 0)
            best = min((x + a + b if i == j else max(x + a, y + b))
                       for i, x in enumerate(lanes) for j, y in enumerate(lanes))
            self.assertEqual(finish(lanes), best + fold)
            self.assertEqual(finish(lanes) <= estimate, delay <= 625)
            self.assertEqual(finish(lanes, 50) <= estimate, delay <= 575)
        self.assertEqual(finish((0,)), 1325)
        self.assertLess(serial_tzcnt, finish((0,)))

    def test_interrupt_and_renomination(self):
        unit = 1 << 16
        d = 60 * unit**2
        for factor in (6, 365):
            opening = factor * unit
            at = nomination(d, opening, 1)[0]
            baseline_tail = max(0, unit - at)
            self.assertEqual(at + baseline_tail, max(at, unit))
            self.assertLess(at + baseline_tail, 30 * unit)
            # The same-U group has finished. A newly paused clock keeps its
            # carry unchanged. No old-rate nomination may survive the split.
            carry = at * opening - d
            self.assertGreaterEqual(carry, 0)
            self.assertLess(carry, opening)
            self.assertIsNone(nomination(d - carry, 0, 1))
            next_due = nomination(d - carry, 3 * unit, 1)[0]
            actual = Fraction(at * factor, 60 * unit)
            self.assertEqual(next_due, ceil((2 - actual) * (60 * unit) / 3))
            self.assertNotEqual(next_due, nomination(d - carry, opening, 1)[0])

    def test_slab_contention(self):
        doc = design(25)

        def row(label):
            match, = (line for line in doc.splitlines()
                      if line.startswith("| " + label))
            return tuple(map(int, re.findall(r"`(\d+)`", match)[-2:]))

        capacity = row("22 |")
        self.assertEqual(capacity, (49152, 325632))
        # Four DA layers per brick plus the smallest possible fixture spill.
        fd = (4 * 2048 - 2768) * 48
        fixtures = 4096 * 16 - 30 * 1024
        stamps = (4096 - 3072) * 16
        nv = 2048 * 32 - (24 * 1024 - 2048) + 128
        rejected = fd + fixtures + stamps + nv
        self.assertEqual(rejected, 354688)
        self.assertEqual(rejected - capacity[1], 29056)

        for i, (layers, poses, extra, hubs, bs) in enumerate((
                (104 * 4 + 144 * 3 - 448, 384, 512 - 384, 256, 9472),
                (208 * 4 + 1840 * 3 - 2768, 4096, 4096 - 3072, 2048, 0))):
            slab = (4, 24)[i] * 1024
            dense = hubs * 32 - (slab - hubs) + 128
            charges = {"FD2 spill": 48 * layers, "SL2 fixtures": 16 * poses,
                       "PL4 additional": 16 * extra, "NV dense": dense,
                       "[BS1]": bs}
            for name, amount in charges.items():
                self.assertEqual(row(name)[i], amount)
                self.assertEqual(amount % 64, 0)
            self.assertEqual(row("Payload subtotal")[i], sum(charges.values()))
            bitmaps = sum(8 * ceil(n / 64) for n in (layers, poses, extra))
            used = sum(charges.values()) + bitmaps + 2048 + (128 if bs else 0)
            used = -(-used // 64) * 64
            self.assertLess(used, capacity[i])
            self.assertEqual(row("Remaining inside slice")[i], capacity[i] - used)

    def test_allocator_payload_and_fragmentation(self):
        social, governor = design(23), design(25)

        def min_useful(charged):
            # S39 is strict. 8% overhead is already a failure.
            n = charged * 100 // 108 + 1
            self.assertGreaterEqual((charged - n + 1) * 100, 8 * (n - 1))
            self.assertLess((charged - n) * 100, 8 * n)
            return n

        for chunks, controls in ((128, 512), (512, 2048)):
            charged = chunks * (512 + 28) + controls
            self.assertEqual(charged, chunks * 544)
            self.assertIn(str(min_useful(charged)), social)
            self.assertGreaterEqual(chunks * 512, min_useful(charged))
            self.assertLess((chunks - chunks // 32) * 512, min_useful(charged))
        # At 85 blocks the old hypothetical class strands a whole free extent.
        free = 65536 - 85 * 768
        self.assertEqual((free, free % 768), (256, free))

        for pages, controls, base, capacity in ((4, 256, 41216, 49152),
                                                (19, 480, 296960, 325632)):
            tail = pages * (1280 + 32) + controls
            for charged in (tail, capacity):
                self.assertIn(str(min_useful(charged)), governor)
            self.assertLess(base, min_useful(capacity))
            self.assertGreaterEqual(base + pages * 1280, min_useful(capacity))
            self.assertLess((pages - 1) * 1280, min_useful(tail))
            self.assertGreaterEqual(pages * 1280, min_useful(tail))
            # Release alternating pages and lease a discontiguous chain.
            occupied = (1 << pages) - 1
            for slot in range(0, pages, 2):
                occupied &= ~(1 << slot)
            available = [i for i in range(pages) if not (occupied >> i) & 1]
            self.assertEqual(available, list(range(0, pages, 2)))

    def test_cohort_ticket_carry_and_staging(self):
        doc = design(24)
        self.assertIn(str(100000 * 3 * 40 * 365), doc)
        self.assertEqual(1024 * (12 + 4) + 1024 * 10 // 8 + 768, 18432)
        # CohortFlow24: 51,200 B base + 7,168 B shared need residuals = 58,368 B MC; 211,968 B DA.
        self.assertEqual(51200 + 1024 * 7, 58368)
        self.assertIn("58368 B", doc)
        self.assertIn("211968 B", doc)
        first = (1 << 32) - 3
        base = int.from_bytes(struct.pack("<II", first & 0xffffffff, first >> 32), "little")
        expected = [(first + i, 100 + i) for i in range(9)]
        promoted = expected.pop(3)
        earlier = (first - 2, 900)
        # A split run begins with a nonzero high word and competes with a passenger.
        second = base + 4
        wire = struct.pack("<II", second & 0xffffffff, second >> 32)
        lo, hi = struct.unpack("<II", wire)
        actual = ([(base + i, 100 + i) for i in range(3)] +
                  [((hi << 32) + lo + i, 104 + i) for i in range(5)] +
                  [promoted, earlier])
        self.assertEqual(sorted(actual), sorted(expected + [promoted, earlier]))
        self.assertNotEqual(sorted(actual), sorted(actual, key=lambda r: r[0] % 2**32))
        pins = 32 * (4 + 2) * 8  # WS5 holds four u64s per transition and two per slice.
        free = [workspace - 100 * 128 - 4096 - pins for workspace in (57344, 97280)]
        self.assertIn(f"{free[0]} / {free[1]} B", doc)
        self.assertGreater(100 * 128, 2 * 4096)

    def test_delayed_ticket_across_low_word(self):
        b, wrap = 0x80000000, 1 << 32
        first = world._Run(1, 1, wrap)
        delayed = world._Run(b, 1, wrap - 1, holes=1)
        rider = world._Rider(b, wrap - 1)
        for runs in ([first, delayed], [delayed, first]):
            data = world._Appointments(runs, [rider], wrap + 1).checkpoint()
            queue = world._Appointments.restore(data)
            _, decisions, left = queue.book(1)
            self.assertEqual([r for r, accepted in decisions if accepted], [rider])
            self.assertEqual(left, 0)
            self.assertEqual(queue.checkpoint(), data)
            for invalid in (data[:-1], data + b"\0", struct.pack("<Q", wrap) + data[8:]):
                with self.assertRaises(ValueError):
                    world._Appointments.restore(invalid)
        for bad in ([], [rider, rider], [rider._replace(ticket=wrap)]):
            with self.assertRaises(ValueError):
                world._Appointments([first, delayed], bad, wrap + 1)

    def test_ticket_issuance_and_splits(self):
        top = (1 << 64) - 1
        self.assertEqual(world._reserve(top - 1024, 1024), top)
        for base, count in ((-1, 1), (top, 1), (top - 1023, 1024), (0, 0), (0, 1025)):
            with self.assertRaises(ValueError):
                world._reserve(base, count)
        with self.assertRaisesRegex(ValueError, "ticket range"):
            world._Appointments([world._Run(1, 3, 11), world._Run(9, 3, 13)], [], 16)
        wrap = 1 << 32
        run = world._Run(1, 8, wrap - 3, holes=1 << 2)
        rider = world._Rider(3, wrap - 1)
        queue = world._Appointments([run], [rider], wrap + 5)
        staged, decisions, left = queue.book(4)
        self.assertEqual(left, 0)
        self.assertEqual(decisions, [(world._Run(1, 2, wrap - 3), True), (rider, True),
                                     (world._Run(3, 2, wrap - 1, holes=1), True),
                                     (world._Run(5, 4, wrap + 1), False)])
        self.assertEqual(world._Appointments.restore(staged.checkpoint()).runs, staged.runs)

    def test_mh_split_admission(self):
        # Pool, run, rider, two cuts, and 59 other runs exhaust the 64 operators.
        run = world._Run(1, 8, 0, holes=8)
        rider = world._Rider(4, 3)
        others = [world._Run(i, 1, i) for i in range(10, 70)]
        queue = world._Appointments([run] + others[:-1], [rider], 70)
        self.assertEqual(len(queue.book(6)[1]) + 1, 64)
        full = world._Appointments([run] + others, [rider], 70)
        before = full.checkpoint()
        with self.assertRaisesRegex(ValueError, "split admission"):
            full.book(6)
        self.assertEqual(full.checkpoint(), before)
        # Inactive venues still consume descriptors and occupancy links.
        idle = [world._Run(i, 1, i, venue=2) for i in range(10, 1033)]
        full = world._Appointments([run] + idle, [rider], 1033)
        before = full.checkpoint()
        with self.assertRaisesRegex(ValueError, "descriptor"):
            full.book(6)
        self.assertEqual(full.checkpoint(), before)

    def test_mh_mask_spill(self):
        base = (1 << 32) - 2
        run = world._Run(1, 8, base, holes=10)
        due, away = world._Rider(4, base + 3), world._Rider(2, base + 1, 2)
        idle = [world._Run(i, 1, i, venue=2, holes=1) for i in range(10, 73)]
        masked = [world._Rider(r.first, r.ticket, 2) for r in idle]
        extras = [world._Run(i, 1, base + i) for i in range(100, 159)]

        def opening(masks=63, other=0, limit=67, reverse=False):
            runs = [run] + idle[:masks] + extras[:other]
            riders = [due, away] + masked[:masks]
            if reverse:
                runs.reverse()
                riders.reverse()
            return world._Appointments(runs, riders, base + 159, individual_limit=limit)

        # With two masks free for the active venue, even the last slot fits.
        staged, decisions, _ = opening(masks=62, limit=64).book(6)
        self.assertEqual(sum(bool(r.holes) for r in staged.runs), 64)
        self.assertEqual((len(decisions), staged.individuals), (4, {}))
        # With one free, keep [4,8) and detach [1,4), including its away rider.
        expected = [(world._Rider(1, base), True), (world._Rider(3, base + 2), True),
                    (due, True), (world._Run(4, 4, base + 3, holes=1), True),
                    (world._Run(8, 1, base + 7), False)]
        for reverse in (False, True):
            source = opening(reverse=reverse)
            before = source.checkpoint()
            staged, decisions, left = source.book(6)
            self.assertEqual(source.checkpoint(), before)
            self.assertEqual((decisions, left), (expected, 0))
            restored = world._Appointments.restore(staged.checkpoint())
            self.assertEqual(restored.checkpoint(), staged.checkpoint())
            self.assertEqual(restored.cursor, source.cursor)
            self.assertEqual(sum(bool(r.holes) for r in restored.runs), 64)
            self.assertEqual(restored.individuals, {1: expected[0][0], 2: away, 3: expected[1][0]})
            self.assertEqual(set(restored.riders.values()), set(masked + [due]))
            self.assertTrue(all(restored._owner(i) is None for i in (1, 2, 3)))
            self.assertEqual([restored.venue(i) for i in range(1, 9)], [1, 2] + [1] * 6)
            self.assertEqual(restored.book(6)[1], expected)
            # Equal ordinary counts retain the earlier ticket. The due rider
            # now detaches too, without a second decision or a second slot.
            tie, decisions, _ = source.book(5)
            self.assertEqual(set(tie.individuals), {4, 5, 6})
            self.assertEqual(tie.individuals[4], due)
            self.assertEqual(decisions.count((due, True)), 1)
            self.assertEqual(tie.riders[2], away)
        # Pool, five decisions and 58 other runs fit. One more operator
        # or one missing individual row aborts before publishing anything.
        service = world._Occurrence(opening(other=58))
        self.assertEqual(1 + len(service.publish(6)[0]), 64)
        for source, error in ((opening(other=59), "split admission"),
                              (opening(other=58, limit=66), "individual backing")):
            service = world._Occurrence.restore(world._Occurrence(source).checkpoint())
            before = service.checkpoint()
            with self.assertRaisesRegex(ValueError, error):
                service.publish(6)
            self.assertEqual(service.checkpoint(), before)
        # Adjacent promotions leave [3,4) fully excluded. Its unlink still
        # costs one operator, even though no new individual row is needed.
        for count in (58, 59):
            source = world._Appointments([run._replace(holes=12)] + idle + extras[:count],
                                         masked + [world._Rider(3, base + 2), due],
                                         base + 159, individual_limit=65)
            if count == 58:
                staged, decisions, left = source.book(8)
                self.assertEqual((set(staged.individuals), left), ({3}, 0))
                self.assertEqual(1 + len(decisions) + 1, 64)
            else:
                with self.assertRaisesRegex(ValueError, "split admission"):
                    source.book(8)

    def test_individual_ownership_and_publication(self):
        run = world._Run(1, 1, 0, holes=1)
        rider = world._Rider(1, 0)
        other = world._Rider(2, 1, venue=2)
        for invalid in ([rider._replace(ticket=1)], [other._replace(ticket=0)],
                        [other, other._replace(ticket=2)], [other._replace(ticket=3)]):
            with self.assertRaises(ValueError):
                world._Appointments([run], [rider], 3, individuals=invalid)
        source = world._Appointments([run], [rider], 3, individuals=[other])
        # Recomputing a private proposal cannot consume the occurrence.
        self.assertEqual(source.book(1)[0].checkpoint(), source.checkpoint())
        service = world._Occurrence(source)
        self.assertEqual([r for r, ok in service.publish(1)[0] if ok], [rider])
        restored = world._Occurrence.restore(service.checkpoint())
        before = restored.checkpoint()
        with self.assertRaisesRegex(ValueError, "already served"):
            restored.publish(1)
        self.assertEqual(restored.checkpoint(), before)
        self.assertEqual(restored.publish(1, venue=2), ([(other, True)], 0))

    def test_live_occurrence_cannot_lose_its_ledger_or_swap_the_served_queue(self):
        source = world._Appointments([world._Run(1, 4, 0), world._Run(5, 1, 4, venue=2)], [], 5)
        service = world._Occurrence(source)
        service.publish(2, 1)
        pin = service.checkpoint()
        for active in (service, world._Occurrence.restore_pinned(pin, pin)):
            served = active.projection
            active.charges.clear()
            with self.assertRaisesRegex(ValueError, "changed occurrence"):
                active.publish(2, 1)
            active.charges.update(pin[1])
            active.projection = source
            with self.assertRaisesRegex(ValueError, "changed occurrence"):
                active.publish(1, 2)
            active.projection = served
            # The canonical bytes iterate by ID. Dispatch instead reads
            # runs, so a disagreement must not pass the checkpoint check.
            registered = served.runs
            served.runs = registered[:-1]
            with self.assertRaisesRegex(ValueError, "changed booking"):
                active.publish(1, 2)
            served.runs = registered
            self.assertEqual(active.checkpoint(), pin)
            self.assertEqual(active.publish(1, 2), ([(source.runs[1], True)], 0))
        with self.assertRaises(ValueError):
            world._Occurrence(None)

    def test_occurrence_budget_survives_restore(self):
        # A venue with 31 runs spends 32 operators including its seat pool.
        rows = [world._Run(i + 1, 1, i, venue=1 + i // 31) for i in range(63)]
        queue = world._Appointments(rows, [], 63)
        self.assertEqual(queue.checkpoint(),
                         world._Appointments(reversed(rows), [], 63).checkpoint())
        occurrence = world._Occurrence(queue)
        occurrence.publish(0, 1)
        restored = world._Occurrence.restore(occurrence.checkpoint())
        restored.publish(31, 2)
        full = restored.checkpoint()
        self.assertEqual(full[1], ((1, 32), (2, 32)))
        with self.assertRaisesRegex(ValueError, "occurrence admission"):
            restored.publish(1, 3)
        self.assertEqual(restored.checkpoint(), full)
        for invalid in (((1, 32), (1, 32)), ((1, 0),), ((1, True),),
                        ((1, 32), (2, 33)), ((65536, 1),),
                        ((1, 31), (2, 31)), ((1, 33),), ((2, 32), (1, 32))):
            with self.assertRaises(ValueError):
                world._Occurrence.restore((full[0], invalid))

    def test_restore_checks_fragment_and_away_rider_charges(self):
        # Serve the rider's new venue first. Splitting its original run
        # later detaches the old mask but never transfers the first charge.
        source = world._Run(1, 8, 0, holes=10)
        idle = [world._Run(i, 1, i, venue=3, holes=1) for i in range(10, 73)]
        riders = [world._Rider(2, 1, 2), world._Rider(4, 3)]
        riders.extend(world._Rider(r.first, r.ticket, 3) for r in idle)
        service = world._Occurrence(world._Appointments([source] + idle, riders, 73))
        service.publish(1, 2)
        service.publish(6, 1)
        data, charges = service.checkpoint()
        self.assertEqual(charges, ((1, 6), (2, 2)))
        restored = world._Occurrence.restore((data, charges))
        self.assertEqual(restored.projection.individuals[2], riders[0])
        self.assertEqual(restored.checkpoint(), (data, charges))
        for invalid in (((1, 5), (2, 2)), ((1, 6), (2, 1)), ((1, 6), (2, 3))):
            with self.assertRaisesRegex(ValueError, "charge"):
                world._Occurrence.restore((data, invalid))

    def test_pinned_restore_preserves_unlink_and_served_pool(self):
        # Two adjacent riders in the last due run force an empty unlink.
        # Later, 15 standalone riders would need 16 operators with their pool.
        runs = [world._Run(1+32*i, 32, 32*i, 1 if i < 23 else 2, 3 if i == 22 else 1)
                for i in range(64)]
        riders = [world._Rider(r.first + d, r.ticket + d, r.venue)
                  for r in runs for d in range(2) if r.holes >> d & 1]
        other = [world._Rider(3000+i, 2048+i, 3) for i in range(15)]
        service = world._Occurrence(world._Appointments(runs, riders, 2063, individuals=other))
        self.assertEqual(len(service.publish(23*32)[0]), 47)
        pin = service.checkpoint()
        data, charges = pin
        self.assertEqual(charges, ((1, 49),))
        loaded = world._Occurrence.restore_pinned((bytearray(data), charges), pin)
        with self.assertRaisesRegex(ValueError, "occurrence admission"):
            loaded.publish(15, 3)
        self.assertEqual(loaded.checkpoint(), pin)

        # Each edit still describes a possible standalone projection. The
        # trusted pin must bind both the ledger and the actual owner bytes.
        changed = bytearray(data)
        changed[-1] = 0  # Cancel the last rider without changing any counts.
        for edited in ((data, ((1, 48),)), (data, ()), (bytes(changed), charges)):
            self.assertEqual(world._Occurrence.restore(edited).checkpoint(), edited)
            with self.assertRaisesRegex(ValueError, "pin mismatch"):
                world._Occurrence.restore_pinned(edited, pin)
        with self.assertRaisesRegex(ValueError, "mutable"):
            world._Occurrence.restore_pinned(pin, (bytearray(data), charges))
        self.assertEqual(service.checkpoint(), pin)

    def test_checkpoint_order_in_each_booking_owner_class(self):
        runs = [world._Run(3, 1, 2, holes=1), world._Run(1, 1, 0, holes=1)]
        riders = [world._Rider(3, 2), world._Rider(1, 0)]
        separate = [world._Rider(4, 3), world._Rider(2, 1)]
        queue = world._Appointments(runs, riders, 4, individuals=separate)
        saved = queue.checkpoint()
        self.assertEqual(world._Appointments.restore(saved).checkpoint(), saved)
        start = queue._header.size
        for width in (queue._run.size, queue._rider.size, queue._rider.size):
            swapped = bytearray(saved)
            swapped[start:start+2*width] = saved[start+width:start+2*width] + saved[start:start+width]
            with self.assertRaisesRegex(ValueError, "noncanonical"):
                world._Appointments.restore(swapped)
            start += 2 * width
        for bad in (True, 1.0, 2.0, 3.0, 4.0, None, "1"):
            self.assertIsNone(queue.venue(bad))

    def test_booking_inputs_must_survive_the_wire(self):
        run = world._Run(1, 2, 0, holes=1)
        rider = world._Rider(1, 0)
        for field in (dict(first=1.0), dict(ticket=False), dict(venue=-1),
                      dict(venue=65536), dict(size=2.0), dict(holes=True)):
            with self.assertRaises(ValueError):
                world._Appointments([run._replace(**field)], [rider], 2)
        for field in (dict(cit=True), dict(ticket=0.0), dict(venue=65536), dict(pending=1.0)):
            with self.assertRaises(ValueError):
                world._Appointments([run], [rider._replace(**field)], 2)
        for malformed in (tuple.__new__(world._Run, run[:-1]), tuple.__new__(world._Run, (*run, 0))):
            with self.assertRaises(ValueError):
                world._Appointments([malformed], [rider], 2)
        for malformed in (tuple.__new__(world._Rider, rider[:-1]), tuple.__new__(world._Rider, (*rider, 0))):
            with self.assertRaises(ValueError):
                world._Appointments([run], [malformed], 2)
        occurrence = world._Occurrence(world._Appointments([run], [rider], 2))
        before = occurrence.checkpoint()
        for seats, venue in ((True, 1), (0.5, 1), (-1, 1), (1, -1), (1, 65536)):
            with self.assertRaises(ValueError):
                occurrence.publish(seats, venue)
            self.assertEqual(occurrence.checkpoint(), before)

    def test_absent_venue_never_serves_or_holds_a_booking(self):
        run = world._Run(1, 2, 0, holes=1)
        rider = world._Rider(1, 0, venue=2)
        detached = world._Rider(3, 2, venue=3)
        for runs, riders, separate in (
                ([run._replace(venue=0)], [rider], [detached]),
                ([run], [rider._replace(venue=0)], [detached]),
                ([run], [rider], [detached._replace(venue=0)])):
            with self.assertRaises(ValueError):
                world._Appointments(runs, riders, 3, individuals=separate)

        queue = world._Appointments([run], [rider], 3, individuals=[detached])
        service = world._Occurrence(queue)
        saved = service.checkpoint()
        run_at = queue._header.size
        rider_at = run_at + queue._run.size
        for field in (run_at + 6, rider_at + 12, rider_at + queue._rider.size + 12):
            corrupt = bytearray(saved[0])
            struct.pack_into("<H", corrupt, field, 0)
            with self.assertRaises(ValueError):
                world._Occurrence.restore((corrupt, ()))
        with self.assertRaises(ValueError):
            world._Occurrence.restore((saved[0], ((0, 1),)))
        for operation in (queue.quote, queue.book, service.publish):
            with self.assertRaises(ValueError):
                operation(1, 0)
            self.assertEqual(service.checkpoint(), saved)
        self.assertEqual(service.publish(1, 2), ([(rider, True)], 0))

    def test_raw_id_ranges_on_transfer_and_restore(self):
        b = 0x80000000
        old = world._Run(b, 8, 100, venue=7, holes=8)
        rider = world._Rider(b + 3, 103, venue=9)
        # Even a masked ID cannot be reassigned to a nested descriptor.
        nested = world._Run(b + 3, 1, 108, venue=9)
        for bad in (nested, old._replace(first=b, ticket=108, holes=0)):
            with self.assertRaisesRegex(ValueError, "raw ID"):
                world._Appointments([bad, old], [rider], 116)
        for first in (0, b - 1, b + 32767, 0xfffffffe, 0xffffffff):
            with self.assertRaisesRegex(ValueError, "raw ID"):
                world._Appointments([world._Run(first, 2, 0)], [], 2)
        neighbor = nested._replace(first=b + 8)
        moved = world._Appointments([old, neighbor], [rider], 109)
        wire = bytearray(moved.checkpoint())
        restored = world._Appointments.restore(wire)
        for state in (moved, restored):
            self.assertEqual([state.venue(b + i) for i in range(10)],
                             [7, 7, 7, 9, 7, 7, 7, 7, 9, None])
            self.assertEqual(state.book(8, venue=7)[2], 1)
            self.assertEqual(state.book(1, venue=9)[1], [(rider, True), (neighbor, False)])
        struct.pack_into("<I", wire, moved._header.size + moved._run.size, b + 3)
        with self.assertRaisesRegex(ValueError, "raw ID"):
            world._Appointments.restore(wire)
        rejoined = world._Appointments([old._replace(holes=0), neighbor], [], 109)
        self.assertEqual(rejoined.venue(b + 3), 7)
        self.assertEqual(rejoined.venue(b + 5), 7)
        self.assertEqual(rejoined.book(8, venue=7)[2], 0)
        self.assertEqual(rejoined.book(1, venue=9)[1], [(neighbor, True)])

    def test_compact_timer_service(self):
        def reconstruct(checkpoint, low):
            gap = (low - checkpoint) % 65536
            if gap == 32768:
                raise ValueError("ambiguous date")
            return checkpoint + (gap if gap < 32768 else gap - 65536)

        born = 65534
        visit = reconstruct(born, (born + 16) % 65536)
        expiry = reconstruct(born, 0)
        self.assertEqual(min(visit, expiry), 65536)
        with self.assertRaises(ValueError):
            reconstruct(born, (born + 32768) % 65536)
        # Two paused controls, then expiry while blocked. Drop the periodic
        # effect and retain a separate deferred notification with exact date.
        now, occupied, pending = born, True, []
        for carry in (False, False, True, True):
            now += int(carry)
            if occupied and now == expiry:
                occupied = False
                pending.append(now)
        restored = deepcopy(pending)
        now += 65536
        self.assertFalse(occupied)
        self.assertEqual(restored.pop(), now - 65536)
        self.assertFalse(restored)
        elapsed = 40 * 365 * 86400 * 60 * 30 * 365 * 65536
        self.assertGreater(elapsed, 2**64)
        self.assertIn(str(elapsed), design(25))
        seconds, remainder = divmod(elapsed * 65536, 60 << 32)
        self.assertLess(max(seconds, remainder), 2**64)
        self.assertEqual(seconds * (60 << 32) + remainder, elapsed * 65536)

    def test_snapshot_layout(self):
        directory = re.search(r"little-endian field order is .([^\n]+?)`\.", design(22))[1]
        self.assertEqual(fields(directory), 64)
        self.assertEqual(128 + 10 * fields(directory) + 64, 832)
        regional = re.search(r"SRDL v1. starts with .([^\n]+?)` in LE", design(24))[1]
        self.assertEqual(fields(regional) + 4, 64)  # Four literal magic bytes.
        self.assertEqual((16384 - 320 - 4) // 40, 401)
        for capacity, expected in ((8192, 15), (32768, 63)):
            self.assertEqual(min((512 - 8) // 8, capacity // 512 - 1), expected)
            self.assertGreater(16 + 518 * (capacity // 512), capacity)

    def test_shared_session_budget(self):
        pool = next(line for line in design(25).splitlines() if "UnifiedSessionCore44" in line)
        sizes = [int(n) for n in re.findall(r"\| `(\d+)` \(", pool)]
        self.assertEqual(sizes, [3200, 24064])
        core = struct.calcsize("<Q8IHBB")
        # D33 canonical 10/80 x 64 B compact participant-only overlays (PAIRED_128B buddy pairs).
        overlay = 8 * struct.calcsize("<II")
        self.assertEqual((core, overlay, 2 * overlay), (44, 64, 128))
        d33 = design(33)
        for index, (sessions, overlays) in enumerate(((48, 10), (384, 80))):
            occupancy = 8 * (ceil(sessions / 64) + ceil(overlays / 64))
            controls = sizes[index] - core * sessions - overlay * overlays - occupancy
            self.assertEqual((occupancy, controls), ((16, 432), (64, 1984))[index])
        for token in ("10/80 × 64 B", "PAIRED_128B", "16 / 64 B", "432 / 1984 B"):
            self.assertIn(token, d33)
        # D33 CompactHhTwR16 (8-level radix-16 wheel = 272 B) + ContractCore26 + TimerRef16 = 28 B.
        self.assertEqual(8 * 16 * struct.calcsize("<H") + 8 * struct.calcsize("<H"), 272)
        self.assertEqual(struct.calcsize("<5IHHHBB"), 28)
        for token in ("272 B", "CompactHhTwR16", "ContractCore26 + tw_next: TimerRef16"):
            self.assertIn(token, d33)

    def test_service_barrier_and_second_wake(self):
        # Actors 0 and 1 are awake at opening. 2 becomes due at WS1.
        opening = ((17, True), (20, True), (19, True))
        service = ((18, True), (20, False), (19, True))

        def gather(view, due):
            return {i: age >= 18 and booked for i, (age, booked) in enumerate(view)
                    if due & (1 << i)}

        prepared = gather(opening, 0b011)
        serial = gather(service, 0b111)
        self.assertEqual(serial, {0: True, 1: False, 2: True})
        self.assertNotEqual(prepared, serial)
        changed = sum(1 << i for i in prepared if opening[i] != service[i])
        prepared.update(gather(service, changed | 0b100))
        self.assertEqual(prepared, serial)
        # A late wake may hit the same bit as an input consumed by this decision.
        for accepted in range(8):
            for late in range(8):
                arrivals = {(actor, phase) for actor in range(3) for phase in (0, 1)
                            if phase == 0 or late & (1 << actor)}
                pending = {i for i, phase in arrivals if phase or not accepted & (1 << i)}
                expected = sum(1 << i for i in pending)
                self.assertEqual((0b111 & ~accepted) | late, expected)
                if accepted & late:
                    self.assertNotEqual((0b111 | late) & ~accepted, expected)

    def test_population_backing(self):
        doc = design(24)
        bits = re.search(r"packs low to high .([^.]+?)`\.", doc)[1]
        self.assertEqual(sum(int(k) for k in re.findall(r":(\d+)", bits)), 96)
        for population, reverse, width, overflow, escape_cap in (
                (25000, 60416, 16, 16384, 455), (100000, 271872, 18, 65536, 1820)):
            slots, remainder = divmod(reverse * 8, width)
            self.assertGreater(slots, population)
            self.assertEqual(remainder, 0)
            self.assertLess(population, 1 << (width - 1))
            self.assertEqual(overflow // 36, escape_cap)
            self.assertLess(escape_cap, 1 << 11)
        operators = [ceil(n / 1024) for n in (25000, 75000)]
        self.assertEqual(operators, [25, 74])
        self.assertGreater(sum(operators) + 1, 64)
        self.assertLessEqual(2 * ceil(sum(operators) / 4) + 1, 64)

    def test_birth_at_rebase_and_saturation(self):
        doc = design(23)
        period = 1 << int(re.search(r"P = 2\^(\d+)", doc)[1])
        for birth in (-256 * period, -1, 0, period // 2 - 1, period // 2):
            for now in (period // 2 - 1, period // 2, 255 * period, 256 * period):
                if birth > now:
                    continue
                origin = ((now + period // 2) // period) * period - period // 2
                off = (birth - origin) % period
                hi = (origin + off - birth) // period
                dense = origin + off - min(hi, 255) * period
                self.assertEqual(dense, birth + max(hi - 255, 0) * period)
                self.assertGreaterEqual(hi, 0)

    def test_signed_pair_arithmetic(self):
        # Interpret the bit tricks as eight-bit instructions, including sign fill.
        def signed(byte):
            return ((byte + 128) & 255) - 128

        for a in range(256):
            for b in range(256):
                x, y = signed(a), signed(b)
                add = signed((a & b) + (signed(a ^ b) >> 1))
                sub = signed((a | (255 ^ b)) - (signed(a ^ (255 ^ b)) >> 1))
                if add != (x + y) // 2 or sub != (x - y) // 2:
                    self.fail(f"signed half rounding failed at {x}, {y}")
        # Pair-accumulation and its unsigned reinterpretation must agree.
        for left in range(-62, 63):
            for right in range(-62, 63):
                pair = left + right
                self.assertEqual(((pair & 255) ^ 128) - 128, pair)

    def test_packed_venue_link(self):
        # Worst-case live count, individual-head and run-head combination.
        for count, head, run in ((100000, 100000, 1024), (0, 0, 0), (25000, 25000, 1)):
            packed = count | (head << 20) | (run << 37)
            saved = packed.to_bytes(6, "little")
            bits = int.from_bytes(saved, "little")
            self.assertEqual((bits % 2**20, (bits >> 20) % 2**17, bits >> 37),
                             (count, head, run))
        # A promoted run member must leave the mask before becoming an individual.
        full = (1 << 248) - 1
        excluded = (1 << 112) | (1 << 56)
        members = full & ~excluded
        promote = 247
        individual = {promote}
        remainder = members & ~(1 << promote)
        expanded = {i for i in range(248) if remainder >> i & 1}
        self.assertTrue(individual.isdisjoint(expanded))
        self.assertEqual(expanded | individual, set(range(248)) - {56, 112})

    def test_fifo_global_key(self):
        doc = design(21)
        order, = (line for line in doc.splitlines() if "**Key order" in line and "fifo_rank" in line)
        spec = next(part for part in order.split("`") if "fifo_rank:" in part)
        fields = re.findall(r"(\w+):(\d+)", spec)
        self.assertEqual([name for name, _ in fields],
                         ["prio", "fifo_rank", "actor_rank", "prod", "seq", "slot"])
        widths = [int(width) for _, width in fields]
        self.assertEqual(widths, [3, 30, 9, 4, 8, 10])
        self.assertEqual(sum(widths), 64)
        tickets = [(1 << 30) + i for i in (0, 1, -1, -2)] + [1 << 50]
        ranks = {t: i for i, t in enumerate(sorted(tickets))}
        candidates = [(i % 4, tickets[i % 5], i % 512, i % 16, i % 256, i) for i in range(1024)]

        def packed(row):
            key = 0
            for w, value in zip(widths, (row[0], ranks[row[1]], *row[2:])):
                self.assertLess(value, 1 << w)
                key = (key << w) | value
            return key

        self.assertEqual(sorted(candidates, key=packed), sorted(candidates))
        self.assertNotEqual(sorted(tickets), sorted(tickets, key=lambda x: x % (1 << 30)))


if __name__ == "__main__":
    unittest.main()
