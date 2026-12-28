"""Independent R11 checks in binary64. No native helpers or third-party packages."""
import math

# Sparse power basis indexed by (power of NoV, power of alpha). This deliberately
# differs from the shader's f32 evaluation order and supports a positivity proof.
LOSS_NUM = {(1, 2): 0.628696292, (1, 4): 4.25187708}
LOSS_DEN = {
    (3, 0): 1., (4, 0): -1.41552736, (5, 0): 0.94125358,
    (3, 1): 4.80014699, (4, 1): -4.08310985,
    (1, 2): 2.36061426, (2, 2): -9.76254794, (3, 2): 5.00126168,
    (1, 3): 7.00964889, (0, 3): 2.62160206, (0, 4): -3.29315308, (0, 5): 1.84232923,
}
BIAS_NUM = {
    (2, 0): 1.00654361, (3, 0): -0.997710497,
    (0, 1): 0.00051479184, (1, 1): 3.30815090, (2, 1): -6.33318454, (3, 1): 5.66634840,
    (0, 2): 5.43379139, (0, 3): -4.31367415, (0, 4): 2.36432023, (2, 2): 15.8455387,
}
BIAS_DEN = {(2, 0): 1., (1, 1): 3.33479612, (0, 2): 5.79895817, (0, 3): 69.93591135}


def analytic(v, r):
    """Evaluate the two rational functions with independent monomial sums."""
    v = min(1., max(0., v))
    a = min(1., max(.045, r)) ** 2

    def value(poly):
        return math.fsum(c * v ** i * a ** j for (i, j), c in poly.items())

    e = 1. - value(LOSS_NUM) / value(LOSS_DEN)
    b = e * min(1., max(0., (1. - v) ** 4 * value(BIAS_NUM) / value(BIAS_DEN)))
    return e - b, b


def lookup(texels, v, r):
    """Read the little-endian LUT as a linear sampler with exact weights."""
    s = math.sqrt(v)
    x = 15.5 * (s + s * (1 + r) / (s + r))
    t = (r - .045) / .955
    y = 15.5 * (3 * t - t * t)
    i, j = min(int(x), 30), min(int(y), 30)
    dx, dy = x - i, y - j

    def channel(c):
        return sum(wx * wy * texels[32 * v0 + u0][c]
                   for v0, wy in ((j, 1 - dy), (j + 1, dy))
                   for u0, wx in ((i, 1 - dx), (i + 1, dx)))

    e, b = channel(0), channel(1)
    return e - b, b


def visible_dfg(v, r, samples):
    """Correlated Smith (A, B) and direct E with the 60,000 NDF cap.

    Integrate visible GGX normals by spherical-cap sampling. Unlike R11's
    quadrature, the visibility PDF cancels the grazing singularity directly.
    samples contains (u, radical_inverse) pairs with u strictly between 0 and 1.
    """
    a = r * r
    vx = math.sqrt(1 - v * v)
    tv = math.hypot(v, a * vx)
    sx, sz = a * vx / tv, v / tv
    e = b = capped = 0.
    for u, p in samples:
        hz = (1 + sz) * u
        cz = hz - sz
        cx = math.sqrt(1 - cz * cz) * math.cos(math.tau * p)
        inv = 1 / math.sqrt(hz * hz + a * a * (1 - cz * cz + sx * (sx + 2 * cx)))
        vh = (a * vx * (sx + cx) + v * hz) * inv
        nh = hz * inv
        l = 2 * vh * nh - v
        if l <= 0:
            continue
        tl = math.sqrt(a * a + (1 - a * a) * l * l)
        w = l * (v + tv) / (l * tv + v * tl)
        e += w
        b += w * (1 - vh) ** 5
        inverse_d = math.pi * ((1 - nh * nh + (a * nh) ** 2) / a) ** 2
        capped += w * min(1., 60_000 * inverse_d)
    n = len(samples)
    return (e - b) / n, b / n, capped / n
