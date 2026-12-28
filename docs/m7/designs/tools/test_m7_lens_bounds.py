"""D39 continuous eye crossings on one accepted, pinned BI1a segment.

Independent of WetLens's sampled path. Time in 480 Hz presentation ticks,
length in metres. Fractions enclose the signed eye height even in the
trigonometric example. The evaluation caps are trial limits.
"""
from fractions import Fraction as F
from math import ceil, cos, prod
from typing import NamedTuple, Optional
import unittest


def norms(*values):
    return all(isinstance(v, (int, F)) and v >= 0 for v in values)


def bounds(bands, vx, vy, ax=0, ay=0):
    """Uniform norms of eye velocity and acceleration, x denotes both horizontal axes.

    Fixed bands (|A|, |b|, ||k||, |omega|) and a common clock throughout.
    Differentiate q+d(q,t)=x twice. The inverse Jacobian costs <= 1/(1-L)
    each time. After moving d_q q'' left, each phase contributes at most
    |b| P² to the remainder, with P bounding absolute phase rate. Apply the
    same chain rule to f=y-h(q,t) to bound |f'| and |f''|.
    """
    bands = tuple(bands)
    if not norms(vx, vy, ax, ay) or not all(norms(*row) for row in bands):
        raise ValueError("need exact nonnegative norms")
    L = sum(b*k for A, b, k, w in bands)
    if L >= 1:
        raise ValueError("uncertified chop")
    inverse = F(1) / (1-L)
    speed = inverse * (vx + sum(b*w for A, b, k, w in bands))
    rates = [(A, b, k, k*speed+w) for A, b, k, w in bands]
    accel = inverse * (ax + sum(b*p*p for A, b, k, p in rates))
    return (vy + sum(A*p for A, b, k, p in rates),
            ay + sum(A*(k*accel+p*p) for A, b, k, p in rates))


PIN = ("game", 1, "sea", 1)  # view, camera generation, body, revision


class History(NamedTuple):
    tick: int
    wet: bool
    exit_tick: Optional[int] = None
    pin: tuple = PIN

    def live(self, tick):
        return self.exit_tick is not None and 0 <= tick-self.exit_tick < 1200


class Trace(NamedTuple):
    history: History
    changes: tuple  # ordered (left, right, wet_after) root brackets
    evaluations: int
    skips: int      # whole spans certified clear by speed or chord error


class Unresolved(ValueError):
    """Refuse the candidate, including its dry skip and any partial history."""


