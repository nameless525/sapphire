"""D4 ML output placement across history breaks, failed frames and reuse."""
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from .experiments import deformation as d
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import deformation as d


class StreamLayout(unittest.TestCase):
    def test_birth_and_continuity_share_the_entire_physical_map(self):
        pool = d._Placement(True)
        backing = pool.data
        self.assertEqual(len(backing), 3_390_040)
        self.assertEqual(d.LIMIT - len(backing), 17_832)
        self.assertEqual(pool.submit(Random(1), True), 3_198_040)

        def physical_map(birth):
            result = []
            cursor = d.ALIGNMENT
            for i, r in enumerate(pool.ranges):
                header = d.HEADER.unpack_from(backing, cursor)
                n, pairs, width, flags = header
                self.assertEqual(flags, 3 if i < 6 else 2)
                desc = pool.descriptors[i]
                self.assertEqual(desc.velocity_valid, not (birth and i in (9, 10)))
                self.assertEqual(cursor, desc.output_word * 4)
                self.assertEqual(cursor, r.start)
                pos = cursor + 16
                normal = pos + (n - pairs) * width
                outline = normal + 2 * n
                velocity = outline + (2 * (n - pairs) if flags & 1 else 0)
                self.assertEqual(tuple(w * 4 for w in desc.plane_words),
                                 (pos, normal, outline, velocity))
                cursor = velocity + 2 * (n - pairs)
                self.assertEqual(cursor, r.end)
                result.append((header, desc.output_word, desc.plane_words))
            self.assertEqual(cursor + 87_000, len(backing))
            self.assertEqual(len(result), 128)
            return result

        birth = physical_map(True)
        self.assertEqual([4 * row[1] for row in birth[9:12]], [1_272_208, 1_656_224, 2_040_240])
        for end in (1_656_224, 2_040_240):
            self.assertEqual(backing[end - 96_000:end], d.POISON * 96_000)
        pool.retire(pool.reader)
        self.assertEqual(pool.submit(Random(2), False), len(backing))
        self.assertIs(pool.data, backing)
        self.assertEqual(physical_map(False), birth)
        for end in (1_656_224, 2_040_240):
            self.assertNotEqual(backing[end - 96_000:end], d.POISON * 96_000)

    def test_unpresented_writes_survive_until_retirement_and_rebirth(self):
        pool = d._Placement(True)
        pool.submit(Random(3), False)
        failed = pool.reader
        before = bytes(pool.data)
        with self.assertRaises(BufferError):
            pool.submit(Random(4), True)
        self.assertEqual(pool.data, before)
        pool.retire(failed)
        self.assertEqual(pool.submit(Random(4), True), 3_198_040)
        for i in (9, 10):
            r = pool.ranges[i]
            self.assertFalse(pool.descriptors[i].velocity_valid)
            self.assertEqual(pool.data[r.end - 96_000:r.end], before[r.end - 96_000:r.end])
        with self.assertRaises(BufferError):
            pool.retire(failed)
        with self.assertRaises(BufferError):
            pool.submit(Random(5), False)
        pool.retire(pool.reader)
        self.assertEqual(pool.submit(Random(5), False), pool.reserved)

    def test_disabled_velocity_is_never_read_even_for_odd_padding(self):
        planes = d._inputs(Random(6), 5, 2, 4, True, False)
        prefix = d._store(planes, 2, reserve_velocity=True)

        class Guard(bytearray):
            def __getitem__(self, index):
                stop = index.indices(len(self))[1] if isinstance(index, slice) else index % len(self) + 1
                if stop > len(prefix):
                    raise AssertionError("read unwritten tail")
                return super().__getitem__(index)

        out = Guard(prefix + d.POISON * 8)
        desc = d._Descriptor(0, (4, 7, 10, 12), False)
        d._verify_draw(out, planes, desc)
        with self.assertRaisesRegex(AssertionError, "velocity validity"):
            d._verify_draw(out, planes, desc._replace(velocity_valid=True))
        with self.assertRaisesRegex(AssertionError, "physical plane mismatch"):
            d._verify_draw(out, planes, desc._replace(output_word=4))
        with self.assertRaisesRegex(AssertionError, "reader extent"):
            d._verify_draw(prefix, planes, desc)

    def test_admission_uses_continuous_extent_before_birth(self):
        exact = d._Placement(True, 3_390_040)
        self.assertIsNotNone(exact.data)
        for rejected in (d._Placement(True, 3_390_039), d._Placement(False)):
            self.assertIsNone(rejected.data)
            with self.assertRaises(BufferError):
                rejected.submit(Random(7), True)
        dense = d._Placement(False)
        self.assertEqual(dense.dense_birth, 3_323_992)
        self.assertEqual(dense.reserved - d.LIMIT, 108_120)


if __name__ == "__main__":
    unittest.main()
