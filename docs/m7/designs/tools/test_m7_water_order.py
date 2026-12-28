"""D39/D17 scalar painter controls. Exact inputs, no GPU or performance claim.

Each layer supplies one displaced fragment depth per sample (increasing
reverse-Z codes, None outside coverage). Lighting, including refraction from
completed sources, is fixed. This tests ordering, not refraction or filtering.
"""

from dataclasses import dataclass, replace
from itertools import permutations, product
from math import isfinite
import unittest


@dataclass(frozen=True)
class Layer:
    ordinal: int  # canonical back-to-front FX list, also breaks exact depth ties
    kind: str
    z: tuple
    light: float  # premultiplied linear radiance in one channel
    alpha: float  # effective covering opacity, zero for additive


def depth(value):
    return type(value) in (int, float) and 0 <= value <= 0xffffffff


def validate(layers, samples):
    """The regular and terminal routes must both see the whole frozen footprint."""
    if (type(samples) is not int or samples <= 0 or
            any(type(p.ordinal) is not int or p.ordinal < 0 or len(p.z) != samples
                or any(z is not None and not depth(z) for z in p.z)
                or not isfinite(p.light) or not 0 <= p.alpha <= 1 for p in layers)
            or len({p.ordinal for p in layers}) != len(layers)):
        raise ValueError("unique ordinal and complete sample coverage required")


def reference(layers, opaque, background=0):
    """Integrate from the eye, independently at each sample."""
    out = []
    for i, depth in enumerate(opaque):
        hits = [p for p in layers if p.z[i] is not None and p.z[i] >= depth]
        light, transmission = 0, 1
        for p in sorted(hits, key=lambda p: (p.z[i], p.ordinal), reverse=True):
            light += transmission * p.light
            transmission *= 1 - p.alpha
        out.append(light + transmission * background)
    return tuple(out)


def draw(commands, opaque, background=0):
    """Hardware-style GreaterEqual against unchanged opaque depth."""
    out = [background] * len(opaque)
    for p in commands:
        for i, depth in enumerate(opaque):
            if p.z[i] is not None and p.z[i] >= depth:
                out[i] = p.light + (1 - p.alpha) * out[i]
    return tuple(out)


def split(layers, samples, limit):
    """Emit disjoint masks per interval and surface, without opaque depth.

    Models a bounded exact splitter with known sample intersections. Count
    surfaces farther than each hit. Emit each interval in original FX order,
    then the next surface. Refuse unproved FX order within an interval.
    """
    layers = tuple(layers)
    validate(layers, samples)
    if type(limit) is not int or limit < 0:
        raise ValueError("invalid surface budget")
    water = [p for p in layers if p.kind == "water"]
    masks = {}
    ordered = sorted(layers, key=lambda p: p.ordinal)
    for i in range(samples):
        cuts = [(p.z[i], p.ordinal) for p in water if p.z[i] is not None]
        if len(cuts) > limit:
            raise ValueError("surface budget")
        last = {}
        for p in ordered:
            if p.z[i] is None:
                continue
            hit = p.z[i], p.ordinal
            interval = sum(cut < hit for cut in cuts)
            if p.kind != "water":
                if interval in last and last[interval] > hit:
                    raise ValueError("split intersecting FX first")
                last[interval] = hit
            key = interval, p.kind == "water", p.ordinal
            masks.setdefault(key, (p, [None] * samples))[1][i] = p.z[i]
    return [replace(p, z=tuple(z)) for _, (p, z) in sorted(masks.items())]


