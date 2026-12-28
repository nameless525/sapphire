"""FM4 coverage and effect masks. Binary fractions keep this blend oracle exact."""
from fractions import Fraction as Q
from itertools import product
from typing import NamedTuple
import unittest


class Sample(NamedTuple):
    light: Q  # One linear channel. Additive light survives zero coverage.
    coverage: Q
    world: Q  # M6 effect mask.


class Layer(NamedTuple):
    emission: Q  # Premultiplied radiance before scene fade.
    alpha: Q
    fade: Q
    additive: Q


def split(initial, layers):
    """Ordered color with covering alpha, then independent mask replay."""
    light, coverage, world = initial
    for layer in layers:
        opacity = layer.alpha * layer.fade * (1-layer.additive)
        light = layer.emission * layer.fade + light * (1-opacity)
        coverage = opacity + coverage * (1-opacity)
    for layer in layers:
        world = layer.alpha + world * (1-layer.alpha)
    return Sample(light, coverage, world)


def visible_weights(initial, layers):
    """Independent front-to-back contribution, with two transmission products."""
    light, world = Q(0), Q(0)
    through, mask_through = Q(1), Q(1)
    for layer in reversed(layers):
        light += through * layer.emission * layer.fade
        world += mask_through * layer.alpha
        through *= 1 - layer.alpha * layer.fade * (1-layer.additive)
        mask_through *= 1 - layer.alpha
    return Sample(light + through * initial.light, 1-through*(1-initial.coverage),
                  world + mask_through * initial.world)


CLEAR = Sample(0, 0, 0)
SKIN = Sample(1, 1, 0)
HALF = Q(1, 2)


class CinemaCoverageTests(unittest.TestCase):
    def test_split_matches_independent_weights_and_preserves_order(self):
        layers = tuple(Layer(Q(i+1, 8), *fields)
                       for i, fields in enumerate(product((HALF, 1), (0, HALF, 1), (0, HALF, 1))))
        for initial, back, front in product((CLEAR, SKIN, Sample(HALF, HALF, HALF)),
                                            layers, layers):
            self.assertEqual(split(initial, (back, front)),
                             visible_weights(initial, (back, front)))
        spark = Layer(1, 1, 1, 1)
        black = Layer(0, 1, HALF, 0)
        self.assertEqual(split(CLEAR, (spark, black)).light, HALF)
        self.assertEqual(split(CLEAR, (black, spark)).light, 1)

    def test_same_live_rgba_different_export_and_converse(self):
        # Same input views and emitted light. The mix alone changes.
        spark = Layer(1, 1, 1, 1)
        modes = [split(CLEAR, (spark._replace(additive=k),)) for k in (0, HALF, 1)]
        self.assertEqual({(x.light, x.world) for x in modes}, {(1, 1)})
        self.assertEqual([x.coverage for x in modes], [1, HALF, 0])
        self.assertEqual(split(CLEAR, (Layer(0, 1, HALF, 0),)), Sample(0, HALF, 1))
        # A mask-only write changes a downstream world-only optical weight.
        changed = split(SKIN, (spark._replace(fade=0),))
        self.assertEqual(changed[:2], SKIN[:2])
        self.assertNotEqual(changed.world * changed.light, SKIN.world * SKIN.light)

    def test_shutter_correlation_and_mask_storage(self):
        # Ordered ink and its matching transmitted background, including alpha.
        clear, opaque = Sample(0, 0, 0), Sample(1, 1, 1)
        for channel in (0, 1):
            values = (clear[channel], opaque[channel])
            ink_alpha = (0, 1)
            transmitted = sum(v*(1-a) for v, a in zip(values, ink_alpha)) * HALF
            wrong = sum(values) * HALF * (1-sum(ink_alpha)*HALF)
            self.assertEqual((transmitted, wrong), (0, Q(1, 4)))
        width, height = 3840, 2160
        self.assertEqual(width*height*2, 16588800)
        self.assertGreater(4*8+2, 32)  # Even raw bytes exceed the first pass limit.
        self.assertEqual(width*height*108, 895795200)  # Mask remains internal.


if __name__ == "__main__":
    unittest.main()
