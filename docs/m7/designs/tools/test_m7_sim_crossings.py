"""D27 exact decay fractions and D30 direct signed Q8 first crossings."""
from fractions import Fraction
from math import gcd
from random import Random
import unittest


MAX_TICK = 2**64 - 1
MAX_U48 = (1 << 48) - 1
MAX_RATE = 365 * 65536 * 512


def checked(value):
    if not 0 <= value < 2**128:
        raise OverflowError("u128")
    return value


def decay(quantum, carry, elapsed, rate):
    """Integrate one frozen segment, preserving the exact local remainder."""
    n, h = carry
    x, y = elapsed
    if (any(type(v) is not int for v in (n, h, x, y, quantum, rate))
            or min(h, y, quantum) <= 0 or not 0 <= rate <= MAX_RATE):
        raise ValueError("grid")
    t = checked(256 * quantum)
    for value in (n, h, x, y):
        checked(value)
    if gcd(n, h) != 1 or n // h >= t:
        raise ValueError("unsettled")
    if not rate or not x:
        return 0, (n, h)
    if h == y == 1:
        steps, remainder = divmod(checked(n + checked(x * rate)), t)
        return steps, (remainder, 1)
    # A difference between two exact clock cuts need not arrive reduced.
    g = gcd(x, y)
    x, y = x // g, y // g
    g = gcd(rate, y)
    rate, y = rate // g, y // g
    g = gcd(h, y)
    den = checked(h * (y // g))
    total = checked(checked(n * (y // g)) + checked(checked(x * rate) * (h // g)))
    # Subtracting a multiple of t*den preserves gcd(total, den). Reduce
    # now so the checked divisor never contains a cancelled factor.
    g = gcd(total, den)
    den //= g
    steps, remainder = divmod(total // g, checked(t * den))
    return steps, (remainder, den)


def direct(start, end, balance, cap, rate, target):
    """Inclusive destination, with an already eligible opening drained first."""
    if any(type(v) is not int for v in (start, end, balance, cap, rate, target)) or not (
            0 <= start <= end <= MAX_TICK and 0 <= balance <= cap <= 65535
            and 0 <= target <= cap and -32768 <= rate <= 32767):
        raise ValueError("range")
    if balance == target:
        return start
    if (target - balance) * rate <= 0:
        return None
    speed = abs(rate)
    phase = (start * speed) % 256
    gap = abs(target - balance) * 256 - phase
    delay = (gap + speed - 1) // speed
    return start + delay if delay <= end - start else None


def scalar(start, end, balance, cap, rate, target):
    direction = 1 if target > balance else -1
    phase = (start * abs(rate)) % 256
    for tick in range(start, end + 1):
        if (balance - target) * direction >= 0:
            return tick
        increment, phase = divmod(phase + abs(rate), 256)
        balance = min(cap, max(0, balance + (increment if rate >= 0 else -increment)))
    return None


def direct_stateful(start, end, balance, cap, rate, target, phase_q8, upkeep_reserve=0):
    """Canonical D30 stateful phase_q8 first crossing over full u48 pools and u48 reserves.

    The exact pool value is balance + phase_q8 / 256, and the rate is signed. A rise
    needs 256 D - phase units. A fall passes its threshold once the floor of the
    exact value reaches it, after 256 D + phase - 255 units. A pool at the effective cap
    has phase 0, so a caller settles the pool before it asks. A new reserve can lower the
    cap onto the balance; settle_stateful then drops the fraction.
    """
    if (any(type(v) is not int for v in (start, end, balance, cap, rate, target, phase_q8, upkeep_reserve))
            or not (0 <= start <= end <= MAX_TICK and 0 <= upkeep_reserve <= cap <= MAX_U48
                    and 0 <= phase_q8 <= 255 and -32768 <= rate <= 32767)):
        raise ValueError("range")
    eff_cap = cap - upkeep_reserve
    if not (0 <= balance <= eff_cap and 0 <= target <= eff_cap):
        raise ValueError("range")
    if balance == eff_cap and phase_q8:
        raise ValueError("phase at the cap")
    if balance == target:
        return start
    if (target - balance) * rate <= 0:
        return None
    speed = abs(rate)
    gap = abs(target - balance) * 256 + (-phase_q8 if rate > 0 else phase_q8 - 255)
    delay = (gap + speed - 1) // speed
    return start + delay if delay <= end - start else None


def scalar_stateful(start, end, balance, cap, rate, target, phase_q8, upkeep_reserve=0):
    """Step-by-step stateful phase_q8 reference over full u48 pools."""
    eff_cap = cap - upkeep_reserve
    if balance == eff_cap and phase_q8:
        raise ValueError("phase at the cap")
    direction = 1 if target > balance else -1
    phase = phase_q8
    for tick in range(start, end + 1):
        if (balance - target) * direction >= 0:
            return tick
        balance, phase = advance_stateful(balance, eff_cap, rate, 1, phase)
    return None


def settle_stateful(balance, eff_cap, phase_q8):
    """Clamp a pool after its effective cap changed. No fraction stays at the cap."""
    return (eff_cap, 0) if balance >= eff_cap else (balance, phase_q8)


def advance_stateful(balance, eff_cap, rate, ticks, phase_q8):
    """Advance a stateful pool by `ticks` of one signed rate, returning (balance, phase_q8).

    divmod floors, like i128 div_euclid and rem_euclid by 256. A clamp drops the fraction.
    """
    balance, phase_q8 = settle_stateful(balance, eff_cap, phase_q8)
    delta, phase = divmod(phase_q8 + ticks * rate, 256)
    balance += delta
    if balance < 0:
        return 0, 0
    if balance >= eff_cap:
        return eff_cap, 0
    return balance, phase


def binary(start, end, balance, cap, rate, target):
    """Prior integer lower-bound search for a reachable trigger, counting tests."""
    count = 0
    low, high = start, end
    while low < high:
        count += 1
        mid = (low + high) // 2
        delta = (mid * abs(rate)) // 256 - (start * abs(rate)) // 256
        at_mid = min(cap, max(0, balance + (delta if rate >= 0 else -delta)))
        reached = at_mid >= target if rate >= 0 else at_mid <= target
        if reached:
            high = mid
        else:
            low = mid + 1
    return low, count


class CrossingTests(unittest.TestCase):
    def test_reduce_joint_carry_before_multiplying_the_period(self):
        p = 60 * 2**32
        t = 256 * p
        g = 2**80 - 1
        self.assertEqual([(t*d).bit_length() for d in (2*g, 3*g, 6*g, 6*g//5)],
                         [127, 128, 129, 127])
        for a, b in ((2*g, 3*g), (3*g, 2*g)):
            self.assertEqual(decay(p, (1, a), (1, b), 1), (0, (1, 6*g//5)))
        # The same cut without cancellation still needs 129 bits.
        with self.assertRaises(OverflowError):
            decay(p, (1, 2*g), (2, 3*g), 1)
        # An exact expiry resets the carry to 0/1. Pauses return a value
        # independent of the caller's reusable decode buffer.
        self.assertEqual(decay(p, (t*g-1, g), (1, g), 1), (1, (0, 1)))
        carry = [1, 2*g]
        paused = decay(p, carry, (1, 3*g), 0)
        carry[0] = 3
        self.assertEqual(paused, (0, (1, 2*g)))

    def test_integral_path_keeps_checked_product_and_sum(self):
        maximum = 2**128 - 1
        self.assertEqual(decay(1, (255, 1), (maximum-255, 1), 1),
                         (maximum // 256, (255, 1)))
        for x, rate, carry in ((maximum, 2, 0), (maximum, 1, 1)):
            with self.assertRaises(OverflowError):
                decay(1, (carry, 1), (x, 1), rate)

    def test_elapsed_aliases_and_zero_rate_still_require_a_canonical_carry(self):
        p = 60 * 2**32
        # A unit duration written on a 100-bit clock grid used to form a
        # 146-bit divisor. Reduction first keeps the exact result in range.
        y = (1 << 100) - 1
        self.assertEqual((256 * p * y).bit_length(), 146)
        self.assertEqual(decay(p, (0, 1), (y, y), 1), (0, (1, 1)))
        with self.assertRaises(ValueError):
            decay(p, (0, 2), (0, y), 0)
        for alias in (True, 1.0, Fraction(1)):
            with self.assertRaises(ValueError):
                decay(p, (0, 1), (alias, y), 0)
            with self.assertRaises(ValueError):
                decay(p, (0, 1), (0, y), alias)
            for i in range(6):
                row = [0, 1, 0, 1, 1, 1]
                row[i] = alias
                with self.assertRaises(ValueError):
                    direct(*row)

    def test_all_signed_rates_and_first_crossing_neighbors(self):
        for rate in range(-32768, 32768):
            start = MAX_TICK - 256 + rate % 128
            target = 30000 + (13 if rate > 0 else -13)
            args = (start, start + 64, 30000, 65535, rate, target)
            actual = direct(*args)
            self.assertEqual(actual, scalar(*args))
            if actual is not None:
                self.assertIsNone(direct(start, actual - 1, *args[2:]))
                self.assertEqual(direct(start, actual, *args[2:]), actual)

    def test_crossing_extrema_replay_and_search_cost(self):
        for rate, before, target in ((1, 0, 65535), (-1, 65535, 0)):
            args = (0, 2**24 - 1, before, 65535, rate, target)
            self.assertEqual(binary(*args), (16776960, 24))
            self.assertEqual(direct(*args), 16776960)
        self.assertIsNone(direct(MAX_TICK, MAX_TICK, 0, 1, 256, 1))
        self.assertEqual(direct(1, 1, 4, 4, 0, 4), 1)
        self.assertIsNone(direct(2, 3, 7, 9, -1, 8))
        # Multiple thresholds can share one service quantum, including a clamp.
        self.assertEqual([direct(0, 1, 100, 100, -32768, t) for t in (99, 1, 0)], [1, 1, 1])
        for rate in (-1, 1):
            before = 4
            target = before + 2 * rate
            self.assertEqual(direct(255, 512, before, 6, rate, target), 512)
            self.assertEqual(direct(256, 512, before + rate, 6, rate, target), 512)
        for bad in ((1, 0, 0, 1, 1, 1), (0, 2**64, 0, 1, 1, 1), (0, 1, 1, 1, 32768, 0)):
            with self.assertRaises(ValueError):
                direct(*bad)

    def test_fractional_transfer_against_exact_rationals(self):
        rng = Random(42)
        for _ in range(2000):
            p = rng.randint(1, 1 << 38)
            h = rng.randint(1, 65536)
            carry = Fraction(rng.randrange(256 * p * h), h)
            elapsed = Fraction(rng.randrange(1 << 32), rng.randint(1, 65536))
            rate = rng.randrange(MAX_RATE + 1)
            original = (carry.numerator, carry.denominator)
            actual = decay(p, original, (elapsed.numerator, elapsed.denominator), rate)
            steps, residual = divmod(carry + elapsed * rate, 256 * p)
            self.assertEqual(actual, (steps, (residual.numerator, residual.denominator)))
            self.assertEqual(decay(p, original, (1, 7), 0), (0, original))

    def test_denominator_overflow_can_be_avoidable_or_real(self):
        p, h = 60 * 2**32, 2**60 - 1
        self.assertEqual((256 * p * h * h).bit_length(), 166)
        self.assertEqual((256 * p * h).bit_length(), 106)
        self.assertEqual(decay(p, (h - 1, h), (1, h), 1), (0, (1, 1)))
        # Different coprime denominators still exceed the checked budget.
        with self.assertRaises(OverflowError):
            decay(p, (1, h), (1, h - 1), 1)
        with self.assertRaises(ValueError):
            decay(p, (256 * p, 1), (1, h), 0)
        with self.assertRaises(OverflowError):
            decay(1 << 120, (0, 1), (0, 1), 0)

    def test_stateful_phase_q8_zero_buff_toggle_exploit_and_u48_reserves(self):
        # Full u48 pool & u48 summon reserve (> u32::MAX) parity.
        cap_u48 = 10**12
        reserve_u48 = 5 * 10**9  # > 2^32 - 1 (would truncate under legacy upkeep_reserve_u32!)
        eff_cap = cap_u48 - reserve_u48
        for phase in (0, 1, 127, 255):
            for rate in (-32768, -257, -1, 1, 257, 32767):
                bal = eff_cap // 2
                target = bal + (7 if rate > 0 else -7)
                got = direct_stateful(100, 3000, bal, cap_u48, rate, target, phase, reserve_u48)
                exp = scalar_stateful(100, 3000, bal, cap_u48, rate, target, phase, reserve_u48)
                self.assertEqual(got, exp)
        # Buff-toggle anti-exploit proof: alternating between rate=64 and rate=192
        # every single tick over 256 ticks yields EXACTLY (128*64 + 128*192) // 256 = 128 units,
        # 0% phantom regen (unlike stateless (start * speed) % 256!).
        bal, phase = 0, 0
        for tick in range(256):
            rate = 64 if tick % 2 == 0 else 192
            bal, phase = advance_stateful(bal, eff_cap, rate, 1, phase)
        self.assertEqual((bal, phase), (128, 0))
        # Reject invalid phase_q8 or reserve > cap.
        for bad in ((0, 10, 0, 100, 1, 1, 256, 0), (0, 10, 0, 100, 1, 1, -1, 0),
                    (0, 10, 0, 100, 1, 1, 0, 101)):
            with self.assertRaises(ValueError):
                direct_stateful(*bad)

    def test_stateful_phase_is_signed_across_drain_and_regen(self):
        # Old unsigned phase: each -255, +1 pair paid out one free unit, up to the cap.
        balance, phase = 100, 0
        for _ in range(1000):
            balance, phase = advance_stateful(balance, 1000, -255, 1, phase)
            balance, phase = advance_stateful(balance, 1000, 1, 1, phase)
        self.assertEqual((balance, phase), (0, 1))
        # Inside the clamps the pool equals the exact signed sum, in one batch or in steps.
        rng = Random(1130)
        cap = 1 << 40
        for _ in range(200):
            batched = stepped = (cap // 2, rng.randrange(256))
            exact = batched[0] * 256 + batched[1]
            for _ in range(20):
                rate, ticks = rng.randint(-32768, 32767), rng.randint(0, 9)
                exact += rate * ticks
                batched = advance_stateful(batched[0], cap, rate, ticks, batched[1])
                for _ in range(ticks):
                    stepped = advance_stateful(stepped[0], cap, rate, 1, stepped[1])
                self.assertEqual(batched, divmod(exact, 256))
                self.assertEqual(stepped, batched)
        # A clamp keeps no fraction, so the exact value never leaves [0, cap].
        self.assertEqual(advance_stateful(9, 10, 257, 1, 5), (10, 0))
        self.assertEqual(advance_stateful(10, 10, -1, 1, 0), (9, 255))
        self.assertEqual(advance_stateful(0, 10, -1, 1, 0), (0, 0))
        self.assertEqual(advance_stateful(0, 10, -1, 1, 1), (0, 0))

    def test_no_fraction_stays_when_a_reserve_lowers_the_cap_onto_the_balance(self):
        # The pool holds 10 + 200/256 of 15 when a reserve of 5 lowers the cap to 10.
        stale = (0, 900, 10, 15, -1, 9, 200, 5)
        for crossing in (direct_stateful, scalar_stateful):
            with self.assertRaisesRegex(ValueError, "phase at the cap"):
                crossing(*stale)
        for balance, phase, settled in ((10, 200, (10, 0)), (12, 200, (10, 0)), (9, 200, (9, 200))):
            self.assertEqual(settle_stateful(balance, 10, phase), settled)
            # A pool that nobody settled gives the same result as a settled one.
            for rate in (-257, -1, 0, 1, 257):
                for ticks in (0, 1, 3):
                    self.assertEqual(advance_stateful(balance, 10, rate, ticks, phase),
                                     advance_stateful(*settled[:1], 10, rate, ticks, settled[1]))
        self.assertEqual(advance_stateful(10, 10, -1, 1, 200), (9, 255))
        settled = (0, 900, 10, 15, -1, 9, 0, 5)
        self.assertEqual(direct_stateful(*settled), 1)
        rng = Random(1121)
        for _ in range(5000):
            cap = rng.randint(1, 12)
            reserve = rng.randint(0, cap - 1)
            balance, phase = settle_stateful(rng.randint(0, cap), cap - reserve, rng.randrange(256))
            args = (3, 3 + rng.randint(0, 900), balance, cap, rng.randint(-300, 300),
                    rng.randint(0, cap - reserve), phase, reserve)
            self.assertEqual(direct_stateful(*args), scalar_stateful(*args), args)

    def test_stateful_thresholds_match_stepping_from_every_phase(self):
        for phase in range(256):
            for rate in (-32768, -300, -256, -255, -2, -1, 1, 2, 255, 256, 300, 32767):
                for distance in (1, 2, 5):
                    target = 500 + (distance if rate > 0 else -distance)
                    args = (7, 7 + 1600, 500, 1000, rate, target, phase)
                    self.assertEqual(direct_stateful(*args), scalar_stateful(*args))


if __name__ == "__main__":
    unittest.main()
