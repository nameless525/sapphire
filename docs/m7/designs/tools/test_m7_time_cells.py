"""D35/D42 time-volume coordinate and guest preflight model, independent of a VM."""

from dataclasses import dataclass, replace
import math
from struct import Struct
import unittest


F32 = Struct("<f")
REQUEST = Struct("<3fIdd")  # transient supplement, outside the outbound ring
PARAMS = Struct("<Q5h3H")   # packed prefix before the separately checked mask


def coordinate(value):
    if not math.isfinite(value) or abs(value) > 2**24:
        raise ValueError("coordinate")
    projected, = F32.unpack(F32.pack(value))
    return round(projected * 256)


def i16(value):
    if not -32768 <= value <= 32767:
        raise ValueError("i16")
    return value


def horizontal(value):
    cell, offset = divmod(coordinate(value) + 16384, 32768)
    return i16(cell), offset - 16384


@dataclass(frozen=True)
class Caster:
    y: float
    bits: int = (0x433 << 52) | (2 << 44) | 1
    birth: int = 7
    realm: int = 47
    plane: int = 1
    generation: int = 18

    def frame(self):
        cy = i16((coordinate(self.y) + 32768) // 65536)
        return self.bits, self.birth, self.realm, self.plane, self.generation, cy


def encode(caster, x, y, z, ticks=1, radius=1.0, scale=1.0):
    if not (1 <= ticks <= 65535 and ticks == int(ticks)
            and 0 < radius < 256 and 0 <= scale <= 2):
        raise ValueError("public range")
    qradius = round(radius * 256)
    if not 1 <= qradius <= 65535:
        raise ValueError("radius")
    frame = caster.frame()
    cx, dx = horizontal(x)
    cz, dz = horizontal(z)
    dy = i16(coordinate(y) - frame[-1] * 65536)
    return frame, PARAMS.pack(caster.bits, cx, cz, dx, dy, dz,
                              qradius, round(scale * 256), int(ticks))


def preflight(caster, row, proposed):
    frame, params = encode(caster, *REQUEST.unpack(row))
    if params != proposed:
        raise ValueError("proposal")
    return frame, params


def commit(staged, current):
    frame, params = staged
    if current.frame() != frame:
        raise ValueError("stale frame")
    return params


class TimeCells(unittest.TestCase):
    def test_quantize_before_choosing_the_cell(self):
        for y, cell in ((127.998046875, 1), (127.9990234375, 1),
                        (-128.0009765625, 0), (-384.0009765625, -1)):
            self.assertEqual(F32.unpack(F32.pack(y))[0], y)
            old = math.floor((y + 128) / 256)
            self.assertEqual(round(y * 256) - old * 65536, 32768)
            frame, params = encode(Caster(y), 0, y, 0)
            self.assertEqual((frame[-1], PARAMS.unpack(params)[4]), (cell, -32768))

    def test_every_signed_cell_including_widened_lower_edge(self):
        # Each edge and a point one metre inside are exactly representable.
        for cell in range(-32768, 32768):
            edge = cell * 256 - 128
            self.assertEqual(Caster(edge).frame()[-1], cell)
            self.assertEqual(Caster(edge + 1).frame()[-1], cell)
            self.assertEqual(horizontal(edge / 2), (cell, -16384))
        for edge in (-32768 * 256 - 129, 32768 * 256 - 128):
            with self.assertRaises(ValueError):
                Caster(edge).frame()
            with self.assertRaises(ValueError):
                horizontal(edge / 2)

    def test_scalars_retain_binary64_precision(self):
        # Both round to an exact half-step if mistakenly projected to f32.
        radius, scale = 256 - 1 / 512 - 2**-30, 1 / 512 + 2**-35
        args = (-64, -128, 64, 1, radius, scale)
        proposed = PARAMS.pack(Caster(0).bits, 0, 1, -16384, -32768, -16384,
                               65535, 1, 1)
        self.assertEqual(preflight(Caster(0), REQUEST.pack(*args), proposed),
                         encode(Caster(0), *args))

    def test_public_vector_and_guest_proposal(self):
        # Native Y is below the Q8 seam, but its f32 projection is on it.
        y = 65664 - 3 / 1024
        self.assertEqual(round(y * 256), 65664 * 256 - 1)
        caster = Caster(y)
        values = 65536 + 1 / 256, y, -64 - 1 / 256, 65535, 65535 / 256, 1 / 512
        row = REQUEST.pack(*values)
        # An independent SDK proposal from the visible origin alone.
        proposed = PARAMS.pack(caster.bits, 512, -1, 0, -32768, 16383, 65535, 0, 65535)
        self.assertEqual((len(row), len(proposed)), (32, 24))
        staged = preflight(caster, row, proposed)
        self.assertEqual(staged, encode(caster, *values))
        self.assertEqual(staged[0][-1], 257)
        # An extra Q8 unit at this X is unrepresentable by the public vector.
        forged = proposed[:12] + b"\x01" + proposed[13:]
        with self.assertRaisesRegex(ValueError, "proposal"):
            preflight(caster, row, forged)

    def test_cannot_alias_an_adjacent_vertical_cell(self):
        for y, local in ((128, -32768), (-128 - 1/256, 32767)):
            proposed = PARAMS.pack(Caster(0).bits, 0, 0, 0, local, 0, 256, 256, 1)
            with self.assertRaisesRegex(ValueError, "i16"):
                preflight(Caster(0), REQUEST.pack(0, y, 0, 1, 1, 1), proposed)

    def test_commit_binds_the_frame_and_preserves_the_staged_center(self):
        pinned = Caster(127.9990234375)
        staged = encode(pinned, 0, pinned.y, 0)
        self.assertEqual(commit(staged, replace(pinned, y=129)), staged[1])
        for change in (dict(y=127.99609375), dict(y=math.inf), dict(birth=8),
                       dict(plane=0), dict(realm=48), dict(generation=19)):
            with self.assertRaises(ValueError):
                commit(staged, replace(pinned, **change))

    def test_ranges_before_narrowing(self):
        for bad in (math.inf, -math.inf, math.nan, 2.0**127, -2.0**127, 1e300):
            with self.assertRaises(ValueError):
                encode(Caster(bad), 0, 0, 0)
            for index in range(6):
                args = [0, 0, 0, 1, 1, 1]
                args[index] = bad
                with self.assertRaises(ValueError):
                    encode(Caster(0), *args)
        for key, values in (("radius", (0, -1, 1/512, 256 - 1/512, 256)),
                            ("scale", (-1/1024, 2 + 1/1024)),
                            ("ticks", (0, 1.5, 65536))):
            for bad in values:
                with self.assertRaises(ValueError):
                    encode(Caster(0), 0, 0, 0, **{key: bad})


if __name__ == "__main__":
    unittest.main()