def terminal(layers, opaque, bounds, *, portal=False):
    """Conservative ML admission for a single uniform soft footprint.

    Bounds include every reconstruction tap and depth error. Exact opaque
    depths model pre-certified visibility bounds, never a live MSAA read.
    Only consider complete soft coverage, identical radiance at each tap
    and a proven global suffix. The fixtures use exact dyadic arithmetic.
    """
    layers = tuple(layers)
    validate(layers, len(opaque))
    if not all(map(depth, opaque)):
        raise ValueError("invalid opaque sample")
    soft = sorted((p for p in layers if p.kind == "soft"), key=lambda p: p.ordinal)
    rest = [p for p in layers if p.kind != "soft"]
    if portal or not soft or bounds is None:
        return None
    far, near = bounds
    if not depth(far) or not depth(near) or far > near:
        return None
    if any(z is None or not far <= z <= near for p in soft for z in p.z):
        return None
    if any(z is not None and z >= far for p in rest for z in p.z):
        return None
    if any(far < z <= near for z in opaque):
        return None
    if any(a > b for p, q in zip(soft, soft[1:]) for a, b in zip(p.z, q.z)):
        return None
    light, transmission = 0, 1
    for p in soft:
        light = p.light + (1 - p.alpha) * light
        transmission *= 1 - p.alpha
    nearest = max(z for p in soft for z in p.z)
    return Layer(soft[-1].ordinal, "composite", (nearest,) * len(opaque),
                 light, 1 - transmission)


