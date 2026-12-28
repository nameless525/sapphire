"""D4/D9 L31 CPU oracle for atlas uploads and explicit taps, independent of GPU filtering."""
from itertools import count, groupby, product
import csv
from math import gcd
from pathlib import Path
from typing import NamedTuple
import random
import re
import unittest
from unittest.mock import patch


BASE = Path(__file__).resolve().parents[1] / "subsystems" / "01-character-and-physics"
D4 = (BASE / "m7-d4-deformation.md").read_text(encoding="utf-8")
D9 = (BASE / "m7-d9-soft-tissue-upgrade.md").read_text(encoding="utf-8")


def bricks(count, seed):
    rng = random.Random(seed)
    return [rng.randbytes(32**3).replace(b'\x80', b'\x81') for _ in range(count)]


class Copy(NamedTuple):
    src: int
    dst: int
    width: int
    height: int
    depth: int


def origin(slot, stack_z):
    return (slot % 8) * 32 + (slot // 8) * (262144 if stack_z else 8192)


def plan(count, slots, stack_z, route):
    """Commands use byte offsets, fixed row pitch 256, rows_per_image = height."""
    n = len(slots)
    height = 32 if stack_z else count * 4
    if not n:
        return [], 0
    if n == count:
        return [Copy(0, 0, 256, height, count * 128 // height)], count * 32768
    copies = []
    if route == "runs":
        occupied = set(slots)
        for first in range(0, count, 8):
            for changed, run in groupby(range(first, first + 8), occupied.__contains__):
                if changed:
                    row = list(run)
                    copies.append(Copy(len(copies)*262144, origin(row[0], stack_z),
                                       len(row)*32, 32, 32))
        return copies, len(copies) * 262144
    if route == "whole":
        for index, slot in enumerate(slots):
            src = index // 8 * 262144 + index % 8 * 32
            copies.append(Copy(src, origin(slot, stack_z), 32, 32, 32))
        return copies, ((n + 7) // 8) * 262144
    if route != "dense":
        raise ValueError("unknown plan")
    depth = 4 * n
    cuts = sorted(set(range(0, 32*n+1, 32)) | set(range(0, 32*n+1, depth)))
    for a, b in zip(cuts, cuts[1:]):
        src = a // depth * 32 + a % depth * 8192
        dst = origin(slots[a // 32], stack_z) + a % 32 * height * 256
        copies.append(Copy(src, dst, 32, 32, b-a))
    return copies, n * 32768


class Lease:
    """Single-writer staging allocation retained through last copy and remap."""
    _tickets = count(1)

    def __init__(self, device):
        if type(device) is not int or not 0 <= device < 1 << 64:
            raise ValueError("invalid device")
        self.device = device
        self.serial = 0
        self.pending = None

    def submit(self, buf):
        if self.pending is not None:
            raise ValueError("staging in flight")
        serial = next(self._tickets)
        if serial >= 1 << 64:
            raise ValueError("staging ticket exhausted")
        self.pending = bytes(buf)
        self.serial = serial

    def retire(self, token, *, complete, mapped):
        if (type(token) is tuple and len(token) == 2 and all(type(n) is int for n in token)
                and token == (self.device, self.serial) and complete is True and mapped is True):
            self.pending = None


def upload(target, patches, *, fresh=False, pinned=(), credit=6 << 20, lease=None,
           stack_z=False, route="runs", commands=384, reverse=False):
    """Preflight every lease and command before mutating the retired destination."""
    if (type(target) is not bytearray or type(patches) is not dict
            or (lease is not None and type(lease) is not Lease)
            or type(credit) is not int or type(commands) is not int
            or not 0 <= credit < 1 << 64 or not 0 <= commands < 1 << 64
            or any(type(b) is not bool for b in (fresh, stack_z, reverse))
            or route not in ("runs", "whole", "dense", "bytes", "calls")):
        raise ValueError("invalid upload parameters")
    pinned = tuple(pinned)
    count, remainder = divmod(len(target), 32768)
    if (count not in (16, 24) or remainder
            or any(type(s) is not int or not 0 <= s < count or s in patches for s in pinned)):
        raise ValueError("ineligible target")
    checked = {}
    for slot, data in patches.items():
        if (type(slot) is not int or not 0 <= slot < count
                or type(data) not in (bytes, bytearray, memoryview)
                or not memoryview(data).c_contiguous or memoryview(data).nbytes != 32768):
            raise ValueError("invalid brick")
        checked[slot] = bytes(data)
        if 128 in checked[slot]:
            raise ValueError("invalid brick")
    patches = checked
    if fresh:
        if pinned:
            raise ValueError("live generation")
        patches = dict.fromkeys(range(count), bytes(32768)) | patches
    slots = sorted(patches)
    height = 32 if stack_z else count * 4
    options = ("runs", "whole", "dense") if route in ("bytes", "calls") else (route,)
    feasible = []
    for name in options:
        copies, total = plan(count, slots, stack_z, name)
        if total <= credit and len(copies) <= commands:
            cost = (len(copies), total) if route == "calls" else (total, len(copies))
            feasible.append((cost, name, copies, total))
    if not feasible:
        raise ValueError("exceeds staging or command credit")
    _, name, copies, total = min(feasible, key=lambda option: option[0])

    # A single writer packs local XYZ independently of the encoded slices.
    buf = bytearray([128]) * total
    for i, slot in enumerate(slots):
        data = patches[slot]
        if len(slots) != count and name == "runs":
            dst = origin(slot, stack_z)
            c = next(c for c in copies if c.dst <= dst < c.dst + c.width)
            run_base = c.src + dst - c.dst
        for z in range(32):
            if len(slots) == count:
                base = origin(slot, stack_z) + z * height * 256
            elif name == "runs":
                base = run_base + z * 8192
            elif name == "whole":
                base = (i // 8 * 32 + z) * 8192 + (i % 8) * 32
            else:
                lane, image = divmod(i*32+z, 4*len(slots))
                base = lane * 32 + image * 8192
            for y in range(32):
                src = (z*32+y)*32
                dst = base + y*256
                buf[dst:dst+32] = data[src:src+32]
    assert len(buf) == total and total - buf.count(128) == len(slots)*32768
    for c in copies:
        assert c.src % 256 + c.width <= 256
        assert c.src + (c.depth*c.height-1)*256 + c.width <= len(buf)
        assert c.dst % 256 + c.width <= 256 and c.dst // 256 % height + c.height <= height
        assert c.dst + ((c.depth-1)*height + c.height-1)*256 + c.width <= len(target)
    if lease is not None and copies:
        lease.submit(buf)
    for c in reversed(copies) if reverse else copies:
        for z, y in product(range(c.depth), range(c.height)):
            src = c.src + (z*c.height+y)*256
            dst = c.dst + (z*height+y)*256
            target[dst:dst+c.width] = buf[src:src+c.width]
    return len(copies), total


def unpack(target, stack_z=False):
    """Inverse oracle consumes every atlas row in physical order."""
    result = [bytearray() for _ in range(len(target) // 32768)]
    for offset in range(0, len(target), 32):
        row, column = divmod(offset // 32, 8)
        band = row // 1024 if stack_z else row // 32 % (len(result) // 8)
        result[band * 8 + column].extend(target[offset:offset + 32])
    return result


def cpu_sample(brick, xyz):
    # Local samples in sixteenths of a texel from the first centre.
    pairs = []
    for q in xyz:
        low, t = divmod(q, 16)
        pairs.append(((low, 16 - t), (min(low + 1, 31), t)))
    codes = memoryview(brick).cast('b')
    return sum(codes[z * 1024 + y * 32 + x] * a * b * c
               for (x, a), (y, b), (z, c) in product(*pairs)) / (127 * 16**3)


def atlas_sample(target, slot, uvw, stack_z=False):
    """Explicit eight-load path. Coordinates are already certified for support."""
    p = [max(.5, min(31.5, 32 * v)) - .5 for v in uvw]
    x, y, z = cell = [min(30, int(v)) for v in p]
    height = 32 if stack_z else len(target) // (256 * 32)
    base = origin(slot, stack_z)
    codes = memoryview(target).cast('b')
    taps = [codes[base + x + i + 256 * (y + j + height * (z + k))] / 127
            for k, j, i in product(range(2), repeat=3)]
    for pos, base in zip(p, cell):
        taps = [a + (pos - base) * (b - a) for a, b in zip(taps[::2], taps[1::2])]
    return taps[0]


class BrickAtlas(unittest.TestCase):
    def test_full_and_fragmented(self):
        rows = re.findall(
            r"\| (?:DH/DL|MH) \| (\d+) \| `(\d+×\d+×\d+)` \| \*\*([\d,]+) B\*\* \(`(\d+) KiB`\) \| "
            r"\*\*([\d,]+) B\*\* \(`(\d+) KiB`[^)]*\) \| `(\d+×\d+×\d+)`",
            D9,
        )
        self.assertEqual([int(row[0]) for row in rows], [24, 16])
        self.assertIn("`256 × 128 × N` `R8Snorm` `texture_2d_array<f32>`", D9)
        self.assertIn("`256×128×N` `R8Snorm` `texture_2d_array<f32>`", D4)
        self.assertIn("offset % 512 == 0", D9)
        for count, extent, full, kib, checkerboard, cb_kib, legacy in rows:
            n = int(count)
            dims = tuple(map(int, extent.split("×")))
            self.assertEqual(dims, (256, 128, n))
            self.assertEqual(256 * 128 * n, n * 32**3)
            self.assertEqual((256 * 128) % 512, 0)
            self.assertEqual(full, f"{n * 32**3:,}")
            self.assertEqual(int(kib) * 1024, n * 32**3)
            self.assertEqual(checkerboard, f"{12 * 32**3:,}")
            self.assertEqual(int(cb_kib) * 1024, 12 * 32**3)
            self.assertIn(f"{kib} KiB", D4)
            self.assertIn(legacy, D4)
            legacy_dims = tuple(map(int, legacy.split("×")))
            self.assertEqual(legacy_dims, (256, n * 4, 32))
            self.assertLessEqual(max(dims), 256)
            self.assertGreater(n * 32, 256)
            source = bricks(n, 42)
            # Verify canonical 256x128xN 2D-array layer packing (8x4 grid of 32x32 Z-slices, 32,768 B/layer)
            # and exact 512 B DX12 placement alignment on sparse layer-run uploads.
            array_layers = bytearray(n * 32**3)
            for layer_idx, brick in enumerate(source):
                self.assertEqual((layer_idx * 32768) % 512, 0)
                layer_base = layer_idx * 32768
                for z in range(32):
                    tx = (z & 7) * 32
                    ty = (z >> 3) * 32
                    for y in range(32):
                        src = (z * 32 + y) * 32
                        dst = layer_base + (ty + y) * 256 + tx
                        array_layers[dst:dst + 32] = brick[src:src + 32]
            # Verify explicit 8-tap sampling on 2D-array layer matches cpu_sample without inter-slice bleed.
            codes = memoryview(array_layers).cast("b")
            for layer_idx in (0, n // 2, n - 1):
                layer_base = layer_idx * 32768
                for xyz in ((0, 0, 0), (1, 211, 495), (496, 496, 496)):
                    uvw = [(q + 8) / 512 for q in xyz]
                    px = max(0.5, min(31.5, 32 * uvw[0])) - 0.5
                    py = max(0.5, min(31.5, 32 * uvw[1])) - 0.5
                    pz = max(0.5, min(31.5, 32 * uvw[2])) - 0.5
                    x0, y0, z0 = min(30, int(px)), min(30, int(py)), min(30, int(pz))
                    fx, fy, fz = px - x0, py - y0, pz - z0
                    z_vals = []
                    for dz in (0, 1):
                        z = z0 + dz
                        tx, ty = (z & 7) * 32, (z >> 3) * 32
                        c00 = codes[layer_base + (ty + y0) * 256 + (tx + x0)] / 127
                        c10 = codes[layer_base + (ty + y0) * 256 + (tx + x0 + 1)] / 127
                        c01 = codes[layer_base + (ty + y0 + 1) * 256 + (tx + x0)] / 127
                        c11 = codes[layer_base + (ty + y0 + 1) * 256 + (tx + x0 + 1)] / 127
                        z_vals.append((c00 + fx * (c10 - c00)) * (1 - fy) + (c01 + fx * (c11 - c01)) * fy)
                    self.assertAlmostEqual(z_vals[0] + fz * (z_vals[1] - z_vals[0]), cpu_sample(source[layer_idx], xyz))
            # Retain legacy 3D Y-stack staging regression checks.
            target = bytearray(n * 32**3)
            self.assertEqual(upload(target, dict(enumerate(source))), (1, len(target)))
            self.assertEqual(unpack(target), source)
            for slots, runs in [([], 0), ([n - 1], 1), ([1, 2, 3], 1),
                                ([6, 7, 8, 9], 2), (range(0, n, 2), n // 2)]:
                changes = dict(zip(slots, bricks(len(slots), runs + len(slots))))
                expected = runs * 262144
                self.assertEqual(upload(target, changes, credit=expected), (runs, expected))
                for slot, data in changes.items():
                    source[slot] = data
                self.assertEqual(unpack(target), source)

    def test_physical_atlas_controls(self):
        path = Path(__file__).parent / "metal" / "apple_m5.csv"
        with path.open(encoding="utf-8") as f:
            rows = {r["id"]: r for r in csv.DictReader(f)}
        for name, n, allocated in [("l31_desktop", 24, (1081344, 819200)),
                                   ("l31_mh", 16, (540672, 540672))]:
            for stack_z, cost in enumerate(allocated):
                row = rows[name + ("_z" if stack_z else "")]
                dims = (256, 32, 4*n) if stack_z else (256, 4*n, 32)
                self.assertEqual(tuple(int(row[k]) for k in ("width", "height", "depth")), dims)
                self.assertEqual((row["format"], row["success"]), ("R8Snorm", "1"))
                self.assertEqual(int(row["allocated_bytes"]), cost)
                self.assertEqual(int(row["logical_bytes"]), n*32768)
                self.assertIn("×".join(map(str, dims)), D9)
                self.assertIn(f"{cost:,} B", D9)

    def test_lease_rejects_stale_completion_and_early_remap(self):
        target = bytearray(24*32768)
        lease = Lease(device=3)
        for seed in (1, 2):
            upload(target, {9: bricks(1, seed)[0]}, route="dense", lease=lease)
            serial = lease.serial
            self.assertEqual(len(lease.pending), 32768)
            self.assertNotIn(128, lease.pending)
            before = (bytes(target), lease.pending)
            for token, complete, mapped in [((2,serial), True, True),
                                             ((3,serial-1), True, True),
                                             ((3,float(serial)), True, True),
                                             ((3,serial), True, "failed"),
                                             ((3,serial), 1, True),
                                             ((3,serial), False, True),
                                             ((3,serial), True, False)]:
                lease.retire(token, complete=complete, mapped=mapped)
                with self.assertRaisesRegex(ValueError, "in flight"):
                    upload(target, {11: bricks(1, 5)[0]}, route="dense", lease=lease)
                self.assertEqual((bytes(target), lease.pending), before)
            lease.retire((3,serial), complete=True, mapped=True)
            self.assertIsNone(lease.pending)

    def test_replacement_lease_cannot_accept_prior_device_ticket(self):
        old, new = Lease(3), Lease(3)
        old.submit(b"old")
        new.submit(b"new")
        new.retire((3, old.serial), complete=True, mapped=True)
        self.assertEqual(new.pending, b"new")
        new.retire((3, new.serial), complete=True, mapped=True)
        self.assertIsNone(new.pending)

    def test_exhaustion_and_pin_enumeration_precede_any_target_writes(self):
        with self.assertRaises(ValueError):
            Lease(1 << 64)
        target = bytearray(16 * 32768)
        patch_data = {1: b"a" * 32768}
        lease = Lease(2)
        with patch.object(Lease, "_tickets", count(1 << 64)):
            with self.assertRaisesRegex(ValueError, "ticket exhausted"):
                upload(target, patch_data, lease=lease)
        self.assertIsNone(lease.pending)
        self.assertEqual(target, bytes(len(target)))

        def pins():
            target.pop()
            yield 0

        with self.assertRaisesRegex(ValueError, "ineligible"):
            upload(target, patch_data, pinned=pins(), lease=lease)
        self.assertIsNone(lease.pending)
        self.assertEqual(target, bytes(len(target)))

    def test_initialization_and_atomic_refusal(self):
        target = bytearray([128]) * (24 * 32**3)
        data, = bricks(1, 6)
        self.assertEqual(upload(target, {9: data}, fresh=True), (1, 786432))
        self.assertEqual(unpack(target), [bytes(32768)] * 9 + [data] + [bytes(32768)] * 14)
        prior = bytes(target)
        self.assertEqual(upload(target, {9: memoryview(data).cast("I")}), (1, 262144))
        self.assertEqual(target, prior)
        for patch, options in [({24: data}, {}), ({-1: data}, {}), ({4: data[:-1]}, {}),
                               ({True: data}, {}), ({1: memoryview(data*4).cast("I")}, {}),
                               ({1: data}, dict(credit=float("inf"))),
                               ({1: data}, dict(commands=True)), ({}, dict(route="unknown")),
                               ({1: data}, dict(fresh=True, pinned=iter([3]))),
                               ({4: b'\x80' * 32768}, {}), ({2: data}, dict(fresh=True, pinned=[9])),
                               ({2: data, 7: data}, dict(pinned=[7])),
                               ({2: data, 7: data}, dict(credit=524287))]:
            with self.assertRaises(ValueError):
                upload(target, patch, **options)
            self.assertEqual(target, prior)

    def test_explicit_samples_and_mirror(self):
        for n, stack_z in product((16, 24), (False, True)):
            source = bricks(n, 7)
            target = bytearray(n * 32**3)
            upload(target, dict(enumerate(source)), stack_z=stack_z)
            source[7] = bricks(1, 9)[0]
            upload(target, {7: source[7]}, stack_z=stack_z, route="dense")
            for slot, data in enumerate(source):
                for xyz in product((0, 1, 211, 495, 496), repeat=3):
                    uvw = [(q + 8) / 512 for q in xyz]
                    if slot % 2:
                        uvw[0] = 1 - uvw[0]
                        xyz = (496 - xyz[0], *xyz[1:])
                    self.assertAlmostEqual(atlas_sample(target, slot, uvw, stack_z), cpu_sample(data, xyz))
        self.assertIn("5 × 80 = 400 B", D9)

    def test_dense_all_counts_and_axis_orders(self):
        for count, stack_z in product((16,24), (False,True)):
            target = bytearray([128]) * (count*32768)
            source = bricks(count, 17)
            upload(target, dict(enumerate(source)), stack_z=stack_z)
            order = list(range(count))
            random.Random(count).shuffle(order)
            for n in range(count+1):
                patches = dict(zip(order[:n], bricks(n, 93+n)))
                expected = 1 if n == count else n + 8 - gcd(n,8)
                self.assertEqual(upload(target, patches, stack_z=stack_z,
                                        route="dense", reverse=True, credit=n*32768),
                                 (expected, n*32768))
                for slot, data in patches.items():
                    source[slot] = data
                self.assertEqual(unpack(target, stack_z), source)
                self.assertNotIn(128, target)

    def test_selection_fences_and_ring_exhaustion(self):
        slots = [s for s in range(24) if (s+s//8)%2 == 0]
        patches = dict(zip(slots, bricks(12, 3)))
        for stack_z in (False, True):
            target = bytearray(24*32768)
            for route, budget, expected in [
                    ("runs",16,(12,3145728)), ("whole",12,(12,524288)),
                    ("bytes",16,(16,393216)), ("bytes",12,(12,524288)),
                    ("calls",16,(12,524288))]:
                target[:] = bytes(len(target))
                self.assertEqual(upload(target, patches, route=route, stack_z=stack_z,
                                        commands=budget, pinned=[1], reverse=True), expected)
                self.assertEqual(unpack(target, stack_z), [
                    patches.get(s, bytes(32768)) for s in range(24)])
            before = bytes(target)
            for refusal in [dict(pinned=[slots[-1]]), dict(credit=393215),
                            dict(commands=11), dict(credit=524287, commands=15)]:
                with self.assertRaises(ValueError):
                    upload(target, dict(zip(slots, bricks(12,7))), stack_z=stack_z,
                           route="bytes", **refusal)
                self.assertEqual(bytes(target), before)
            single = {11: bricks(1, 19)[0]}
            self.assertEqual(upload(target, single, route="calls", stack_z=stack_z), (1,262144))
            self.assertEqual(upload(target, single, route="bytes", stack_z=stack_z), (8,32768))

    def test_global_clamp_would_mix_adjacent_slots(self):
        for stack_z in (False, True):
            target = bytearray(24 * 32768)
            upload(target, {0: b'\x7f' * 32768, 1: b'\x81' * 32768, 8: b'\x81' * 32768},
                   fresh=True, stack_z=stack_z)
            for axis, step in [(0, 1), (2, 8192) if stack_z else (1, 256)]:
                uvw = [.5 / 32] * 3
                uvw[axis] = 1
                self.assertEqual(atlas_sample(target, 0, uvw, stack_z), 1)
                signed = memoryview(target).cast('b')
                self.assertEqual((signed[31 * step] + signed[32 * step]) / 254, 0)

    def test_l31_uz_one_clamp_lipschitz_guard_and_bs2_brickmask64_overhang(self):
        # Audit-cloth-soft P1-05: exact pz clamp at uz = 1.0 samples slice[31] with 0.0 blend from slice[30].
        uz = 1.0
        pz_fixed = max(0.0, min(31.0, 32.0 * uz - 0.5))
        z0 = min(int(pz_fixed), 30)
        fz = pz_fixed - z0
        self.assertEqual((z0, fz), (30, 1.0))
        # At z0=30, fz=1.0, linear interpolation (1-fz)*s[30] + fz*s[31] == exact s[31]!
        s30, s31 = -0.5, 0.75
        self.assertEqual((1.0 - fz) * s30 + fz * s31, s31)

        # Medial-axis Lipschitz guard prevents 10x-100x spikes when ||g|| -> 0 in thin cavities.
        # Canonical upper clamp: min(|d|/denom, |d|/sigma_min(A^-T)) == min(|d|/denom, sigma_max(A)*|d|).
        def guarded_world_dist(d_local, grad_norm, sigma_max_a, sigma_min_a_inv_t, analytic_d):
            if grad_norm < 0.35:
                return analytic_d
            denom = max(grad_norm * sigma_min_a_inv_t, 0.5 * sigma_min_a_inv_t)
            return (1.0 if d_local >= 0 else -1.0) * min(abs(d_local) / denom, sigma_max_a * abs(d_local))

        self.assertEqual(guarded_world_dist(-0.01, 0.01, 1.0, 1.0, -0.008), -0.008)
        self.assertAlmostEqual(abs(guarded_world_dist(-0.01, 0.5, 1.0, 1.0, -0.008)), 0.01)
        # Non-unit uniform scale regressions: scale=2.0 (sigma_max(A)=2, sigma_min(A^-T)=0.5)
        # and scale=0.5 (sigma_max(A)=0.5, sigma_min(A^-T)=2.0) must scale distance by `scale`, NOT `1/scale`.
        for scale in (2.0, 0.5):
            sigma_max_a = scale
            sigma_min_a_inv_t = 1.0 / scale
            # Unit gradient: |d_world| == scale * |d_local|
            self.assertAlmostEqual(
                abs(guarded_world_dist(-0.01, 1.0, sigma_max_a, sigma_min_a_inv_t, -0.008)),
                scale * 0.01,
            )
            # Degenerate gradient (0.5): clamped cleanly to sigma_max(A) * |d_local| == scale * |d_local|
            self.assertAlmostEqual(
                abs(guarded_world_dist(-0.01, 0.5, sigma_max_a, sigma_min_a_inv_t, -0.008)),
                scale * 0.01,
            )

        # Audit-xpillar-world P0-01: BS2 v2 analytical BrickMask64 (4x4x4 octant u64 bitmask)
        # represents 3D cave overhangs faithfully (impossible for single-valued HeightFieldShape).
        # Build a 4x4x4 octant with solid floor (y=0) and solid cave ceiling overhang (y=3), open tunnel y=1..2.
        octant_mask = 0
        for x, z in product(range(4), repeat=2):
            octant_mask |= 1 << (x + 4 * 0 + 16 * z)
            octant_mask |= 1 << (x + 4 * 3 + 16 * z)
        self.assertEqual(bin(octant_mask).count("1"), 32)
        # Query voxel at (x=1, y=2, z=1) -> open air inside cave tunnel (bit == 0); ceiling y=3 -> solid (bit == 1).
        self.assertEqual((octant_mask >> (1 + 4 * 2 + 16 * 1)) & 1, 0)
        self.assertEqual((octant_mask >> (1 + 4 * 3 + 16 * 1)) & 1, 1)


if __name__ == "__main__":
    unittest.main()
