"""AN6 / BI5 optical controls. Eye at zero, +z forward, +y up, units in metres."""
from fractions import Fraction as F
from math import exp, expm1, hypot, isfinite, isqrt
from typing import NamedTuple, Optional


class Layer(NamedTuple):
    sigma: float             # extinction at or below the base
    beta: float = 0.0        # exponential falloff per metre
    base: float = 0.0        # height relative to the eye


class Gate(NamedTuple):
    low: tuple               # receiver RGB envelope for this draw
    high: tuple
    source: tuple            # constant in-scattered radiance per extinction
    display_gain: float      # Lipschitz gain for this display transform and range
    numeric_error: float     # combined scene-linear error, both paths
    limit: float             # tolerated absolute display error, infinity norm


class Choice(NamedTuple):
    path: str
    reason: str
    transmittance: Optional[F] = None
    display: Optional[F] = None


class Envelope(NamedTuple):
    """Conservative bounds for every triangle in a draw, including deformation."""
    edge2: F                 # maximum squared edge length
    radius2: F               # maximum squared enclosing disk radius
    near: F                  # lower bound on eye-relative z
    bottom: F                # lower and upper bounds on eye-relative y
    top: F


def _value(x):
    if type(x) not in (int, float, F) or not isfinite(x):
        raise ValueError("expected finite scalar")
    return F(x)


def _xyz(v):
    x, y, z = v
    return _value(x), _value(y), _value(z)


def _layer(layer):
    sigma, beta, base = _xyz(layer)
    if min(sigma, beta) < 0:
        raise ValueError("negative extinction or falloff")
    return sigma, beta, base