class WaterOrder(unittest.TestCase):
    def test_suffix_cannot_skip_coverage_or_lose_occluders(self):
        mist = Layer(1, "soft", (7,)*4, 1, .5)
        blocker = Layer(2, "water", (9,)*4, .25, .75)
        opaque = (0,)*4
        # A generator used twice would erase the water in the second scan.
        self.assertIsNone(terminal(iter((mist, blocker)), opaque, (7, 7)))
        self.assertEqual(split(iter((mist, blocker)), 4, 1), [mist, blocker])
        for bad in (replace(blocker, ordinal=1), replace(blocker, ordinal=False),
                    replace(mist, z=(7,)), replace(blocker, z=(None,)*3),
                    replace(blocker, z=(float("nan"),)*4), replace(blocker, z=(-1,)*4),
                    replace(blocker, alpha=float("nan")), replace(blocker, light=float("inf"))):
            with self.assertRaises(ValueError):
                terminal([mist, bad], opaque, (7, 7))
            with self.assertRaises(ValueError):
                split([mist, bad], 4, 1)
        with self.assertRaises(ValueError):
            terminal([mist], (0, 0, float("nan"), 0), (7, 7))

    def check_split(self, layers, opaque, limit=1):
        commands = split(layers, len(opaque), limit)
        # Verify coverage conservation even for opaque or zero-light layers.
        def fragments(rows):
            return sorted((p.ordinal, i, z) for p in rows
                          for i, z in enumerate(p.z) if z is not None)
        self.assertEqual(fragments(commands), fragments(layers))
        self.assertEqual(draw(commands, opaque, .125), reference(layers, opaque, .125))
        return commands

    def test_water_first_leaks_behind_surface(self):
        spark = Layer(0, "sharp", (3,), 1, 0)
        for alpha, expected in ((.75, .5), (1, .25)):
            water = Layer(1, "water", (5,), .25, alpha)
            self.assertEqual(draw([water, spark], (0,)), (1.25,))
            self.assertEqual(reference([water, spark], (0,)), (expected,))
            self.check_split([water, spark], (0,))
            # A depth write would erase the transmitted spark for alpha < 1.
            self.assertEqual(draw([spark], (5,), .25), (.25,))

    def test_single_sample_permutations_holes_and_ties(self):
        for z, opacity, depth in product((None, 3, 5, 7), (0, .5, 1), (0, 5, 6)):
            layers = (Layer(1, "water", (z,), .25, opacity),
                      Layer(0, "soft", (3,), 1, 0),
                      Layer(2, "slime", (5,), .125, .5),
                      Layer(3, "sharp", (7,), .5, .75))
            for order in permutations(layers):
                self.check_split(order, (depth,))

    def test_rolled_crossing_and_flipped_plane(self):
        # Synthetic 4x pattern. For ray t*(x,y,1) and plane n.X = d,
        # reverse depth is dot(n,ray)/d. Flipping both signs leaves the
        # intersection fixed. Material opacity comes from the incident side.
        samples = ((-1, -3), (3, -1), (-3, 1), (1, 3))
        fx = Layer(0, "sharp", (8,) * 4, 1, 0)
        for dx, dy in ((1, 0), (0, 1), (-1, 0), (0, -1)):
            for sign, alpha in product((-1, 1), (.75, 1)):
                z = tuple((sign*dx*x + sign*dy*y + sign*8) // sign for x, y in samples)
                water = Layer(1, "water", z, .25, alpha)
                layers = [fx, water]
                commands = self.check_split(layers, (0,) * 4)
                self.assertEqual([p.kind for p in commands], ["sharp", "water", "sharp"])
                expected = reference(layers, (0,) * 4)
                self.assertEqual(expected, tuple(1.25 - alpha if d > 8 else 1.25 for d in z))
                for fixed in permutations(layers):
                    self.assertNotEqual(sum(draw(fixed, (0,) * 4)), sum(expected))
                self.check_split(layers, (7, 8, 9, 10))

    def test_multiple_windows_and_order_limits(self):
        layers = [Layer(1, "water", (3, 9, 3, None), .25, .75),
                  Layer(2, "water", (9, 3, None, 9), .5, .5),
                  Layer(0, "soft", (2,) * 4, 1, 0),
                  Layer(3, "slime", (6,) * 4, .25, .5),
                  Layer(4, "sharp", (10,) * 4, .125, .25)]
        self.check_split(layers, (0, 0, 3, 4), limit=2)
        # A duplicate key silently overwrote a fragment in the mask map.
        with self.assertRaisesRegex(ValueError, "unique ordinal"):
            split(layers + [replace(layers[-1], light=1)], 4, limit=2)
        with self.assertRaisesRegex(ValueError, "complete sample"):
            split(layers, 3, limit=2)
        with self.assertRaisesRegex(ValueError, "surface budget"):
            split(layers, 4, limit=1)
        # Both FX now share the front interval and reverse relative order.
        layers[-1] = replace(layers[-1], z=(10, 10, 5, 10))
        with self.assertRaisesRegex(ValueError, "intersecting FX"):
            split(layers, 4, limit=2)

    def test_preflight_soft_suffix_and_portal(self):
        water = Layer(1, "water", (4,) * 4, .25, .75)
        sharp = Layer(2, "sharp", (5,) * 4, .125, .5)
        spark = Layer(3, "soft", (7,) * 4, 1, 0)
        mist = Layer(5, "soft", (9,) * 4, .25, .5)
        layers = [mist, water, spark, sharp]
        opaque = (0, 6, 7, 10)
        quad = terminal(layers, opaque, (7, 9))
        self.assertEqual((quad.light, quad.alpha), (.75, .5))
        self.assertEqual(draw([water, sharp, quad], opaque), reference(layers, opaque))
        self.assertIsNone(terminal(layers, opaque, (7, 9), portal=True))
        self.assertIsNone(terminal(layers, opaque, None))
        self.assertIsNone(terminal(layers, opaque, (5, 9)))  # filter support reaches sharp
        self.check_split(layers, opaque)
        for changed, depths in [
            (replace(water, z=(8, 4, 4, 4)), opaque),
            (replace(sharp, z=(8, 5, 5, 5)), opaque),
            (replace(spark, z=(None, 7, 7, 7)), opaque),
            (water, (8, 6, 7, 10)),  # opaque between spark and mist
        ]:
            scene = [changed if p.ordinal == changed.ordinal else p for p in layers]
            self.assertIsNone(terminal(scene, depths, (7, 9)))
            if changed.kind == "sharp":
                with self.assertRaisesRegex(ValueError, "intersecting FX"):
                    split(scene, 4, 1)
                pieces = [water, spark, mist,
                          replace(changed, z=(None, 5, 5, 5)),
                          replace(changed, ordinal=4, z=(8, None, None, None))]
                commands = self.check_split(pieces, depths)
                self.assertEqual(draw(commands, depths), reference(scene, depths))
            else:
                self.check_split(scene, depths)
            prefix = split([p for p in scene if p.kind != "soft"], 4, 1)
            self.assertNotEqual(draw(prefix + [quad], depths), reference(scene, depths))


if __name__ == "__main__":
    unittest.main()
