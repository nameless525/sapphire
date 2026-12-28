"""D6/D10/D17/D39 ordered display draws with and without a BI5 lookup.

Fixed premultiplied light and corrected foreground scatter, one HDR channel.
Sample lists are already clipped and depth tested. The cut tests use identity
focus and reconstruction, so they establish ordering and storage dependencies
only. The real passes need separate image, lifetime and pipeline validation.
"""
from dataclasses import dataclass, replace
from itertools import product
from math import isfinite
import struct
import unittest


def half(value):
    return struct.unpack("<e", struct.pack("<e", value))[0]


@dataclass(frozen=True)
class Hit:
    kind: str
    z: tuple  # reverse depth per sample or None for no hit
    p: float  # local light including shape and opacity, before scene fade
    a: float  # unfaded coverage times opacity
    k: float = 0.  # additive fraction
    fade: float = 1.
    trans: float = .5  # direct analytic transmittance
    scatter: float = .25  # analytic plus signed correction at this hit

    def __post_init__(self):
        if (self.kind not in ("spark", "water", "strand", "rain")
                or any(not 0 <= v <= 1 for v in (self.a, self.k, self.fade, self.trans))
                or any(not isfinite(v) or v < 0 for v in (self.p, self.scatter))
                or any(z is not None and not 0 <= z <= 1 for z in self.z)):
            raise ValueError("invalid source")

    def needs_grid(self):
        # Only the constant additive sprite has a qualified alternate shader.
        return self.kind != "spark" or self.k != 1


def painter(hits, sample):
    # The stable list index breaks ties. An index can cover several samples.
    return sorted((i for i, h in enumerate(hits) if h.z[sample] is not None),
                  key=lambda i: (hits[i].z[sample], i))


def cut(hits, sharp, reads=()):
    """Propagate late draws to their successors across samples and reads."""
    if not hits or not hits[0].z or any(len(h.z) != len(hits[0].z) for h in hits):
        raise ValueError("incomplete coverage")
    links = [set() for _ in hits]
    for s in range(len(hits[0].z)):
        order = painter(hits, s)
        for i, j in zip(order, order[1:]):
            links[i].add(j)
    for source, consumer in reads:
        if not (0 <= source < len(hits) and 0 <= consumer < len(hits)):
            raise ValueError("unknown input")
        links[source].add(consumer)
    late = set(sharp)
    if late.difference(range(len(hits))):
        raise ValueError("unknown draw")
    pending = list(late)
    while pending:
        new = links[pending.pop()] - late
        late.update(new)
        pending.extend(new)
    return late


def replay(hits, late, alias, background=None):
    """Keep the RGB and world-share draws independent on each covered sample."""
    out = []
    for s in range(len(hits[0].z)):
        rgb, share = background[s] if background else (.125, 0.)
        for display in (False, True):
            for i in painter(hits, s):
                if (i in late) != display:
                    continue
                h = hits[i]
                air = h.scatter
                if display and alias:  # focus has overwritten Integrated
                    air = 256. if h.needs_grid() else 0.
                b = h.a * h.fade * (1 - h.k)
                rgb = half(h.trans * h.p * h.fade + b * air + (1 - b) * rgb)
                if h.kind == "spark":
                    share = half(h.a + (1 - h.a) * share)
        out.append((rgb, share))
    return out


