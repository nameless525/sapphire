"""D9 horizontal grouping at the dense R8Snorm staging byte floor."""
from math import gcd
from pathlib import Path
import random
import sys
import unittest

if __package__:
    from . import test_m7_bricks as atlas
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_bricks as atlas


def strips(count, slots):
    if (type(count) is not int or count not in (16, 24)
            or any(type(s) is not int or not 0 <= s < count for s in slots)):
        raise ValueError("slot domain")
    if sorted(set(slots)) != list(slots):
        raise ValueError("slot order")
    runs = []
    for i, slot in enumerate(slots):
        if i == 0 or slot % 8 == 0 or slot != slots[i-1] + 1:
            runs.append(0)
        runs[-1] += 1
    return gcd(8, *runs)


def grouped(count, slots, stack_z):
    if type(stack_z) is not bool:
        raise ValueError("orientation")
    k = strips(count, slots)
    n = len(slots)
    if not n or n == count:
        return atlas.plan(count, slots, stack_z, "dense")
    depth = 4*n
    height = 32 if stack_z else count*4
    rows = []
    t = 0
    while t < 32*(n//k):
        strip, z = divmod(t, 32)
        lane, q = divmod(t, depth)
        size = min(depth-q, 32-z)
        src = 32*k*lane + q*8192
        dst = atlas.origin(slots[strip*k], stack_z) + z*height*256
        rows.append(atlas.Copy(src, dst, 32*k, 32, size))
        t += size
    return rows, n*32768


def apply_grouped(target, patches, stack_z, *, credit, commands, pinned=(), lease=None):
    """Fill by individual slot, then run the independently generated copies backwards."""
    if (type(target) is not bytearray or type(patches) is not dict
            or type(credit) is not int or type(commands) is not int
            or any(type(i) is not int for i in patches)):
        raise ValueError("invalid upload parameters")
    count = len(target)//32768
    slots = sorted(patches)
    rows, total = grouped(count, slots, stack_z)
    if count*32768 != len(target) or any(
            type(i) is not int or not 0 <= i < count or i in patches for i in pinned):
        raise ValueError("ineligible target")
    if len(rows) > commands or total > credit:
        raise BufferError("credit")
    if not slots or len(slots) == count:
        return atlas.upload(target, patches, stack_z=stack_z, credit=credit,
                            commands=commands, lease=lease)
    buf = bytearray([128])*total
    height = 32 if stack_z else count*4
    k = strips(count, slots)
    for i, slot in enumerate(slots):
        data = patches[slot]
        if (type(data) not in (bytes, bytearray, memoryview)
                or not memoryview(data).c_contiguous or memoryview(data).nbytes != 32768):
            raise ValueError("invalid brick")
        data = memoryview(data).cast("B")
        if 128 in data:
            raise ValueError("invalid brick")
        for z in range(32):
            lane, q = divmod(32*(i//k)+z, 4*len(slots))
            base = q*8192 + 32*(lane*k + i%k)
            for y in range(32):
                offset = base + 256*y
                start = (z*32 + y)*32
                buf[offset:offset+32] = data[start:start+32]
    if len(buf) != total or 128 in buf:
        raise ValueError("staging holes")
    for c in rows:
        for base, h, limit in ((c.src, 32, total), (c.dst, height, len(target))):
            if (base % 256 + c.width > 256 or base//256 % h + c.height > h
                    or base + ((c.depth-1)*h + c.height-1)*256 + c.width > limit):
                raise ValueError("command bounds")
    if lease is not None:
        lease.submit(buf)
    for c in reversed(rows):
        for z in range(c.depth):
            for y in range(c.height):
                src = c.src + (z*c.height+y)*256
                dst = c.dst + (z*height+y)*256
                target[dst:dst+c.width] = buf[src:src+c.width]
    return len(rows), total


class DeformUpload(unittest.TestCase):
    def test_grouped_and_ordinary_copies_share_the_same_lease(self):
        image = bytearray(16*32768)
        lease = atlas.Lease(11)
        grouped_patches = dict(enumerate(atlas.bricks(4, 873)))
        opts = dict(credit=131072, commands=2, stack_z=False, lease=lease)
        atlas.upload(image, {6: bytes(32768)}, lease=lease)
        old = (11, lease.serial)
        with self.assertRaisesRegex(ValueError, "in flight"):
            apply_grouped(image, grouped_patches, **opts)
        self.assertFalse(any(image))
        lease.retire(old, complete=True, mapped=True)
        self.assertEqual(apply_grouped(image, grouped_patches, **opts), (2, 131072))
        expected = image.copy()
        self.assertEqual(len(lease.pending), 131072)
        lease.retire(old, complete=True, mapped=True)
        with self.assertRaisesRegex(ValueError, "in flight"):
            atlas.upload(image, {0: bytes(32768)}, lease=lease)
        self.assertEqual(image, expected)
        lease.retire((11, lease.serial), complete=True, mapped=True)
        self.assertIsNone(lease.pending)

    def test_grouped_uses_same_units_and_preflight_as_dense(self):
        image = bytearray(16*32768)
        data = bytes([15])*32768
        opts = dict(credit=65536, commands=4, stack_z=True)
        for invalid in (dict(credit=float("nan")), dict(commands=float("nan")),
                        dict(stack_z=1), dict(pinned=(-1,)), dict(pinned=(16,))):
            with self.assertRaises(ValueError):
                apply_grouped(image, {0: data, 1: data}, **(opts | invalid))
            self.assertFalse(any(image))
        for invalid in (memoryview(data*2).cast("H"), memoryview(data*2)[::2]):
            with self.assertRaises(ValueError):
                apply_grouped(image, {0: data, 1: invalid}, **opts)
            self.assertFalse(any(image))
        patches = {0: data, 1: memoryview(data).cast("H")}
        control = image.copy()
        atlas.upload(control, patches, stack_z=True, route="dense")
        self.assertEqual(apply_grouped(image, patches, **opts), (4, 65536))
        self.assertEqual(image, control)

    def test_dense_floor_for_all_subset_sizes_and_group_widths(self):
        rng = random.Random(818)
        for count in (16, 24):
            images = atlas.bricks(count, count)
            for stack_z in (False, True):
                data = bytearray(count*32768)
                previous = [bytes(32768)]*count
                for k in (1, 2, 4, 8):
                    for n in range(0, count+1, k):
                        groups = rng.sample(range(0, count, k), n//k)
                        slots = sorted(first+j for first in groups for j in range(k))
                        patches = {s: images[(s+k+n) % count] for s in slots}
                        rows, total = grouped(count, slots, stack_z)
                        dense, charged = atlas.plan(count, slots, stack_z, "dense")
                        self.assertEqual(total, charged)
                        self.assertLessEqual(len(rows), len(dense))
                        if 0 < n < count:
                            width = strips(count, slots)
                            self.assertEqual(len(rows), (n+8-gcd(n, 8))//width)
                            if width == 1:
                                self.assertEqual(rows, dense)
                        self.assertEqual(apply_grouped(data, patches, stack_z, credit=charged,
                                                       commands=len(rows)), (len(rows), charged))
                        for i, image in patches.items():
                            previous[i] = image
                        self.assertEqual(atlas.unpack(data, stack_z), previous)

    def test_separate_bands_and_no_room_for_whole_slabs(self):
        for n in (8, 12):
            slots = [i for i in range(24) if i % 8 < 4][:n]
            patches = dict(zip(slots, atlas.bricks(n, n)))
            for stack_z in (True, False):
                reference = bytearray(24*32768)
                data = bytearray(reference)
                credit = n*32768
                dense = atlas.upload(reference, patches, stack_z=stack_z, route="bytes", credit=credit)
                self.assertEqual(dense, (n if n == 8 else 16, credit))
                commands = dense[0]//4
                for bad in (dict(credit=credit-1), dict(commands=commands-1),
                            dict(pinned=slots[-1:])):
                    with self.assertRaises((ValueError, BufferError)):
                        apply_grouped(data, patches, stack_z,
                                      **(dict(commands=commands, credit=credit) | bad))
                    self.assertFalse(any(data))
                self.assertEqual(apply_grouped(data, patches, stack_z, commands=commands,
                                               credit=credit), (commands, credit))
                self.assertEqual(data, reference)
                # With enough room, ordinary runs still cost one command per band.
                self.assertEqual(atlas.upload(reference, patches, stack_z=stack_z, route="calls"),
                                 (n//4, n//4 * 262144))

    def test_no_strip_crosses_a_hole_or_wraps_a_band(self):
        for slots in ([7, 8], [0, 2], [0, 1, 2, 3, 8], list(range(0, 24, 2))):
            self.assertEqual(strips(24, slots), 1)
        for bad in ([1, 0], [0, 0], [True], [-1], [24]):
            with self.assertRaises(ValueError):
                grouped(24, bad, True)


if __name__ == "__main__":
    unittest.main()
