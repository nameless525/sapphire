"""D27 OB4. Exact Q16 market steps on one frozen scheduler interval.

Count evaluations of the EMA increment, excluding the extra work to find a
run length. A tie can therefore cost more. No timings or engine integration.
"""
from typing import NamedTuple

Q = 1 << 16
LOW, HIGH = -(1 << 31), (1 << 31) - 1
LAST = (1 << 64) - 1


class Advance(NamedTuple):
    price: int
    last: int
    evaluations: int
    crossed: bool
    length_divisions: int


def advance(p, q, w, last, through, *, budget, threshold=None, observed=False):
    """Advance (last, through] under a finite evaluation quota.

    The scheduler drains existing effects first and sets through to the last
    step allowed before any change, expiry or settlement, respecting tie order.
    Supply the nearest armed threshold in the direction of travel. Return at
    its first crossing, or after one scalar step for a per-step observer.
    Recheck inputs on every resume. No pending run survives a rollback.
    """
    for value, lo, hi in ((p, LOW, HIGH), (q, LOW, HIGH), (w, 0, Q),
                          (last, 0, LAST), (through, last, LAST), (budget, 0, LAST),
                          (threshold if threshold is not None else 0, LOW, HIGH)):
        if type(value) is not int or not lo <= value <= hi:
            raise ValueError("invalid market interval")
    if type(observed) is not bool:
        raise ValueError("invalid observer flag")
    count = divisions = 0
    while last < through and count < budget:
        count += 1
        # Widen both operands before subtracting. |product| < 2**48.
        product = (q - p) * w
        if observed or through - last == 1:
            a, k = product // Q, 1
        else:
            a, r = divmod(product, Q)
            if not a:
                return Advance(p, through, count, False, divisions)
            # At offset j the remainder would be r - j*w*a. Stay in
            # [0,Q-1] for each included step, starting with offset zero.
            room = r if a > 0 else Q - 1 - r
            stride = w * abs(a)
            k = 1
            if stride <= room:
                divisions += 1
                k = min(through - last, 1 + room // stride)
        # A weighted mean rounded down stays between the integer endpoints.
        # Hence |k*a| <= |q-p| even with a u64 interval. Use signed i64.
        end = p + k * a
        assert min(p, q) <= end <= max(p, q)
        if threshold is not None and (p < threshold <= end or end <= threshold < p):
            if k == 1:
                return Advance(end, last + 1, count, True, divisions)
            first = 1 + (abs(threshold - p) - 1) // abs(a)
            return Advance(p + first * a, last + first, count, True, divisions + 1)
        p, last = end, last + k
        if observed:
            break
    return Advance(p, last, count, False, divisions)


def settle_fee_q16_q32(buyer_q16, buyer_fee_carry_q16, seller_q16, treasury_q16, goods_q16, fee_rate_q16):
    """Per-account Q16/Q32 buyer-paid additive fee settlement with zero drift and zero cross-payer leak.

    Matches D27/test_m7_market_settlement.py/worldscale_fields_econ.rs:
      raw_q32 = goods_q16 * fee_rate_q16 + buyer_fee_carry_q16
      fee_q16 = raw_q32 >> 16; new_carry_q16 = raw_q32 & (Q - 1)
      buyer -= goods_q16 + fee_q16; seller += goods_q16; treasury += fee_q16
    Total M2 (buyer + seller + treasury) is conserved identically (delta == 0).
    """
    if any(type(v) is not int for v in (buyer_q16, buyer_fee_carry_q16, seller_q16,
                                        treasury_q16, goods_q16, fee_rate_q16)):
        raise ValueError("invalid Q16/Q32 settlement operand")
    if not (0 <= buyer_fee_carry_q16 < Q and 0 <= fee_rate_q16 <= Q and goods_q16 >= 0):
        raise ValueError("invalid Q16/Q32 fee bounds")
    raw_q32 = goods_q16 * fee_rate_q16 + buyer_fee_carry_q16
    fee_q16 = raw_q32 >> 16
    new_carry_q16 = raw_q32 & (Q - 1)
    total_debit = goods_q16 + fee_q16
    if buyer_q16 < total_debit:
        raise ValueError("insufficient buyer balance")
    new_buyer = buyer_q16 - total_debit
    new_seller = seller_q16 + goods_q16
    new_treasury = treasury_q16 + fee_q16
    assert new_buyer + new_seller + new_treasury == buyer_q16 + seller_q16 + treasury_q16
    return new_buyer, new_carry_q16, new_seller, new_treasury, fee_q16


def run():
    rows = []
    for start, target, observed, fixture in (
        (Q, 175505, False, "Bread 65536 to target 175505, ends at 128621"),
        (LOW, HIGH, False, "i32 minimum to maximum, every increment differs"),
        (Q, 175505, True, "Bread observed every step, scalar path"),
    ):
        steps, w = 3600, 16
        p = reference = start
        last = baseline = candidate = divisions = 0
        while last < steps:
            result = advance(p, target, w, last, steps, budget=steps, observed=observed)
            assert last < result.last <= steps
            for _ in range(last, result.last):
                reference = ((Q - w) * reference + w * target) // Q
                baseline += 1
            assert result.price == reference
            p, last = result.price, result.last
            candidate += result.evaluations
            divisions += result.length_divisions
        rows.append(dict(name="OB4 market catch-up", unit="EMA increment evaluations",
                         fixture=f"{fixture}, w=16, {divisions} extra run-length divisions",
                         baseline=baseline, optimized=candidate))
    return rows


if __name__ == "__main__":
    print(run())
