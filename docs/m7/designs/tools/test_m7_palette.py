"""G4b and G4d transfer oracle for BI3. Compare the native cook, CPU and WGSL to these vectors."""
from itertools import accumulate
from math import sqrt
from pathlib import Path
import sys
from typing import NamedTuple
import unittest

if __package__:
    from .m7_foliage import places, table
else:
    if __name__ == "__main__" and sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from m7_foliage import places, table


def shader_index(word, palette, byte):
    entry = word >> (8 * min(palette, 3)) & 255
    if entry >> 4 == 0:
        entry = word & 255
    return (entry & 15) + (byte * (entry >> 4) >> 8)


WHITE = (1., 1., 1.)


class Layer(NamedTuple):
    """The TerrainLayers v5 fields that the ground color of an edge chunk reads."""
    low: int = 0
    low_color: tuple = WHITE
    mean: tuple = WHITE   # linear mean of the layer's albedo texture
    color: tuple = WHITE  # the look's color for the slot


def linear(byte):
    c = byte / 255
    return c / 12.92 if c <= .04045 else ((c + .055) / 1.055) ** 2.4


def ground_color(texels, layers, limit):
    """M6 G4d TerrainFrame::ground_color over the coarse texels that the chunk's box reaches.

    A texel is (control, (r, g, b) sRGB tint bytes). Python binary64, compared with a
    tolerance. A layer above the tier's limit uses its stand-in slot and stand-in color.
    """
    if not 1 <= len(layers) <= 8 or type(limit) is not int or not 4 <= limit <= 8 or not texels:
        raise ValueError("invalid layer count, tier or box")
    for i, row in enumerate(layers):
        if (type(row.low) is not int or not 0 <= row.low < 4
                or any(type(x) is not float or not 0 < x <= 8 for x in row.low_color)
                or any(type(x) is not float or not 0 <= x <= 1 for x in row.mean)
                or (i < 4 and (row.low != i or row.low_color != WHITE))):
            raise ValueError("invalid cooked stand-in or mean")
    held = min(limit, len(layers))

    def layer(index):
        source = min(index, len(layers) - 1)
        stands_in = source >= held
        slot = layers[layers[source].low if stands_in else source]
        by = layers[source].low_color if stands_in else WHITE
        return [m * c * b for m, c, b in zip(slot.mean, slot.color, by)]

    total = [0., 0., 0.]
    for control, tint in texels:
        blend = (control >> 8 & 255) / 255
        base, overlay = layer(control & 7), layer(control >> 4 & 7)
        for c in range(3):
            total[c] += (base[c] + (overlay[c] - base[c]) * blend) * linear(tint[c])
    return tuple(x / len(texels) for x in total)


def unorm(value):
    return int(min(max(value, 0.), 1.) * 255 + .5)


def ground_word(color):
    """M6 foliage_field::ground_word. Square root in RGB. A = 255 says that there is a ground."""
    return int.from_bytes(bytes([unorm(sqrt(max(c, 0.))) for c in color] + [255]), "little")


def field_edge(word, share, *, enabled=True):
    """M6 G4d foliage.wgsl field_edge. The word is the last one of the chunk's run."""
    if not enabled or share >= 1 or not word >> 24:
        return 0
    return word & 0xffffff | unorm(1 - share) << 24


