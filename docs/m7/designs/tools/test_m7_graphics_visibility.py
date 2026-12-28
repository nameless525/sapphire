"""D14/D17 culling and blending controls. No device coverage or traffic credit."""
from fractions import Fraction
from itertools import product
from math import asin, atan, cos, degrees, hypot, inf, radians, sin, sqrt, tan
import unittest


def cone(x, y, angle):
    """Axis extrema for a centered symmetric projection, in eye-space slopes."""
    z = 1/hypot(x, y, 1)
    s = sin(angle)
    if z <= s:
        return inf, inf
    d = z*z - s*s

    def extreme(u):
        return (u*z + s*sqrt(d + u*u))/d
    return extreme(x*z), extreme(y*z)


class Visibility(unittest.TestCase):
    def test_reactive_inputs_cannot_identify_every_late_layer(self):
        # Same opaque wall key, depth, motion and prior gray radiance. All
        # three cases reach the same current gray and world share. Water
        # never updates F4 or the soft VFX transmittance plane.
        def observed(wall, light, opacity, soft_b):
            previous = 1
            color = light + (1-opacity)*wall
            return (17, Fraction(1, 4), (0, 0), 1-soft_b, 1, color, color-previous)

        relit = observed(2, 0, 0, 0)
        glint = observed(1, Fraction(3, 2), Fraction(1, 2), 0)
        spark = observed(1, 1, 0, 0)
        self.assertEqual(relit, glint)
        self.assertEqual(glint, spark)
        # Glint and spark need distinct weights, and storing the composite
        # for the spark would keep the extra unit after the spark disappears.
        self.assertEqual(len({glint: Fraction(9, 10), spark: 1}), 1)
        self.assertNotEqual(spark[-2], 1)

    def test_full_cone_uses_render_aspect_and_soc_guard_units(self):
        width, height = 1280, 590
        aspect = width/height
        x, y = aspect*tan(radians(30)), tan(radians(30))
        angle = radians(3)
        u, v = cone(x, y, angle)
        nominal = tan(radians(67/2))
        self.assertLess(u, nominal*aspect)
        self.assertGreater(v, nominal)
        # The original corner is exactly 3 degrees from the tangent plane
        # y = v*z. This missing slope is reachable by a single rotation.
        self.assertAlmostEqual(asin((v-y)/(hypot(x, y, 1)*hypot(1, v))), angle)
        self.assertAlmostEqual(degrees(2*atan(max(u/aspect, v))), 68.85690356)
        # Jitter in render pixels, outward expansion in SOC pixels.
        u, v = cone(x*(1+1/width), y*(1+1/height), angle)
        guard = 1 + 1/8
        required = max(u/(aspect*(1-2*guard/160)), v/(1-2*guard/76))
        self.assertAlmostEqual(degrees(2*atan(required)), 70.55806396)
        self.assertLess(tan(radians(70/2)), required)
        self.assertGreater(tan(radians(71/2)), required)
        self.assertEqual(cone(20, 0, angle), (inf, inf))

    def test_unchanged_eye_does_not_freeze_a_billboard(self):
        # An opaque front card centered at depth 14 faces the camera each
        # frame. Its horizontal core initially contains an entire 80 px
        # tile and a point on the rear layer at depth 28. Same world centers.
        focal = 295/tan(radians(30))
        left, right = (1120-640)/focal, (1200-640)/focal
        front = (left+right)/2
        half = (right-left)/2 + .0001
        rear = right-.001
        self.assertLess(front-half, left)
        self.assertGreater(front+half, right)
        self.assertLess(left, rear)
        self.assertLess(rear, right)
        angle = radians(3)

        def rotate(slope, depth):
            x = slope*depth
            return x*cos(angle)+depth*sin(angle), depth*cos(angle)-x*sin(angle)

        x, z = rotate(front, 14)
        a, b = rotate(rear, 28)
        self.assertTrue(0 < z < b)
        edge = 640 + focal*(x+14*half)/z
        point = 640 + focal*a/b
        self.assertLess(point, 1280)
        self.assertGreater(point-edge, 2)  # behind at preparation, visible at latch

    def test_mask_and_color_pair_only_on_matching_retention(self):
        # M6 mask uses coverage times the authored drive, without scene fade.
        # Compare the independent stored mask and RGB against a shared alpha.
        values = (0, Fraction(1, 2), 1)
        for a, fade, additive, background, share in product(values, repeat=5):
            light = Fraction(3, 4)*fade
            b = a*fade*(1-additive)
            original = light + (1-b)*background, a + (1-a)*share
            if additive == 0:
                multiplier = a
            elif additive == 1:
                multiplier = 0
            else:
                continue  # mixed ribbons use a different layout
            paired = light + (1-multiplier)*background, a + (1-a)*share
            if b == multiplier:
                self.assertEqual(paired, original)
            elif background:
                self.assertNotEqual(paired, original)
        # Black cover at a=1 and half scene fade. Replacing mask alpha
        # by faded opacity fixes RGB at the cost of the world-share channel.
        reference = (Fraction(1, 2), 1)
        for source_alpha in values:
            self.assertNotEqual((1-source_alpha, source_alpha), reference)


if __name__ == "__main__":
    unittest.main()