def _sqrt(x, up):
    # Enclose the exact root between adjacent multiples of 2^-32.
    q = isqrt((x.numerator << 64) // x.denominator)
    return F(q + int(up and q*q*x.denominator < x.numerator << 64), 1 << 32)


def _norm2(v):
    return sum(t*t for t in v)


def _sub(a, b):
    return tuple(x-y for x, y in zip(a, b))


def _geometry(vertices):
    a, b, c = xyz = tuple(map(_xyz, vertices))
    z = min(p[2] for p in xyz)
    if z <= 0:
        return None, "eye plane"
    u, v = _sub(b, a), _sub(c, a)
    d, e, f = sorted((_norm2(u), _norm2(v), _norm2(_sub(c, b))))
    if f > 64:
        return None, "edge"
    normal = tuple(u[i-2]*v[i-1] - u[i-1]*v[i-2] for i in range(3))
    n2 = _norm2(normal)
    if n2 == 0:
        return None, "degenerate"
    # Minimal enclosing disk, with the longest edge as diameter for
    # right/obtuse triangles, otherwise the circumcircle.
    radius2 = f/4 if f >= d+e else d*e*f/(4*n2)
    bounds = Envelope(f, radius2, z, min(p[1] for p in xyz), max(p[1] for p in xyz))
    return bounds, (xyz, normal, n2)


def envelope(triangles):
    """Offline reference builder. Invalid geometry has no usable envelope."""
    result = None
    for triangle in triangles:
        t, _ = _geometry(triangle)
        if t is None:
            return None
        if result is None:
            result = t
        else:
            result = Envelope(max(t.edge2, result.edge2), max(t.radius2, result.radius2),
                              min(t.near, result.near), min(t.bottom, result.bottom),
                              max(t.top, result.top))
    return result


def _meshlet(bounds, layers):
    """Density-independent bound. No sqrt, exp or per-triangle loop at selection."""
    d2, r2, z, bottom, top = map(_value, bounds)
    if not (0 < d2 <= 64 and d2/4 <= r2 <= d2/3 and z > 0 and bottom <= top):
        return None, "invalid envelope"
    falloff = F(0)
    for sigma, beta, base in layers:
        if sigma == 0 or beta == 0 or max(top, 0) <= base:
            continue
        if min(bottom, 0) < base:
            return None, "layer boundary"
        falloff = max(falloff, beta)
    x = falloff*z
    return min(F(1), r2*(13 + 44*x + 13*x*x)/(48*z*z)), "smooth"


def _triangle(vertices, layers, tighter):
    bounds, data = _geometry(vertices)
    if bounds is None:
        return None, data
    xyz, normal, n2 = data
    h2 = sum(x*y for x, y in zip(xyz[0], normal))**2 / n2
    far2 = max(map(_norm2, xyz))
    near, far = max(bounds.near, _sqrt(h2, False)), _sqrt(far2, True)
    # Tangential speed limits for ray length and height along any unit edge.
    radial = _sqrt(1 - h2/far2, True)
    vertical = _sqrt(1 - normal[1]**2/n2, True)
    low, high = min(0, bounds.bottom), max(0, bounds.top)
    a0 = amin = a1 = a2 = F(0)
    for sigma, beta, base in layers:
        a0 += sigma
        if sigma == 0 or beta == 0 or high <= base:
            amin += sigma
        elif low < base:
            return None, "layer boundary"
        else:
            # Ray-average density A(y). Bound |A'| and A'' using integrals
            # of t and t^2, and A from below using exp(-x) >= 1-x.
            amin += sigma * max(0, 1-beta*(high/2-base))
            a1 += sigma*beta/2
            a2 += sigma*beta**2/3
    tau = near*amin
    tmax = 1 / (1 + tau + tau**2/2 + tau**3/6 + tau**4/24)
    if tighter:
        radius2 = bounds.radius2
        g = radial*a0 + far*vertical*a1
        k = a0/near + far*vertical**2*a2
        curvature = max(g*g, k) + 2*radial*vertical*a1
    else:
        radius2 = bounds.edge2/3
        curvature = (a0 + far*a1)**2 + a0/near + 2*a1 + far*a2
    return min(F(1), tmax*curvature*radius2/2), "smooth"


def choose(triangles, layers, gate=None, *, enabled=False, hazards=None, tighter=True):
    """One choice per frozen draw. An empty hazard list is an explicit attestation.

    Unknown inputs revert to inline BI5. Invalid numerical parameters are errors.
    Do not retain a choice over a change to geometry, eye, receiver or medium.
    """
    if enabled is not True:
        return Choice("fragment", "disabled")
    if gate is None or hazards is None:
        return Choice("fragment", "unproved")
    if tuple(hazards):
        return Choice("fragment", "unsupported")
    layers = tuple(map(_layer, layers))
    if not 1 <= len(layers) <= 2:
        return Choice("fragment", "unsupported profile")
    low, high, source = map(_xyz, gate[:3])
    gain, numeric, limit = map(_value, gate[3:])
    if min(gain, numeric, limit, *source) < 0 or any(a > b for a, b in zip(low, high)):
        raise ValueError("invalid optical bounds")
    contrast = max(abs(x-s) for color in (low, high) for x, s in zip(color, source))
    if triangles is None:
        return Choice("fragment", "missing geometry")
    if isinstance(triangles, Envelope):
        largest, reason = _meshlet(triangles, layers)
        if largest is None:
            return Choice("fragment", reason)
    else:
        largest = None
        for triangle in triangles:
            error, reason = _triangle(triangle, layers, tighter)
            if error is None:
                return Choice("fragment", reason)
            largest = error if largest is None else max(error, largest)
    if largest is None:
        return Choice("fragment", "empty")
    display = gain * (contrast*largest + numeric)
    if display > limit:
        return Choice("fragment", "contrast", largest, display)
    return Choice("vertex", "bounded", largest, display)


def transmittance(point, layers):
    """Independent analytic integral, including rays crossing a clamped layer."""
    x, y, z = point
    low, high = min(0., y), max(0., y)
    density = 0.
    for sigma, beta, base in layers:
        if beta == 0 or high <= base:
            density += sigma
        elif y == 0:
            density += sigma * exp(beta*base)
        else:
            start = max(low, base)
            width = high - start
            t = beta*width
            avg = -expm1(-t)/t if t else 1.
            density += sigma * ((start-low) + width*exp(-beta*(start-base))*avg)/abs(y)
    return exp(-hypot(x, y, z)*density)


def composite(rgba, source, trans):
    """Apply the shared transmittance once, preserving the receiver's alpha."""
    r, g, b, alpha = rgba
    return tuple(trans*x + (1-trans)*s for x, s in zip((r, g, b), source)) + (alpha,)
