"""D16 development reload and dirty settlement. No engine timing."""
from pathlib import Path
from random import Random
from struct import pack
import sys
import unittest
from unittest.mock import patch

if __package__:
    from .experiments import pose
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import pose


class DensePose(unittest.TestCase):
    def test_held_union_full_width_variants_and_overflow(self):
        rng = Random(3816)
        world = [pose._Proxy(i, (i % 64, (i % 3) << 32), pose._pose(i % 256),
                             transform=i % 7 != 0, pose_changed=i % 19 == 0,
                             mesh_changed=i % 23 == 0, transform_added=i % 29 == 0)
                 for i in range(5000)]
        rng.shuffle(world)
        changes = pose._Changes()
        for count in (0, 1, 2, 16, 63, 64, 65, 1, 0):
            keys = [(i, 1 << 32) for i in range(count)]
            if keys:
                changes.commit([(keys[0], (99, 4))], {keys[0]: keys[1:]})
                changes.commit(((key, None) for key in reversed(keys)), {})
            batch = changes.begin()
            expected = [(p.entity, p.pose) for p in world if p.transform and
                        (p.pose_changed or p.mesh_changed or p.transform_added
                         or count > 64 or p.mesh in keys)]
            self.assertEqual(pose._packet(iter(world), changes), expected)
            self.assertTrue(changes.acknowledge(batch))
        self.assertEqual(len(changes.read) + len(changes.write), 2080)

    def test_zero_one_and_dirty_packets_need_no_temporary_index(self):
        changes = pose._Changes()
        p = pose._Proxy(1, (2, 1), pose._pose(1))
        for count in (0, 1, 64):
            changes.commit([((2 + i, 1), None) for i in range(count)], {})
            batch = changes.begin()
            with patch.object(pose, "_keys", wraps=pose._keys) as build:
                pose._packet([p._replace(pose_changed=True)] * 8, changes)
                self.assertEqual(build.call_count, 0)
                pose._packet([p._replace(entity=i) for i in range(8)], changes)
                self.assertEqual(build.call_count, int(count > 1))
            self.assertTrue(changes.acknowledge(batch))

    def test_bad_destination_requires_recoverable_full_resend(self):
        rigs = [pose._Proxy(i, (i, 1), pose._pose(i)) for i in range(4)]
        for invalid in ((True, 1), (0, 1.0), (1 << 32, 2), (1, 1 << 64), (-1, 0), None):
            changes = pose._Changes()
            changes.commit([((0, 1), None)], {(0, 1): [(1, 1), invalid]})
            batch = changes.begin()
            self.assertEqual(len(pose._packet(rigs, changes)), 4)
            self.assertTrue(changes.acknowledge(batch))
            changes.begin()
            self.assertEqual(pose._packet(rigs, changes), [])

    def test_settlement_copies_signed_zero_even_beyond_the_upload_limit(self):
        size = 4097
        dirty = pose._DirtyWords(size)
        data = [(0., -0., 7)] * size
        for i in range(size):
            dirty.mark(i)
            dirty.mark(i)
        [(first, uploaded)] = dirty.flush(data, size - 1)
        self.assertEqual((first, len(uploaded)), (0, size - 1))
        self.assertTrue(all(pack("<ff", a, b) == pack("<ff", 0., -0.) for a, b, _ in uploaded))
        self.assertTrue(all(pack("<ff", a, b) == pack("<ff", -0., -0.) for a, b, _ in data))
        self.assertFalse(any(dirty.words))
        dirty.mark(4096)
        self.assertEqual(list(dirty.indices()), [4096])


if __name__ == "__main__":
    unittest.main()
