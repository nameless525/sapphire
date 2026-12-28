"""D37 §2.2 static eye certificates inside the D11 §4 camera query budget.

Exact integer millimetres in one pinned static frame. The reference scene is
an infinite thin wall at x=100. Both eye corridors are capsules. A batched
group rejection forces the actual fallback path in every counted exposure.
"""
from struct import Struct
from typing import NamedTuple
import unittest


ROW = Struct("<4Q6i2I")
WALL = 100


class Pin(NamedTuple):
    epoch: int = 1
    frame: int = 1
    binding: int = 1
    filters: int = 1


class Eye(NamedTuple):
    camera: tuple
    target: tuple
    radius: int


def corridor(x, radius=10, side=0):
    return Eye((x, 0, 0), (x, side, 1000), radius)


def clearance(eye):
    """Exact minimum signed gap along this entire segment, including end caps."""
    a, b = eye.camera[0], eye.target[0]
    return max(0, WALL - max(a, b), min(a, b) - WALL) - eye.radius


def inside(a, b, limit_squared):
    x, y, z = a[0] - b[0], a[1] - b[1], a[2] - b[2]
    return x*x + y*y + z*z < limit_squared


def proves(reference, gap, eye):
    margin = gap - max(0, eye.radius - reference.radius)
    return (margin > 0 and inside(reference.camera, eye.camera, margin*margin)
            and inside(reference.target, eye.target, margin*margin))


class Camera:
    def __init__(self):
        self.rows = bytearray(16 * ROW.size)
        self.static_visits = self.scene_eyes = self.sweeps = self.groups = 0
        self.calls = 0

    def static_free(self, pin, eye, certify=True):
        """Direct mapping. A slot collision is a miss. Only full walks can fill."""
        if eye.radius < 0:
            raise ValueError("negative radius")
        if certify:
            certify = (eye.radius < 1 << 32 and all(0 <= key < 1 << 64 for key in pin)
                       and all(-(1 << 31) <= v < 1 << 31 for v in eye.camera + eye.target))
        offset = (pin.binding % 16) * ROW.size
        row = ROW.unpack_from(self.rows, offset)
        if certify and pin == row[:4] and row[-1]:
            reference = Eye(row[4:7], row[7:10], row[10])
            if proves(reference, row[-1], eye):
                return True
        self.static_visits += 1
        gap = clearance(eye)
        if certify and 0 < gap < 1 << 32:
            ROW.pack_into(self.rows, offset, *pin, *eye.camera, *eye.target, eye.radius, gap)
        return gap > 0

    def candidate(self, shot, previous, x, *, radius=10, near_extent=0, moving_eye=None,
                  group_blocked=False, certify=True):
        """Validate one displayed sample. The near rectangle translates along x."""
        if self.calls + 4 > 8:
            raise ValueError("query cap")
        self.calls += 4
        self.sweeps += 1
        near_free = clearance(Eye((previous, 0, 0), (x, 0, 0), max(radius, near_extent))) > 0
        # Enclose both endpoints of each translating eye throughout this interval.
        middle = (previous + x) // 2
        envelope = radius + max(x, previous) - middle
        eyes_free = True
        for i, side in enumerate((-30, 30)):
            self.scene_eyes += 1
            static = self.static_free(Pin(binding=2*shot + i + 1),
                                      corridor(middle, envelope, side), certify)
            eyes_free &= static and moving_eye != i
        self.groups += 1
        return near_free and eyes_free and not group_blocked