class FogLayers(unittest.TestCase):
    def test_additive_still_attenuates_and_marks_skin(self):
        for a, fade, t, air in product((.25, .5, 1.), (0., .5, 1.),
                                       (0., .25, 1.), (0., .5, 4096.)):
            spark = Hit("spark", (.8,), 2., a, 1., fade, t, air)
            self.assertEqual(replay([spark], {0}, True), [(.125 + 2 * t * fade, a)])
            self.assertEqual(replay([spark], {0}, True), replay([spark], {0}, False))

    def test_near_one_is_covering_even_when_half_rounds_to_one(self):
        # A dark, zero-fog-share character behind the spark. The lamp lights
        # the air in front of the spark with a very bright corrected lobe.
        h = Hit("spark", (.8,), 1., 1., 1 - 2**-13, scatter=4096.)
        self.assertTrue(h.needs_grid())
        self.assertEqual(half(h.k), 1.)
        self.assertEqual(replay([h], {0}, False), [(1.125, 1.)])
        self.assertEqual(replay([replace(h, k=half(h.k))], {0}, True), [(.625, 1.)])
        with self.assertRaises(ValueError):
            replace(h, k=float("nan"))

    def test_four_sample_waterline(self):
        spark = Hit("spark", (.5,)*4, 1., .5, 1.)
        admitted = 0
        for z in product((None, .25, .5, .75), repeat=4):
            hits = [Hit("water", z, .25, .75), spark]
            late = cut(hits, {1})
            alias = not any(hits[i].needs_grid() for i in late)
            # Water comes first at a tie here, so the spark is on top.
            self.assertEqual(alias, .75 not in z)
            admitted += alias
            reference = replay(hits, set(), False)
            # Independent direct integral. Water contributes .3125, transmits
            # .25 of the background, and filters the spark only when nearer.
            expected = {None: .625, .25: .84375, .5: .84375, .75: .46875}
            self.assertEqual(reference, [(expected[d], .5) for d in z])
            self.assertEqual(replay(hits, late, alias), reference)
            if not alias:
                self.assertNotEqual(replay(hits, late, True), reference)
                self.assertNotEqual(replay(hits, {1}, False), reference)
        self.assertEqual(admitted, 81)
        # Reversing ordinals at an exact tie changes which hit is last.
        self.assertEqual(cut([spark, Hit("water", (.5,)*4, .25, .75)], {0}), {0, 1})

    def test_indirect_strand_crossing_and_outside_filter_read(self):
        hits = [Hit("spark", (.3, None), 1., .5, 1.),
                Hit("strand", (.4, .8), .125, .5),
                Hit("water", (.6, .5), 1., .75),
                Hit("rain", (None, .9), .25, .5)]
        # The first sample links the spark to the strand, then to the water.
        # The second reverses the last pair, then reaches rain.
        late = cut(hits, {0})
        self.assertEqual(late, {0, 1, 2, 3})
        self.assertNotEqual(replay(hits, late, True), replay(hits, late, False))
        hits[1] = replace(hits[1], z=(None, .8))
        hits[2] = replace(hits[2], z=(None, .5))
        self.assertEqual(cut(hits, {0}), {0})
        self.assertEqual(cut(hits, {0}, [(0, 2)]), late)
        self.assertEqual(cut(hits, {0, 3}), {0, 3})
        with self.assertRaises(ValueError):
            cut(hits, {0}, [(0, 4)])
        with self.assertRaises(ValueError):
            cut(hits + [replace(hits[0], z=(.3,))], {0})

    def test_minimal_set_against_all_valid_partitions(self):
        # Compare graph propagation to all assignments preserving every
        # original pair, including nonlocal reads across disjoint samples.
        hits = [Hit("spark", (.3, None), 1., .5, 1.),
                Hit("strand", (.4, .8), .125, .5),
                Hit("water", (.6, .5), 1., .75),
                Hit("rain", (None, .9), .25, .5)]
        candidates = [{i for i, flag in enumerate(flags) if flag}
                      for flags in product((0, 1), repeat=len(hits))]
        for reads in ((), ((3, 0),), ((2, 0),)):
            for sharp in candidates:
                valid = []
                for late in candidates:
                    if sharp - late or any(i in late and j not in late for i, j in reads):
                        continue
                    if all((a, i) >= (b, j) for i in late for j in set(range(4)) - late
                           for a, b in zip(hits[i].z, hits[j].z)
                           if a is not None and b is not None):
                        valid.append(late)
                got = cut(hits, sharp, reads)
                self.assertIn(got, valid)
                self.assertEqual(got, set.intersection(*valid))

    def test_hair_world_share_is_per_sample(self):
        # Half coverage over world. The groom's material alpha drives the
        # explicit mask. Its opaque output reports the character glow.
        covered = (True, False, False, True)
        def skin(glow):
            return [(.125, glow if c else 1.) for c in covered]

        def resolve(samples):
            return sum(w for _, w in samples) / len(samples)

        self.assertEqual(resolve(skin(0.)), .5)
        self.assertEqual(resolve(skin(.25)), .625)
        self.assertEqual(resolve(skin(.5)), .75)
        # Same half-mask spark at a hair sample, a world sample, or after
        # resolving world share to one number. All three outcomes differ.
        spark = Hit("spark", (.8, None, None, None), 1., .5, 1.)
        moved = replace(spark, z=(None, .8, None, None))
        self.assertEqual(resolve(replay([spark], {0}, True, skin(0.))), .625)
        self.assertEqual(resolve(replay([moved], {0}, True, skin(0.))), .5)
        resolved = [(.125, resolve(skin(0.)))]
        self.assertEqual(resolve(replay([replace(spark, z=(.8,))], {0}, True, resolved)), .75)


if __name__ == "__main__":
    unittest.main()