class Palette(unittest.TestCase):
    def assertColor(self, found, expected):
        for x, y in zip(found, expected):
            self.assertAlmostEqual(x, y, places=12)

    def test_ground_word_and_grass_edge(self):
        # The first three vectors are also in M6 foliage_field/tests.rs.
        self.assertEqual(ground_word((0., 0., 0.)), 0xff000000)
        self.assertEqual(ground_word((1., 4., -1.)), 0xff00ffff)
        word = ground_word((.25, .04, .36))
        self.assertEqual(word, 0xff993380)
        # The edge keeps the packed color and puts 1 - share in A.
        for share, alpha in ((0, 255), (.25, 191), (.5, 128), (.75, 64), (.999, 0)):
            self.assertEqual(field_edge(word, share), alpha << 24 | 0x993380)
        for share in (1, 1.5):
            self.assertEqual(field_edge(word, share), 0)
        self.assertEqual(field_edge(0x00993380, 0), 0)  # no terrain under the chunk
        self.assertEqual(field_edge(word, 0, enabled=False), 0)
        self.assertEqual(field_edge(ground_word((0., 0., 0.)), 0), 0xff000000)  # black is a ground

    def test_ground_color_is_the_mean_of_blended_tinted_layers(self):
        white = (255, 255, 255)
        first = (Layer(0, mean=(.2, .4, .8), color=(1., .5, .5)),) + tuple(Layer(i) for i in range(1, 4))
        layers = first + (Layer(), Layer(), Layer(0, (.5, 1., 2.), (.1, .2, .3)),
                          Layer(0, (1.5, 2., 1.), (.9, .5, .1), (.5, 1., 1.)))
        # All eight layers held. Layers six and seven use their own means and colors.
        self.assertColor(ground_color([(0x76, white)], layers, 8), (.1, .2, .3))
        self.assertColor(ground_color([(0xff76, white)], layers, 8), (.45, .5, .1))
        self.assertColor(ground_color([(0x3376, white)], layers, 8), (.17, .26, .26))
        # Mobile-Low holds four. Both layers read slot zero with their own stand-in colors.
        self.assertColor(ground_color([(0x76, white)], layers, 4), (.1, .2, .8))
        self.assertColor(ground_color([(0xff76, white)], layers, 4), (.3, .4, .4))
        # An index above the table uses the last layer.
        self.assertColor(ground_color([(7, white)], layers[:-1], 4), (.1, .2, .8))
        # The tint is sRGB. Average the texels in linear color and only then take the root.
        half = linear(188)
        self.assertAlmostEqual(half, .5, places=2)
        self.assertColor(ground_color([(0, (188, 188, 188))], first, 4), (.2*half, .2*half, .4*half))
        pair = ground_color([(0, white), (1, white)], first, 4)
        self.assertColor(pair, (.6, .6, .7))
        self.assertEqual(ground_word(pair), 0xffd5c6c6)
        self.assertNotEqual(ground_word(pair), ground_word((((.2**.5 + 1)/2)**2,)*2 + (((.4**.5 + 1)/2)**2,)))

    def test_reject_invalid_cooked_stand_ins(self):
        first = tuple(Layer(i) for i in range(4))
        texel = [(0, (255, 255, 255))]
        for bad in ((), (Layer(1),), (Layer(0, (1., .5, 1.)),), first + (Layer(4),), first*3,
                    (Layer(mean=(.5, 1.5, .5)),)):
            with self.assertRaises(ValueError):
                ground_color(texel, bad, 4)
        for blue in (0., -1., 8.01, float("nan"), float("inf"), True):
            with self.assertRaises(ValueError):
                ground_color(texel, first + (Layer(0, (1., 1., blue)),), 4)
        self.assertRaises(ValueError, ground_color, [], first, 4)

    def test_resolve_each_slot_and_recook_after_reordering(self):
        self.assertEqual(places("oak", [(), ("oak",), ("bark",)]), 0)
        slots = [("bark", "oak")] + [()] * 14 + [("a", "b", "c", "oak")]
        self.assertEqual(places("oak", slots + [("bark",)]), 0xc0000001)
        slots[0] = ("oak", "bark")
        self.assertEqual(places("oak", slots), 0xc0000000)
        with self.assertRaises(ValueError):
            places("oak", slots + [("oak",)])
        for names in ((), ("elm",), ("oak", "oak"), ("a", "b", "c", "d", "oak")):
            with self.assertRaises(ValueError):
                places("oak", [names])

    def test_all_tint_bytes_against_integer_bucket_boundaries(self):
        for count in range(1, 9):
            for counts in ((count,), (8, count), (1, 2, 5, count), (8, 6, 1, 1)):
                word = table(counts)
                starts = tuple(accumulate(counts, initial=0))
                for palette in range(4):
                    k = palette if palette < len(counts) else 0
                    n = counts[k]
                    # A bucket j begins at ceil(j * 256 / n).
                    thresholds = [(i*256 + n-1)//n for i in range(1, n)]
                    expected = [starts[k] + sum(t <= b for t in thresholds) for b in range(256)]
                    self.assertEqual([shader_index(word, palette, b) for b in range(256)], expected)
        self.assertEqual(table((8, 6, 1, 1)), 0x1f1e6880)

    def test_invalid_records_do_not_alias_tint_zero(self):
        for counts in ((), (0,), (9,), (True,), (8, 8, 1), (1, 1, 1, 1, 1)):
            with self.assertRaises(ValueError):
                table(counts)


if __name__ == "__main__":
    unittest.main()
