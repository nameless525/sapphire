"""D11/D19 beat placement. Integer clock model, no engine integration or timing."""
from fractions import Fraction
from math import gcd, isfinite
from struct import Struct
import unittest


SAMPLE_MAX = 2**64 - 1
WIDE_MAX = 2**128 - 1
F32 = Struct("<f")


def step(value, subdivision, *, legacy=False):
    """Reduced frames per pulse, from validated v4 milli-BPM or v3 binary32 bits."""
    if type(subdivision) is not int or not 1 <= subdivision <= WIDE_MAX:
        raise ValueError("invalid grid")
    if legacy:
        if type(value) is not bytes or len(value) != F32.size:
            raise ValueError("invalid legacy tempo")
        bpm, = F32.unpack(value)
        if not isfinite(bpm) or not 30 <= bpm <= 300:
            raise ValueError("invalid legacy tempo")
        n, d = bpm.as_integer_ratio()
    else:
        if type(value) is not int or not 1 <= value <= WIDE_MAX:
            raise ValueError("invalid milli-BPM")
        n, d = value, 1000
    frames = 2880000 * d
    factor = gcd(frames, n)
    frames, n = frames // factor, n // factor
    factor = gcd(frames, subdivision)
    denominator = n * (subdivision // factor)
    if denominator > WIDE_MAX:
        raise OverflowError("grid denominator")
    return frames // factor, denominator


class Pulses:
    """Seek/segment setup off the hot path. No divisions in advance()."""
    def __init__(self, origin, interval):
        n, d = interval
        if (type(origin) not in (Fraction, int) or
                any(type(x) is not int or not 1 <= x <= WIDE_MAX for x in (n, d))):
            raise ValueError("invalid exact pulse")
        self.sample, phase = divmod(origin.numerator, origin.denominator)
        if not 0 <= self.sample <= SAMPLE_MAX or origin.denominator > WIDE_MAX:
            raise OverflowError("start a nonnegative run after silent pre-roll")
        factor = gcd(origin.denominator, d)
        units = origin.denominator // factor
        self.denominator = units * d
        if self.denominator > WIDE_MAX:
            raise OverflowError("common denominator")
        self.phase = phase * (d // factor)
        self.whole, partial = divmod(n, d)
        if self.whole > SAMPLE_MAX:
            raise OverflowError("whole step")
        self.partial = partial * units

    def advance(self):
        # Test carry before addition. Two individually valid u128 remainders
        # could otherwise sum to 129 bits.
        gap = self.denominator - self.partial
        carry = self.phase >= gap
        sample = self.sample + self.whole + carry
        if sample > SAMPLE_MAX:
            raise OverflowError("sample")
        self.phase = self.phase - gap if carry else self.phase + self.partial
        self.sample = sample
        return sample


class Scores(unittest.TestCase):
    def test_uninterrupted_phrase_and_invalid_grid(self):
        # Unlike the seek controls below, this trajectory performs exactly one setup.
        clock = Pulses(0, step(123000, 24))
        for pulse in range(1, 41*4*24+1):
            self.assertEqual(clock.advance(), pulse*2880000000 // (123000*24))
        self.assertEqual((pulse, clock.sample, clock.phase), (3936, 3840000, 0))
        for interval in ((-1, 1), (1, 0), (True, 3), (2, 3.0), (1, WIDE_MAX+1)):
            self.assertRaises(ValueError, Pulses, 0, interval)
        self.assertRaises(ValueError, Pulses, True, (1, 3))
        self.assertRaises(OverflowError, Pulses, 0, (SAMPLE_MAX+1, 1))

    def test_legacy_exact_phrase_is_not_necessarily_millibpm(self):
        source = F32.pack(117.1875)
        self.assertEqual(step(source, 1, legacy=True), (24576, 1))
        # 64 four-beat bars, admits exactly under the M6 48 kHz stem check.
        self.assertEqual(256 * 60 / F32.unpack(source)[0] * 48000, 6291456)
        self.assertEqual([256 * 2880000000 // n for n in (117187, 117188)],
                         [6291482, 6291429])
        for bpm in (30, 120, 123, 127, 300):
            self.assertEqual(step(F32.pack(bpm), 24, legacy=True), step(bpm * 1000, 24))
        for invalid in (29, 301, float("nan"), float("inf")):
            self.assertRaises(ValueError, step, F32.pack(invalid), 1, legacy=True)
        for invalid in (True, -1, 0, 1.0):
            self.assertRaises(ValueError, step, invalid, 24)
            self.assertRaises(ValueError, step, 123000, invalid)

    def test_loops_tempo_changes_seeks_and_subsample_splits(self):
        # Includes a grid finer than one sample. Every occurrence is retained.
        current = Fraction(55, 61)
        for mbpm, division, count in ((123000, 24, 3936), (127000, 24, 1536),
                                      (111111, 7, 81), (300000, 65536, 384)):
            direct = Fraction(2880000000, mbpm * division)
            clock = Pulses(current, step(mbpm, division))
            for i in range(1, count + 1):
                want = current + direct * i
                self.assertEqual(clock.advance(), int(want))
                self.assertEqual(Fraction(clock.phase, clock.denominator), want % 1)
                if i in (1, 17, count - 1):
                    clock = Pulses(want, step(mbpm, division))
            current += direct * count

    def test_extreme_carry_and_failure_before_mutation(self):
        d = WIDE_MAX
        clock = Pulses(Fraction(d - 1, d), (d - 1, d))
        self.assertEqual((clock.advance(), clock.phase), (1, d - 2))
        self.assertRaises(OverflowError, Pulses, Fraction(1, d), (1, 2))
        self.assertRaises(OverflowError, step, 127000, d)
        clock = Pulses(Fraction(SAMPLE_MAX), (1, 2))
        self.assertEqual(clock.advance(), SAMPLE_MAX)
        self.assertRaises(OverflowError, clock.advance)
        self.assertEqual((clock.sample, clock.phase), (SAMPLE_MAX, 1))


if __name__ == "__main__":
    unittest.main()
