"""AN2 / FM4 center motion. CPU controls for precision and prior hull reconstruction."""
from math import isfinite, sqrt
from struct import Struct
import unittest


HALF, SINGLE, OCT, XYW = map(Struct, ("<e", "<f", "<bb", "<fff"))
EXTENT = (3840, 2160)


def f(value):
    return SINGLE.unpack(SINGLE.pack(value))[0]


def motion(current, previous, *, matched=True, live=False):
    """Clip XYW at the same material point, already perspective interpolated."""
    if not all(map(isfinite, current + previous)):
        raise ValueError("nonfinite projection")
    if not matched or min(current[2], previous[2]) <= 0:
        return (0., 0.), False
    result = []
    for i, scale in enumerate((.5, -.5)):
        uv = f(f(f(current[i]/current[2]) - f(previous[i]/previous[2])) * scale)
        if live:
            uv = HALF.unpack(HALF.pack(uv))[0]
        result.append(f(uv * EXTENT[i]))
    return tuple(result), True


def hull(position, code, pixels):
    """M6 outline_clip subset. Unit scale, zero flattening and Z bias, square pixels.

    The normalized XY of the decoded octahedral normal determines the offset.
    Only non-axial normals occur in this control. Positions are pre-extrusion clip XYW.
    """
    x, y = (f(v/127) for v in code)
    t = max(0., -f(f(1-abs(x))-abs(y)))
    x, y = (f(v + (-t if v >= 0 else t)) for v in (x, y))
    length = f(sqrt(f(f(x*x) + f(y*y))))
    w = position[2]
    xy = tuple(f(position[i] + f(f(v/length)*f(2*pixels*w/EXTENT[i])))
               for i, v in enumerate((x, y)))
    return *xy, w


class CinemaMotionTests(unittest.TestCase):
    def test_widening_live_uv_cannot_recover_a_4k_pan(self):
        def clip(pixel):
            return f(pixel/1920-1), 0., 1.
        a, b = clip(500.125), clip(3300.5)
        self.assertEqual(motion(b, a), ((2800.375, 0.), True))
        self.assertEqual(motion(b, a, live=True), ((2801.25, 0.), True))
        self.assertEqual(motion(a, b), ((-2800.375, 0.), True))
        self.assertEqual(motion(b, b), ((0., 0.), True))
        for w in (0., -1.):
            self.assertEqual(motion(b, (1., 0., w)), ((0., 0.), False))
        self.assertEqual(motion(b, a, matched=False), ((0., 0.), False))
        with self.assertRaises(ValueError):
            motion(b, (0., 0., float("nan")))

    def test_normal_only_and_width_only_motion_survive_failed_center(self):
        # Uniform offset on a flat patch. The live derivative correction vanishes.
        point = (0., 0., 1.)
        old, new = (127, 0), (0, 127)
        accepted = hull(point, old, 2)
        attempted = hull(point, new, 2)
        self.assertEqual(motion(attempted, accepted), ((-2., -2.), True))
        # Reusing the current normal for the prior hull drops both components.
        self.assertEqual(motion(attempted, hull(point, new, 2)), ((0., 0.), True))
        retry = hull(point, new, 2)
        self.assertEqual(motion(retry, accepted), ((-2., -2.), True))
        self.assertEqual(motion(retry, attempted), ((0., 0.), True))
        wider = hull(point, old, 3)
        self.assertEqual(motion(wider, accepted), ((1.-2**-24, 0.), True))
        self.assertEqual(motion(wider, hull(point, old, 3)), ((0., 0.), True))

    def test_previous_clip_w_is_required_for_a_sloped_triangle(self):
        # Current screen barycentrics (1/4,1/4,1/2) and W=(1,2,4)
        # give material barycentrics (1/2,1/4,1/4).
        old = ((-2., -1., 4.), (1., 0., 2.), (0., 1., 1.))
        weights = (.5, .25, .25)
        previous = tuple(sum(q*v for q, v in zip(weights, lane)) for lane in zip(*old))
        self.assertEqual(previous, (-.75, -.25, 2.75))
        now = (0., 0., 2.)
        velocity, valid = motion(now, previous)
        self.assertTrue(valid)
        self.assertAlmostEqual(velocity[0], 1920*3/11, delta=.0002)
        self.assertAlmostEqual(velocity[1], -1080/11, delta=.0002)
        wrong = tuple(sum(q*p[i]/p[2] for q, p in zip(weights, old)) for i in (0, 1))
        self.assertNotEqual(motion(now, (*wrong, 1.)), (velocity, True))

    def test_replay_from_packed_outline_matches_saved_xyw(self):
        # Both routes already retain pre-extrusion positions for body motion.
        count = 4097
        positions = [(f(i/8192), f(-i/8192), f(1+i%11)) for i in range(count)]
        codes = [(i%255-127, (i*61)%254-126) for i in range(count)]
        prior_width = 2.
        dense = b''.join(XYW.pack(*hull(p, n, prior_width)) for p, n in zip(positions, codes))
        packed = b''.join(OCT.pack(*n) for n in codes)
        packed += bytes(-len(packed) % 4)
        self.assertEqual((len(dense), len(packed)), (49164, 8196))
        # Read complete u32s including the odd tail. Ignore its unused high half.
        for i, position in enumerate(positions):
            word = int.from_bytes(packed[4*(i//2):4*(i//2)+4], "little")
            pair = (word >> (16*(i%2))) & 65535
            code = OCT.unpack(pair.to_bytes(2, "little"))
            rebuilt = XYW.pack(*hull(position, code, prior_width))
            self.assertEqual(rebuilt, dense[12*i:12*i+12])


if __name__ == "__main__":
    unittest.main()