def advance(old, end, sample, limits, *, pin=PIN, cut=False, budget=65):
    """Continuous segment with bounds valid *between* every pair of samples.

    The pin covers the complete interval. Intermediate breaks must be declared
    even if endpoint identities match. A cut seeds from the new center only.
    """
    speed, accel = limits
    if (type(end) is not int or type(old.tick) is not int or not 1 <= end-old.tick <= 64
            or type(budget) is not int or not 1 <= budget <= 65 or not norms(speed, accel)):
        raise Unresolved("unqualified span")
    used = skips = 0
    changes = []
    exit_tick = old.exit_tick

    def point(t):
        nonlocal used
        if used >= budget:
            raise Unresolved("evaluation cap")
        used += 1
        value, error = sample(t)
        if not isinstance(value, (int, F)) or not norms(error):
            raise Unresolved("invalid enclosure")
        lo, hi = value-error, value+error
        if lo < 0 <= hi:
            raise Unresolved("uncertain sign")
        return lo, hi

    def visit(a, left, b, right):
        nonlocal skips, exit_tick
        dt = b-a
        wet, after = left[1] < 0, right[1] < 0  # equality is dry
        if wet == after:
            # A contact costs both clearances. Alternatively, a chord
            # with both ends farther than its maximum error excludes zero.
            u, v = (-left[1], -right[1]) if wet else (left[0], right[0])
            if min(u, v) > 0 and (u+v > speed*dt or min(u, v) > accel*dt*dt/8):
                skips += 1
                return
        # At every t the derivative differs from its interval mean by
        # <= accel*dt/2 (integrate accel*|t-s|/dt). A strict separation
        # proves monotonicity even when the endpoint signs are opposite.
        separation = max(left[0]-right[1], right[0]-left[1])
        if separation > accel*dt*dt/2:
            if wet == after:
                return
            if dt <= 1:
                changes.append((a, b, after))
                # Within a single clock edge, emergence is in (a,b].
                # Later entry cancels this provisional stamp even on that edge.
                exit_tick = None if after else ceil(b)
                return
        if dt <= F(1, 4096):
            raise Unresolved("refinement cap")
        # Split on integer knots first, then inside one clock edge.
        mid = F((a+b)//2) if dt > 1 else (a+b)/2
        center = point(mid)
        visit(a, left, mid, center)
        visit(mid, center, b, right)

    last = point(F(end))
    if cut or pin != old.pin:
        return Trace(History(end, last[1] < 0, None, pin), (), used, 0)
    first = point(F(old.tick))
    if old.wet != (first[1] < 0):
        raise Unresolved("opening mismatch")
    visit(F(old.tick), first, F(end), last)
    return Trace(History(end, last[1] < 0, exit_tick, pin), tuple(changes), used, skips)


BAND = (F(3, 2), F(1, 4), 1, F(1, 80))
SWELL = bounds([BAND], F(5, 16), 0)


def swell(t):
    """3 m crest-to-trough wave, 150 m/s eye, 6 rad/s opposing phase.

    x=q+cos(theta)/4, theta=q+t/80. Float iteration only proposes a point.
    Enclose sin and cos by their degree-25 Taylor polynomials plus Lagrange
    error. D15 residual transfers to height by H/(1-L) = 2.
    """
    x = 5*t/16-1
    guess = float(x)
    for _ in range(12):
        guess = float(x) - cos(guess+float(t)/80)/4
    q = F(round(guess*2**24), 2**24)
    phase = q+t/80
    sine, cosine, term = 0, 0, F(1)
    for n in range(26):
        if n % 2:
            sine += term
        else:
            cosine += term
        term *= (-phase if n % 2 else phase)/(n+1)
    error = abs(term)
    residual = abs(q+cosine/4-x) + error/4
    return -3*sine/2, 3*error/2 + 2*residual


class LensBounds(unittest.TestCase):
    def test_hidden_crest_and_tail(self):
        # WetLens.test_sampled_limits_and_revision's moving crest.
        def signed(t):
            return F(1, 4) - (1-(2*t-1)**2), 0

        self.assertEqual([signed(F(i))[0] for i in (0, 1)], [F(1, 4)]*2)
        trace = advance(History(0, False), 1, signed, (4, 8))
        self.assertEqual((trace.evaluations, trace.skips), (5, 2))
        self.assertEqual([wet for a, b, wet in trace.changes], [True, False])
        self.assertEqual(trace.history, History(1, False, 1))
        self.assertTrue(trace.history.live(1200))
        self.assertFalse(trace.history.live(1201))

    def test_two_and_three_contacts_within_one_edge(self):
        # Independent roots. Reverse orientation to test a brief emergence
        # and cancellation of a tail on the last entry.
        pairs = [(F(i, 16), F(j, 16)) for i in range(1, 15) for j in range(i+1, 16)]
        for roots in pairs + [(F(1, 8), F(1, 4), F(3, 8))]:
            for sign in (-1, 1):
                def signed(t):
                    return sign * prod(t-root for root in roots)/16, 0

                # Each factor has magnitude <=1. Differentiate one or two,
                # with the scale keeping eye speed <=3/16 m per tick.
                n = len(roots)
                wet = sign*(-1)**n < 0
                old = History(0, wet, None if wet else -20)
                limits = bounds([], 0, F(n, 16), ay=F(n*(n-1), 16))
                trace = advance(old, 1, signed, limits)
                self.assertEqual(len(trace.changes), n)
                if n == 3:
                    self.assertEqual(trace.evaluations, 37)
                for root, (a, b, after) in zip(roots, trace.changes):
                    wet = not wet
                    self.assertEqual(after, wet)
                    self.assertTrue(a <= root < b if wet else a < root <= b)
                self.assertEqual(trace.history, History(1, sign < 0, None if sign < 0 else 1))

    def test_boundary_ownership_and_reentry(self):
        # Dry exactly at tick 2, then re-enter at tick 4. Splitting at
        # either equality must give the same result as one whole segment.
        def signed(t):
            return (t-2)*(4-t)/64, 0

        limits = bounds([], 0, F(3, 32), ay=F(1, 32))
        old = History(0, True)
        whole = advance(old, 6, signed, limits)
        self.assertEqual([wet for a, b, wet in whole.changes], [False, True])
        for end in (2, 4, 6):
            old = advance(old, end, signed, limits).history
            self.assertEqual(old, History(end, end == 6, 2 if end < 6 else None))
        self.assertEqual(whole.history, old)

    def test_chopped_wave(self):
        self.assertEqual(SWELL, (F(13, 20), F(169, 450)))
        # theta+cos(theta)/4 = 13t/40-1 is strictly increasing in theta.
        # Exactly two zeros of sin(theta) over this frame, 0 and pi.
        # Independently bracket pi by 333/106 and 355/113.
        trace = advance(History(0, False), 16, swell, SWELL)
        entry, exit_ = trace.changes
        self.assertEqual(entry, (3, 4, True))
        self.assertEqual(exit_, (11, 12, False))
        self.assertTrue(entry[0] < F(50, 13) < entry[1])
        for pi in (F(333, 106), F(355, 113)):
            self.assertTrue(exit_[0] < (pi+F(3, 4))*40/13 < exit_[1])
        self.assertEqual(trace.history, History(16, False, 12))
        self.assertEqual((trace.evaluations, trace.skips), (11, 6))
        # Dropping the inverse factor underestimates an actual secant.
        a, ea = swell(F(9, 2))
        b, eb = swell(F(37, 8))
        without_inverse = F(3, 2)*(F(5, 16)+F(1, 320)+F(1, 80))
        self.assertGreater(8*(a-b-ea-eb), without_inverse)
        # With the eye at rest, both temporal terms still contribute.
        # A horizontal acceleration adds H/(1-L) times its norm.
        self.assertEqual(bounds([BAND], 0, 0, ax=1), (F(1, 40), 2+F(1, 1800)))

    def test_clear_spans_and_cuts(self):
        dry = History(0, False, -5)
        for sign in (1, -1):
            old = dry if sign > 0 else History(0, True)
            trace = advance(old, 64, lambda t: (sign*30, 1), SWELL, budget=2)
            self.assertEqual((trace.evaluations, trace.skips, trace.changes), (2, 1, ()))
            self.assertEqual(trace.history, old._replace(tick=64))
        for pin in (PIN, ("game", 1, "sea", 2), ("game", 1, "lake", 1)):
            for old in (dry, History(0, True)):
                trace = advance(old, 1, lambda t: (1, 0), SWELL, pin=pin,
                                cut=pin == PIN, budget=1)
                self.assertEqual(trace, Trace(History(1, False, None, pin), (), 1, 0))

    def test_grazing_with_height_error(self):
        # At the endpoints only the lower ends of the enclosures are
        # exact. Nominal values alone would certify a false clear span.
        old = History(0, False)
        limits = bounds([], 0, F(1, 8), ay=F(1, 4))
        for gap in (F(1, 2048), F(1, 4096)):
            def signed(t):
                error = F(1, 16) if t in (0, 1) else 0
                return ((t-F(1, 2))**2-gap**2)/8 + error, error

            if gap == F(1, 2048):
                trace = advance(old, 1, signed, limits)
                self.assertEqual(trace.history, History(1, False, 1))
                self.assertEqual(trace.evaluations, 25)
            else:
                with self.assertRaisesRegex(Unresolved, "refinement cap"):
                    advance(old, 1, signed, limits)

    def test_refuse_unproved_candidates(self):
        old = History(0, False, -5)
        for root in (0, F(1, 2), F(1, 3), 1):
            with self.assertRaisesRegex(Unresolved, "refinement cap"):
                advance(old, 1, lambda t: ((t-root)**2/8, 0), (F(1, 4), F(1, 4)))
        for end in (0, F(3, 2), 65):
            with self.assertRaisesRegex(Unresolved, "unqualified"):
                advance(old, end, swell, SWELL)
        for bad in ((float("inf"), 0), (0, float("nan")), (1, -1)):
            with self.assertRaisesRegex(Unresolved, "invalid enclosure"):
                advance(old, 1, lambda t: bad, (1, 1))
        with self.assertRaisesRegex(Unresolved, "uncertain sign"):
            advance(old, 1, lambda t: (1, 2), (1, 1))
        with self.assertRaisesRegex(Unresolved, "opening mismatch"):
            advance(old, 1, lambda t: (-1, 0), (1, 1))
        # Three close simple roots exhaust even the full evaluation cap.
        seen = set()

        def close_roots(t):
            seen.add(t)
            return -prod(t-F(i, 32) for i in (15, 16, 17))/16, 0

        with self.assertRaisesRegex(Unresolved, "evaluation cap"):
            advance(old, 1, close_roots, (F(3, 16), F(6, 16)))
        self.assertEqual(len(seen), 65)
        self.assertEqual(old, History(0, False, -5))
        for n in (4, 5):
            with self.assertRaisesRegex(ValueError, "chop"):
                bounds([BAND]*n, 1, 1)


if __name__ == "__main__":
    unittest.main()
