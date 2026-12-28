"""Offline proof for one static chain of eight diffuse rooms.

Each adjacent pair has one source. The three shutters between pairs are
opaque or open. Compute all eight full operators before sharing any bytes.
"""
from dataclasses import dataclass
from fractions import Fraction as F
import math
import struct

ROOMS = ("Lamp room", "Ticket hall", "Waiting room", "Bay window",
         "Tea stove", "Mail desk", "Stairs", "Skylight")
# Irradiance incident on both sides of one room per basis, before reflection.
SOURCES = ((0, (96, 39, 12)), (3, (18, 28, 44)), (4, (34, 13, 5)), (7, (14, 24, 40)))
AREAS = (64, 80, 72, 84, 90, 66, 76, 88)
RHO64 = ((48, 37, 34), (36, 41, 37), (45, 44, 40), (40, 44, 48),
         (48, 36, 30), (35, 40, 38), (35, 43, 38), (47, 43, 33))
Q = 4096
RGB_PAIR = struct.Struct("<6f")
PLAN_BYTES = 64
SIZE = PLAN_BYTES + 50 * RGB_PAIR.size


def integer(x, limit, name):
    if type(x) is not int or not 0 <= x < limit:
        raise ValueError(name)
    return x


def f32(x):
    return struct.unpack("<f", struct.pack("<f", x))[0]


