"""Independent admission arithmetic and retained contact identity for D7 and D8."""
from dataclasses import dataclass, replace
from itertools import permutations
import unittest


# Per-manager bounds from the separate-store ABI. The packed path keeps
# both record limits even though the array can now take shorter entries.
MAX_M = (2**32-1)//164 - 32
MAX_C = (2**32-1)//504  # Dynamic/Dynamic constraint with four points


def admit(m, extra, points):
    if (type(m) is not int or type(extra) is not int or not 1 <= m <= MAX_M
            or not 0 <= extra <= 3*m or len(points) > m
            or any(type(n) is not int or not 0 <= n <= 4 for n in points)):
        raise ValueError("invalid manifold profile")
    sizes = [(80, 80, 108, 136, 164)[n] for n in points]
    if sum(sizes) - 80*len(points) > 28*extra:
        raise ValueError("extra point quota")
    return sizes


def footprint(m, extra=None):
    """P=C=M, two generations, include header and incremental world metadata."""
    # Both P and C have a four-entry minimum. A larger M needs a separate
    # solver limit and bucket quote, even if the manifold store itself fits.
    if type(m) is not int or not 4 <= m <= MAX_C:
        raise ValueError("effective P=C=M outside native range")
    buckets = 2 * 4 * (1 << (m-1).bit_length())
    if extra is None:
        array, world = 164*m, 32
    else:
        admit(m, extra, ())
        array, world = 80*m + 28*extra, 64
    payload = 2*(40*m + array + buckets)
    total = payload + 8*16 + world
    return payload, total, (total+16383)//16384


class PackedTests(unittest.TestCase):
    def test_equal_store_and_solver_limits(self):
        self.assertEqual(MAX_C, 8_521_760)
        self.assertEqual(footprint(4, 0), (1024, 1216, 1))
        for extra in (None, 0):
            self.assertGreater(footprint(MAX_C, extra)[0], 0)
            for m in (False, 0, 1, 3, 4., MAX_C+1, MAX_M):
                self.assertRaises(ValueError, footprint, m, extra)
        # Only the equal profile has C=M. A separately sized manifold
        # array still permits larger counts under the original ABI.
        self.assertEqual(admit(MAX_M, 3, (4,)), [164])

    def test_all_mixed_permutations_and_final_ccd(self):
        for points in permutations(range(5)):
            sizes = admit(5, 6, points)
            counter = 0
            cursor = 0
            for n, size in zip(points, sizes):
                self.assertEqual((counter >> 32)*80 + (counter & 0xffffffff)*28, cursor)
                self.assertEqual(cursor % 4, 0)
                counter += (1 << 32) + max(0, n-1)
                cursor += size
            self.assertEqual(cursor, 568)
            self.assertRaises(ValueError, admit, 5, 5, points)
        # Four body-pair manifolds consume six extras. The final CCD key
        # needs a fifth record even though it adds no points or solver row.
        self.assertEqual(sum(admit(4, 6, [1, 2, 3, 4])), 488)
        self.assertRaises(ValueError, admit, 4, 6, [1, 2, 3, 4, 0])
        self.assertRaises(ValueError, admit, 5, 6, [4]*3)
        self.assertRaises(ValueError, admit, 3, 3, [0]*4)  # would fit by bytes alone
        for bad in (-1, 5, 0.5, True):
            self.assertRaises(ValueError, admit, 3, 6, [bad])

    def test_pages_and_full_point_fallback(self):
        self.assertEqual(footprint(1024), (434176, 434336, 27))
        self.assertEqual(footprint(1024, 6), (262480, 262672, 17))
        self.assertEqual(footprint(1024, 3072), (434176, 434368, 27))
        self.assertEqual(footprint(1024, 289)[1], 17*16384-8)
        self.assertEqual(footprint(1024, 290)[2], 18)
        self.assertRaises(ValueError, admit, 1024, 6, [4]*1024)
        self.assertEqual(sum(admit(1024, 3072, [4]*1024)), 164*1024)

    def test_concurrent_overshoot_cannot_carry_into_record_count(self):
        # Worst case if all 32 prechecks pass before any writer adds.
        used = ((MAX_M-1) << 32) + 3*(MAX_M-1)
        used += 32*((1 << 32)+3)
        self.assertEqual(used >> 32, MAX_M+31)
        self.assertEqual(used & 0xffffffff, 3*(MAX_M+31))
        self.assertLess(used, 2**64)
        self.assertLess((MAX_M+32)*164, 2**32)
        self.assertRaises(ValueError, admit, MAX_M+1, 0, [])


@dataclass(frozen=True)
class Binding:
    live: tuple
    cached: tuple
    impulse: int

    def rotate(self, *, advances, touching):
        """One stable native ID and child path. Identities include lease generation."""
        if not advances:
            return self, ()
        current = self.live if touching else None
        old = self.cached
        if old == current:
            return self, ()
        events = (("removed", old),) if old else ()
        if current:
            events += (("added", current),)
        return replace(self, cached=current, impulse=0), events


class ContactLifetimeTests(unittest.TestCase):
    def test_hold_rebind_pause_and_idle_retirement(self):
        a, b, again = (4, 8), (9, 2), (4, 9)
        initial = Binding(a, a, 17)
        first = replace(initial, live=b)
        for touching in (False, True):
            self.assertEqual(first.rotate(advances=False, touching=touching), (first, ()))
        restored = replace(first)
        last = replace(restored, live=again)
        # B never reached a write generation. A retires under its old lease,
        # even if A's actor ID has returned before cache turnover.
        end, events = last.rotate(advances=True, touching=True)
        self.assertEqual(events, (("removed", a), ("added", again)))
        self.assertEqual(end.impulse, 0)
        self.assertEqual(end.rotate(advances=True, touching=True), (end, ()))
        # Positive idle Update, no listener and no active bodies.
        idle, events = last.rotate(advances=True, touching=False)
        self.assertEqual(events, (("removed", a),))
        self.assertEqual(idle.rotate(advances=True, touching=False), (idle, ()))
        self.assertEqual(idle.rotate(advances=True, touching=True)[0], end)


if __name__ == "__main__":
    unittest.main()
