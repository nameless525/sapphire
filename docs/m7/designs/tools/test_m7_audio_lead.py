"""D19 command coverage. Assume replenished unity slabs and no device xruns."""
import math
import unittest
from fractions import Fraction


RATE, CONTROL, QUANTUM = 48_000, 800, 256


def ceil_div(x, y):
    return -(-x // y)


def cycle(fps, hz, pull):
    # Time advances by whole controls, device requests and mixer quanta.
    return math.lcm(Fraction(60, fps).denominator,
                    Fraction(hz, fps * pull).denominator,
                    Fraction(RATE, fps * QUANTUM).denominator)


def coverage(n, fps, hz=44_100, pull=511, *, early=False, callback_first=False,
             jitter=0, converter=0, dsp=0):
    """Pulls, exclusive command requirement and available release before cut n.

    Jitter is relative lateness in 48 kHz frames. Reserve the full continuous
    input span, including the converter's forward reads, from zero carry.
    """
    a = (n * RATE + jitter * fps) * hz
    b = fps * RATE * pull
    k = a // b + 1 if callback_first else ceil_div(a, b)
    quanta = ceil_div(k * pull * RATE + converter * hz, hz * QUANTUM)
    # 'early' grants the entire interval's release at its left edge.
    visible = n if early else n - 1
    return k, QUANTUM * quanta + dsp, CONTROL * (60 * visible // fps)


def peak(fps, hz=44_100, pull=511, **options):
    largest, first = 0, 0
    for n in range(1, cycle(fps, hz, pull) + 1):
        _, need, released = coverage(n, fps, hz, pull, **options)
        if need - released > largest:
            largest, first = need - released, n
    return largest, first


def mixed_peak(fps, hz=44_100, *, callback_first=False, jitter=0, converter=0, dsp=0):
    """Exact continuous-span peak over unrestricted 509/511 pulls.

    A last start at an integer device frame is followed by at most 511
    frames. Repeating the display phase eventually makes this start
    reachable, since any residue modulo 509 needs at most 508 511s.
    """
    largest = 0
    for n in range(1, cycle(fps, hz, 1) + 1):
        cut = (n * RATE + jitter * fps) * hz
        start = (cut - int(not callback_first)) // (fps * RATE)
        span = (start + 511) * RATE + converter * hz
        need = QUANTUM * ceil_div(span, hz * QUANTUM) + dsp
        largest = max(largest, need - CONTROL * (60 * (n - 1) // fps))
    return largest


class AudioLeadTests(unittest.TestCase):
    def test_even_early_publication_runs_short(self):
        for fps, period, n, witness in (
                (40, 1168, 13, (29, 16_384, 15_200)),
                (30, 292, 8, (24, 13_568, 12_800)),
                (60, 584, 527, (759, 422_400, 421_600))):
            self.assertEqual(cycle(fps, 44_100, 511), period)
            self.assertEqual(coverage(n, fps, early=True), witness)
            _, need, released = witness
            self.assertEqual(peak(fps, early=True), (need - released, n))

    def test_publication_at_display_edge_and_lost_tie(self):
        self.assertEqual(peak(40), (2400, 1130))
        self.assertEqual(peak(30), (2368, 8))
        self.assertEqual(peak(60), (1600, 527))
        self.assertEqual(730 * 44_100, 1575 * 511 * 40)
        self.assertEqual(coverage(730, 40), (1575, 876_032, 874_400))
        self.assertEqual(coverage(730, 40, callback_first=True),
                         (1576, 876_800, 874_400))
        self.assertEqual(peak(40, callback_first=True), (2400, 730))

    def test_independent_device_clock_and_carry(self):
        # Walk individual pulls instead of display edges. This bridge advances
        # by floor with a carried remainder. Compare to the continuous bound.
        for hz, pull in ((44_100, 511), (44_100, 509), (48_000, 509), (48_000, 511)):
            for fps in (30, 40, 60):
                count = cycle(fps, hz, pull) * hz // (fps * pull)
                phase = carry = generated = lead = excess = 0
                for i in range(count):
                    published = i * pull * fps // hz
                    available = CONTROL * (60 * published // fps)
                    advance, phase = divmod(phase + pull * RATE, hz)
                    fresh = QUANTUM * ceil_div(advance - carry, QUANTUM)
                    generated += fresh
                    carry += fresh - advance
                    lead = max(lead, generated - available)
                    span = QUANTUM * ceil_div((i+1) * pull * RATE, hz * QUANTUM)
                    self.assertLessEqual(generated, span)
                    excess = max(excess, span - generated)
                self.assertEqual((phase, carry), (0, 0))
                self.assertEqual(lead, peak(fps, hz, pull)[0])
                # At 195 x 509 @ 44.1 kHz the floor lands on a quantum
                # boundary with nonzero phase. The span reserves one more.
                self.assertEqual(excess, QUANTUM if (hz, pull) == (44_100, 509) else 0)

    def test_jitter_lookahead_and_hold_pressure(self):
        for fps in (40, 30):
            lead, _ = peak(fps, jitter=48)
            self.assertEqual(lead, 2432)
            self.assertEqual(ceil_div(lead, CONTROL), 4)
            self.assertEqual(peak(fps, converter=32)[0], 2432)
        self.assertEqual(peak(40, dsp=1)[0], 2401)
        self.assertEqual(peak(40, jitter=48, converter=32, dsp=33), (2497, 190))
        # A separate four-control pump arrives while all primed commands
        # remain held. Two future controls and all reserves are disjoint.
        records = (ceil_div(lead, CONTROL) + 4 + 2) * 2 * 192 + 200 + 4 * 24
        index_bytes = 128 * ceil_div(records * 4, 128)
        size = records * 128 + 4 * index_bytes + 8 * 128
        self.assertEqual((records, size, ceil_div(size, 16_384)), (4136, 596_992, 37))

    def test_mixed_pulls_change_the_required_control_count(self):
        hz, jitter = 44_100, 22
        pulls = [509] * 74 + [511] * 5
        start = sum(pulls[:-1])
        self.assertEqual(start, 39_710)
        for fps, n, fixed, phases in ((30, 27, 2368, 4), (40, 36, 2400, 16)):
            self.assertEqual(cycle(fps, hz, 1), phases)
            for p in set(pulls):
                self.assertEqual(peak(fps, hz, p, jitter=jitter)[0], fixed)
            self.assertEqual(ceil_div(fixed, CONTROL), 3)
            # Independent pull walk with rational phase and actual unused carry.
            phase = carry = generated = 0
            for pull in pulls:
                advance, phase = divmod(phase + pull * RATE, hz)
                fresh = QUANTUM * ceil_div(advance - carry, QUANTUM)
                generated += fresh
                carry += fresh - advance
            elapsed = Fraction(start, hz) - Fraction(jitter, RATE)
            self.assertEqual(int(elapsed * fps), n - 1)
            released = CONTROL * (60 * (n - 1) // fps)
            self.assertEqual((generated, released), (44_032, 41_600))
            self.assertEqual(mixed_peak(fps, jitter=jitter), generated - released)
            self.assertEqual(ceil_div(generated - released, CONTROL), 4)

    def test_mixed_envelope_with_converter_and_lost_ties(self):
        for hz in (44_100, 48_000):
            for fps in (30, 40, 60):
                for options in ({}, dict(callback_first=True), dict(jitter=48, converter=32, dsp=33)):
                    # These particular bounds are also attainable by fixed 511s.
                    self.assertEqual(mixed_peak(fps, hz, **options),
                                     peak(fps, hz, 511, **options)[0])


if __name__ == "__main__":
    unittest.main()