def exchange(mask, split=False):
    """Reciprocal visibility. Each aperture sees only the two facing sides."""
    integer(mask, 8, "apertures")
    stride = 2 if split else 1
    n = 8 * stride
    c = [[0] * n for _ in range(n)]
    for i, conductance in enumerate((12, 8, 14, 8, 12, 9, 16)):
        if i % 2 == 0 or mask & (1 << (i // 2)):
            j = stride * (i + 1)
            c[j - 1][j] = c[j][j - 1] = conductance
    for i in range(n):
        if split:
            c[i][i ^ 1] = 3
        # Four units per room escape. Closing returns area to the same side.
        c[i][i] = (AREAS[i // stride] - 4) // stride - sum(c[i])
    return c


def transport(areas, c, rho):
    n = len(areas)
    if (not 1 <= n <= 16 or len(c) != n or len(rho) != n
            or any(len(row) != n for row in c)
            or any(type(a) is not int or a <= 0 for a in areas)
            or any(type(x) is not F or not 0 <= x <= 1 for x in rho)):
        raise ValueError("area or reflectance")
    for i, row in enumerate(c):
        if (any(type(x) is not int or x < 0 or x != c[j][i] for j, x in enumerate(row))
                or sum(row) > areas[i]):
            raise ValueError("nonreciprocal or excessive exchange")
    return [[x * rho[j] / areas[i] for j, x in enumerate(row)] for i, row in enumerate(c)]


def patches(mask, channel, split=True):
    """The same incident irradiance and room reflectance in both controls."""
    integer(channel, 3, "channel")
    stride = 2 if split else 1
    areas = [a // stride for a in AREAS for _ in range(stride)]
    rho = [F(row[channel], 64) for row in RHO64 for _ in range(stride)]
    t = transport(areas, exchange(mask, split), rho)
    b = [[sum(row[o * stride:(o + 1) * stride]) * rgb[channel] for o, rgb in SOURCES]
         for row in t]
    return t, b


def model(mask, channel):
    """Eliminate the unbound right sides exactly. They cannot see one another."""
    t, b = patches(mask, channel)
    right = range(1, 16, 2)
    for i in right:
        if 1 - t[i][i] < F(1, 16) or any(t[i][j] for j in right if j != i):
            raise ValueError("unsupported hidden exchange")
    left_t, left_b = [], []
    for i in range(0, 16, 2):
        neighbors = [(j, t[i][j] / (1 - t[j][j])) for j in right if t[i][j]]
        left_t.append([t[i][k] + sum(w * t[j][k] for j, w in neighbors) for k in range(0, 16, 2)])
        left_b.append([b[i][k] + sum(w * b[j][k] for j, w in neighbors) for k in range(4)])
    return left_t, left_b


def solve(t, b):
    """Gauss-Jordan on [I-T | B]. All right-hand sides share the pivots."""
    n = len(t)
    rows = [[F(i == j) - x for j, x in enumerate(row)] + list(b[i])
            for i, row in enumerate(t)]
    for j in range(n):
        pivot = rows[j][j]
        if pivot <= 0:
            raise ValueError("singular or unstable")
        rows[j] = [x / pivot for x in rows[j]]
        for i, row in enumerate(rows):
            if i != j and row[j]:
                rows[i] = [x - row[j] * y for x, y in zip(row, rows[j])]
    return [row[n:] for row in rows]


@dataclass(frozen=True)
class Bound:
    min_d: F
    q: F
    residual: F
    error: F
    peak: F
    relative: F


def _relative_error(u, y, residual, initial, gamma):
    """Propagate certified envelopes, including the prior uniform tail.

    Exact zeros have zero error. For positive coefficients, a bound h on
    |Y - Ŷ| gives (h + γ Ŷ)/(Ŷ - h) relative to exact Y. Only the offline
    proof sees this recurrence. The runtime has no temporal feedback.
    """
    sparse = [[(j, a) for j, a in enumerate(row) if a] for row in u]
    worst = F(0)
    for k, column in enumerate(zip(*y)):
        active = [i for i, x in enumerate(column) if x]
        h = [initial if x else F(0) for x in column]
        for _ in range(12):
            h = [residual[i][k] + sum(a * h[j] for j, a in sparse[i])
                 for i in range(len(column))]
        for i in active:
            x = column[i]
            if h[i] >= x:
                raise ValueError("unresolved relative error")
            worst = max(worst, (h[i] + gamma * x) / (x - h[i]))
    if worst > F(1, 1_000_000):
        raise ValueError("relative error")
    return worst


def certify(t, b, rounded):
    """Posterior test on decoded f32 values. No use of solve() or its pivots."""
    n = len(t)
    if (not 1 <= n <= 8 or len(b) != n or len(rounded) != n or not 1 <= len(b[0]) <= 4
            or any(len(row) != n for row in t)
            or any(len(row) != len(b[0]) for rows in (b, rounded) for row in rows)
            or any(type(x) is not F or x < 0 for rows in (t, b) for row in rows for x in row)):
        raise ValueError("invalid model")
    d = [1 - row[i] for i, row in enumerate(t)]
    if min(d) < F(1, 16):
        raise ValueError("self bounce")
    u = [[x / d[i] if j != i else F(0) for j, x in enumerate(row)] for i, row in enumerate(t)]
    q = max(map(sum, u))
    if q > F(1, 2):
        raise ValueError("cross bounce")
    reach = [sum((x > 0) << k for k, x in enumerate(row)) for row in b]
    for _ in range(n - 1):
        for i in range(n):
            for j in range(n):
                if t[i][j]:
                    reach[i] |= reach[j]
    for i, row in enumerate(rounded):
        for k, x in enumerate(row):
            if type(x) is not float or not math.isfinite(x) or math.copysign(1, x) < 0 or f32(x) != x:
                raise ValueError("invalid f32")
            if bool(reach[i] & (1 << k)) != (x > 0):
                raise ValueError("false or missing light")
            if x and x < Q * 2.0 ** -126:
                raise ValueError("subnormal product")
    y = [[F(x) for x in row] for row in rounded]
    errors = []
    for i, row in enumerate(y):
        errors.append([abs(b[i][k] / d[i] + sum(a * y[j][k] for j, a in enumerate(u[i])) - x)
                       for k, x in enumerate(row)])
    residual = max(map(sum, errors))
    norm = max(map(sum, y))
    gamma = F(7, 2**24 - 7)  # four products, three additions, exact Q12 input
    peak = norm * (1 + gamma)
    initial = residual / (1 - q)
    error = initial + gamma * norm
    if peak > 8192 or error > F(1, Q):
        raise ValueError("irradiance or residual")
    relative = _relative_error(u, y, errors, initial, gamma)
    return Bound(min(d), q, residual, error, peak, relative)


def _spans():
    # Order by the left and right ends of the connected interval, then
    # receiver pair, then incident source. Nothing crosses a closed cut.
    start = {}
    cursor = 0
    for left in range(4):
        for right in range(left, 4):
            length = right - left + 1
            start[left, right] = cursor
            cursor += length * length
    for mask in range(8):
        for pair in range(4):
            left = right = pair
            while left > 0 and mask & (1 << (left - 1)):
                left -= 1
            while right < 3 and mask & (1 << right):
                right += 1
            count = right - left + 1
            yield mask, pair, start[left, right] + (pair - left) * count, left, count


def span(data, mask, pair):
    address = 8 * mask + 2 * pair
    code = data[address + 1]
    return PLAN_BYTES + RGB_PAIR.size * data[address], code & 3, (code >> 2) + 1


def unfold(data):
    """Check address plan and reconstruct every coefficient consumed on target."""
    if type(data) is not bytes or len(data) != SIZE:
        raise ValueError("table size")
    maps = [[[(0.0,) * 3 for _ in SOURCES] for _ in AREAS] for _ in range(8)]
    for mask, pair, offset, first, count in _spans():
        address, k, length = span(data, mask, pair)
        if (address, k, length) != (PLAN_BYTES + RGB_PAIR.size * offset, first, count):
            raise ValueError("table span")
        for j in range(count):
            both = RGB_PAIR.unpack_from(data, address + RGB_PAIR.size * j)
            maps[mask][pair * 2][k + j] = both[:3]
            maps[mask][pair * 2 + 1][k + j] = both[3:]
    return maps


def audit(data):
    maps = unfold(data)
    bounds = []
    for mask, rows in enumerate(maps):
        for channel in range(3):
            t, b = model(mask, channel)
            bounds.append(certify(t, b, [[rgb[channel] for rgb in row] for row in rows]))
    return tuple(bounds)


def bake():
    """Fold only bit-identical repeated blocks. Reject lossy deduplication."""
    plan = bytearray()
    fields = {}
    for m in range(8):
        fields[m] = [solve(*model(m, c)) for c in range(3)]
    records = [None] * 50
    for mask, pair, offset, first, count in _spans():
        plan.extend((offset, first | ((count - 1) << 2)))
        for k in range(4):
            values = [field[i][k] for i in (pair * 2, pair * 2 + 1) for field in fields[mask]]
            if not first <= k < first + count:
                if any(values):
                    raise ValueError("unmodeled opening")
                continue
            slot = offset + k - first
            packed = RGB_PAIR.pack(*values)
            if records[slot] not in (None, packed):
                raise ValueError("configuration-dependent block")
            records[slot] = packed
    data = bytes(plan) + b"".join(records)
    return data, audit(data)