class CameraTests(unittest.TestCase):
    def test_packed_row_and_strict_wall_bound(self):
        self.assertEqual(len(Camera().rows), 1024)
        trials = 0
        probes = [corridor(x, r) for x in range(-100, 301) for r in (1, 10, 20, 100)]
        for x in range(-100, 301):
            reference = corridor(x)
            gap = clearance(reference)
            if gap <= 0:
                continue
            for eye in probes:
                trials += 1
                if proves(reference, gap, eye):
                    self.assertGreater(clearance(eye), 0)
        self.assertEqual(trials, 609520)

    def test_no_drift_even_on_a_moving_carrier(self):
        camera = Camera()
        # Carrier-local endpoints never move. Static coordinates change every frame.
        for x in range(0, 90, 10):
            self.assertTrue(camera.static_free(Pin(), corridor(x)))
        self.assertTrue(camera.static_free(Pin(), corridor(89)))
        self.assertEqual(camera.static_visits, 1)
        self.assertFalse(camera.static_free(Pin(), corridor(90)))
        self.assertEqual(camera.static_visits, 2)

    def test_entire_segment_radius_and_checked_distance(self):
        eye = corridor(0)
        crossing = eye._replace(target=(200, 0, 1000))
        self.assertTrue(all(clearance(corridor(x)) > 0 for x in (0, 200)))
        self.assertLess(clearance(crossing), 0)
        self.assertFalse(proves(eye, 90, crossing))
        self.assertFalse(proves(eye, 90, eye._replace(camera=(90, 0, 0))))
        self.assertFalse(proves(eye, 90, eye._replace(target=(54, 72, 1000))))
        self.assertTrue(proves(eye, 90, corridor(79, 20)))
        self.assertFalse(proves(eye, 90, corridor(80, 20)))
        self.assertFalse(proves(eye, 90, corridor(0, 101)))
        low, high = (-(1 << 31),)*3, ((1 << 31) - 1,)*3
        self.assertFalse(inside(low, high, ((1 << 32) - 1)**2))

    def test_revisions_and_slot_alias_never_share_a_certificate(self):
        camera = Camera()
        for i, pin in enumerate((Pin(), Pin(epoch=2), Pin(epoch=2, frame=2),
                                 Pin(frame=2, epoch=2, filters=3),
                                 Pin(frame=2, epoch=2, filters=3, binding=17), Pin()), 1):
            self.assertTrue(camera.static_free(pin, corridor(0)))
            self.assertEqual(camera.static_visits, i)

    def test_unrepresentable_coordinates_bypass_cache_without_wrapping(self):
        camera = Camera()
        self.assertTrue(camera.static_free(Pin(), corridor(0)))
        self.assertTrue(camera.static_free(Pin(), corridor(1 << 32)))
        self.assertFalse(camera.static_free(Pin(), corridor(100)))
        self.assertEqual(camera.static_visits, 3)

    def test_glide_at_and_between_samples(self):
        # Linear 350 ms glide in one static frame. Both endpoints are valid cuts.
        camera = Camera()
        for x in (0, 200):
            camera.calls = 0
            self.assertTrue(camera.candidate(0, x, x, radius=1))
        for hz in (120, 60):
            count = 350 * hz // 1000
            positions = [(200*i + count//2) // count for i in range(count+1)]
            if hz == 120:
                self.assertEqual((count, positions[21]), (42, WALL))  # 175 ms
            else:
                self.assertEqual(positions[10:12], [95, 105])
                self.assertTrue(all(clearance(corridor(x, 1)) > 0 for x in positions))
            unsafe = []
            for i, (a, b) in enumerate(zip(positions, positions[1:]), 1):
                camera.calls = 0
                if not camera.candidate(0, a, b, radius=1):
                    unsafe.append(i)
            self.assertEqual(unsafe, [21, 22] if hz == 120 else [11])

    def test_full_path_counts_with_and_without_certification(self):
        for certify in (False, True):
            camera = Camera()
            for frame in range(60):
                camera.calls = 0
                self.assertFalse(camera.candidate(0, 0, -20, group_blocked=True, certify=certify))
                self.assertTrue(camera.candidate(1, 0, 0, certify=certify))
                with self.assertRaises(ValueError):
                    camera.candidate(2, 0, 0)
                self.assertEqual(camera.calls, 8)
            self.assertEqual((camera.sweeps, camera.scene_eyes, camera.groups), (120, 240, 120))
            self.assertEqual(camera.static_visits, 4 if certify else 240)

    def test_moving_blockers_and_failed_fallback_on_warm_rows(self):
        camera = Camera()
        for shot in (0, 1):
            self.assertTrue(camera.candidate(shot, 0, 0))
        camera.calls = 0
        self.assertFalse(camera.candidate(0, 0, 0, moving_eye=0))
        self.assertFalse(camera.candidate(1, 0, 0, moving_eye=1))
        self.assertEqual(camera.static_visits, 4)

    def test_near_corner_clips_even_when_both_eyes_hit_cache(self):
        camera = Camera()
        self.assertTrue(camera.candidate(0, 0, 0, near_extent=99))
        camera.calls = 0
        self.assertFalse(camera.candidate(0, 0, 0, near_extent=100))
        self.assertEqual((camera.sweeps, camera.scene_eyes, camera.static_visits), (2, 4, 2))
        camera.calls = 1  # Preliminary provider call leaves room for just one full candidate.
        self.assertTrue(camera.candidate(1, 0, 0))
        with self.assertRaises(ValueError):
            camera.candidate(0, 0, 0)


if __name__ == "__main__":
    unittest.main()
