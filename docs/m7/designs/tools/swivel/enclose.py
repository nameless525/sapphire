"""Independent ideal-motion checks on two frozen controls.

Integer endpoints bound real arithmetic. Intervals are closed. The test
uses world-space moments and minimizes squared separation along a link. It
does not call or approximate the Rust mask predicates.
"""
from math import isqrt

SCALE = 10**18


class I:
    __slots__ = ("lo", "hi")

    def __init__(self, lo, hi):
        self.lo, self.hi = lo, hi

    def __add__(self, other):
        other = exact(other)
        return I(self.lo + other.lo, self.hi + other.hi)

    __radd__ = __add__

    def __neg__(self):
        return I(-self.hi, -self.lo)

    def __sub__(self, other):
        return self + (-other)

    def __rsub__(self, other):
        return (-self) + other

    def __mul__(self, other):
        other = exact(other)
        x = (self.lo * other.lo, self.lo * other.hi, self.hi * other.lo, self.hi * other.hi)
        return I(min(x)//SCALE, -(-max(x)//SCALE))

    __rmul__ = __mul__

    def __truediv__(self, positive):
        d = exact(positive)
        assert d.lo > 0
        return self * I(SCALE**2//d.hi, -(-SCALE**2//d.lo))

    def sqrt(self):
        assert self.lo >= 0
        return I(isqrt(self.lo*SCALE), isqrt(self.hi*SCALE)+1)


def ratio(p, q):
    assert q > 0
    return I(p*SCALE//q, -(-p*SCALE//q))


def exact(x):
    return x if isinstance(x, I) else ratio(*x.as_integer_ratio())


DEG = I(3141592653589793238, 3141592653589793239) / 180


def polar(x):
    # Degree 14 and 15. On this chart 0.6**16 / 16! < 1e-16.
    assert max(-x.lo, x.hi)*5 <= 3*SCALE
    c = a = exact(1)
    s = b = x
    for k in range(2, 15, 2):
        a = -a*x*x / (k*(k-1))
        b = -b*x*x / (k*(k+1))
        c, s = c+a, s+b
    guard = I(-100, 100)
    return c+guard, s+guard


def vec(a):
    return tuple(map(exact, a))


def add(a, b):
    return tuple(x+y for x, y in zip(a, b))


def sub(a, b):
    return tuple(x-y for x, y in zip(a, b))


def scale(a, f):
    return tuple(x*f for x in a)


def dot(a, b):
    return sum(x*y for x, y in zip(a, b))


def cross(a, b):
    x, y, z = a
    u, v, w = b
    return y*w-z*v, z*u-x*w, x*v-y*u


def unit(a):
    return scale(a, exact(1)/dot(a, a).sqrt())


def near(a, b):
    # 1 pm agreement at authored knots. Decimal floats from Rust first
    # round-trip to their exact binary64 values.
    return all(max(d.hi, -d.lo) <= SCALE//10**12 for d in sub(a, vec(b)))


class Arm:
    def __init__(self, shoulder, wrist, hint, midpoint):
        self.s, self.w = shoulder, wrist
        ray = sub(wrist, shoulder)
        d = dot(ray, ray).sqrt()
        self.n = unit(ray)
        self.x = unit(sub(hint, scale(self.n, dot(hint, self.n))))
        self.y = cross(self.n, self.x)
        a, b = ratio(32, 100), ratio(27, 100)
        self.h = (d*d+a*a-b*b)/(2*d)
        self.r = (a*a-self.h*self.h).sqrt()
        self.center = add(shoulder, scale(self.n, self.h))
        self.radii = (43, 43, 38) if midpoint else (60, 41, 32)
        self.masses = (ratio(17, 10), ratio(12, 10) if midpoint else ratio(5, 4))
        offset = exact(0) if midpoint else ratio(1, 12).sqrt()
        self.points = (ratio(1, 2)-offset, ratio(1, 2)+offset)

    def moment(self, e, acc, origin, g, force, couple, elbow):
        # Integrate each rod at two Gauss points (degree 2 integrands).
        # For an inn point mass both points coincide at the midpoint.
        total = add(cross(sub(self.w, origin), force), couple)
        for index, (a, m) in enumerate(zip((self.s, self.w), self.masses)):
            if elbow and index == 0:
                continue
            for t in self.points:
                lever = sub(add(a, scale(sub(e, a), t)), origin)
                load = scale(sub(g, scale(acc, t)), m/2)
                total = add(total, cross(lever, load))
        return dot(total, total)

    def motion(self, angle, k, j, u):
        # Integral of the cubic velocity. The exact speed is continuous
        # and acceleration is zero on both sides of each knot.
        x = (angle + 2*k*u + (j-k)*u*u*u*(2-u))*DEG
        speed = (k + (j-k)*u*u*(3-2*u))*120*DEG
        alpha = 43200*(j-k)*u*(1-u)*DEG
        c, s = polar(x)
        p = add(scale(self.x, c), scale(self.y, s))
        q = cross(self.n, p)
        acc = scale(sub(scale(q, alpha), scale(p, speed*speed)), self.r)
        return add(self.center, scale(p, self.r)), acc

    def clearance(self, e, ball, extra_mm):
        # Lower bound the whole quadratic in link parameter t in [0,1].
        # Its coefficients use only fixed-point directed bounds. There is
        # no time-chord assumption here, ball and elbow are intervals.
        for i, a in enumerate((self.s, self.w)):
            r0 = ratio(self.radii[2*i] + 17 + extra_mm, 1000)
            dr = ratio(self.radii[1] - self.radii[2*i], 1000)
            ray, arm = sub(ball, a), sub(e, a)
            b = (dot(ray, ray)-r0*r0).lo
            h = (dot(ray, arm)+r0*dr).hi
            c = (dot(arm, arm)-dr*dr).lo
            assert c > 0 and b > 0
            if h >= c:
                assert b-2*h+c > 0
            elif h > 0:
                assert b*c > h*h


def speeds(angles):
    k = [0]
    for a, b in zip(angles, angles[1:]):
        j = b-a-k[-1]
        assert abs(j) <= 2 and abs(j-k[-1]) <= 1 and 0 <= b <= 31
        k.append(j)
    assert angles[0] == angles[-1] == k[-1] == 0
    assert sum(i != j for i, j in zip(k, k[1:])) == 4
    return k


def certified(arm, angles, loads, balls, gravity, couple, extra_mm, inn=False, parts=32):
    k = speeds(angles)
    upper = [0, 0]
    for t, a in enumerate(angles[:-1]):
        for i in range(parts):
            u = I(ratio(i, parts).lo, ratio(i+1, parts).hi)
            e, acc = arm.motion(a, k[t], k[t+1], u)
            ball = add(balls[t], scale(sub(balls[t+1], balls[t]), u))
            force = add(loads[t], scale(sub(loads[t+1], loads[t]), u))
            arm.clearance(e, ball, extra_mm)
            if inn:
                # All sphere centers and all tapered sections stay above
                # the counter with a further 25 mm of clearance.
                # The sight check uses 2Y-X in millimetres. Bound the moving
                # ideal centers as well as the fixed ends over the WHOLE edge.
                for center in (arm.s, e, arm.w, ball):
                    assert (2*center[1] - center[0]).hi < ratio(2260, 1000).lo
                assert ball[1].lo > ratio(1020+17+25, 1000).hi
                for p, radius in zip((arm.s, e, arm.w), arm.radii):
                    assert p[1].lo > ratio(1020+radius+25, 1000).hi
            for j, origin in enumerate((arm.s, e)):
                torque = arm.moment(e, acc, origin, gravity, force, couple, j)
                upper[j] = max(upper[j], torque.hi)
    # Outward-rounded milli-N m.
    return [(isqrt(x*SCALE)+1 + SCALE//1000-1)//(SCALE//1000) for x in upper]


def greedy_trap(arm, balls):
    # Neutral clears the entire continuous sweep through tick 108.
    # On each chord Chord(t), distance to every fixed point X on either
    # link is decreasing if (C1-X)·(C0-C1) >= 0 at both link endpoints.
    e = arm.motion(0, 0, 0, exact(0))[0]
    for old, current in zip(balls[:6], balls[1:7]):
        assert all(dot(sub(current, x), sub(old, current)).lo >= 0 for x in (arm.s, e, arm.w))
        arm.clearance(e, current, 0)
    # Now grant the greedy arm *any* signed continuous swivel within its
    # acceleration cap. From rest, 10800/(2*60²) = 1.5 degrees is the
    # greatest possible displacement in the remaining 1/60 s.
    t = ratio(9, 10)
    witness = add(arm.w, scale(sub(e, arm.w), t))
    diff = sub(balls[7], witness)
    reach = dot(diff, diff).sqrt() + arm.r*t*ratio(3, 2)*DEG
    radii = (55+5*t)/1000
    assert reach.hi + SCALE//1000 < radii.lo


def inn_check(trace):
    s, e, w, hand, cup = (vec(trace[k]) for k in ("shoulder", "neutral", "wrist", "hand", "cup"))
    arm = Arm(s, w, sub(e, s), True)
    g = vec((0, ratio(-981, 100), 0))
    hand_load, grip = scale(g, ratio(45, 100)), scale(g, ratio(2*304, 729))
    couple = add(cross(sub(hand, w), hand_load), cross(sub(cup, w), grip))
    knots = trace["knots"]
    angles = [row["angle_deg"] for row in knots]
    k = speeds(angles)
    for i, row in enumerate(knots):
        assert row["speed_dps"] == 120*k[i]
        point, _ = arm.motion(angles[i], k[i], k[i], exact(0))
        assert near(point, row["elbow"])
        # Synthetic tip authored at three quarters of the forearm.
        center = add(w, scale(sub(e, w), ratio(3, 4)))
        center = add(center, scale(arm.x, ratio(13*abs(2*i-23), 2000)))
        center = sub(center, scale(arm.y, ratio(35, 1000)))
        assert near(center, row["ball"])
    balls = [vec(row["ball"]) for row in knots]
    greedy_trap(arm, balls)
    return certified(arm, angles, [add(hand_load, grip)]*24, balls, g, couple, 5, inn=True)


def pulse_check(paths):
    zero = vec((0, 0, 0))
    arm = Arm(zero, vec((0, 0, ratio(495, 1000))), vec((1, 0, 0)), False)
    g = vec((ratio(-981, 100), 0, 0))
    nominal, active = paths
    assert active[0][:11] == active[1][:11] and active[0][11] != active[1][11]
    maxima = []
    for cancel in (0, 1):
        balls, loads = [], []
        for i in range(37):
            u = max(0, i-10) if cancel else 0
            x = 8+u if u else abs(18-i)
            balls.append(vec((ratio(12+x, 100), ratio(-18, 1000), ratio(332, 1000))))
            pulse = min(2, max(0, 6-abs(2*i-11)))
            loads.append(vec((ratio((60+15*pulse)*max(0, 6-u), 12), 0, 0)))
        # Same real 45 N pulse on the nominal 30 N strategy. Every knot
        # is under cap. A single interior moment proves failure.
        angles = nominal[cancel]
        k = speeds(angles)
        for i in range(37):
            e, acc = arm.motion(angles[i], k[i], k[i], exact(0))
            assert arm.moment(e, acc, arm.s, g, loads[i], zero, False).hi < 16**2*SCALE
        e, acc = arm.motion(angles[5], k[5], k[6], ratio(1, 2))
        assert arm.moment(e, acc, arm.s, g, loads[5], zero, False).lo > ratio(1962**2, 100**2).hi
        maxima.append(certified(arm, active[cancel], loads, balls, g, zero, 2))
    return maxima
