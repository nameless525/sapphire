"""Opt-in, binary64, isotropic R11 research only. No renderer imports this module."""
from functools import lru_cache
from math import acos, asin, atan, atan2, cos, fsum, pi, sin, sqrt, tan

NAMES = ("GGX", "clip", "quadratic", "cubic", "narrow")
CAP = 60000.
FLOOR = .045
CUTOFF = (pi*CAP)**(-.25)
DELTA_MAX = 1. - pi*CAP*FLOOR**4


def cubic(y):
    return -1. + y*(6.75 + y*(-10.875 + 5.*y))


class Lobes:
    """Evaluate all five options for one squared-perceptual roughness."""

    def __init__(self, r):
        if not FLOOR <= r <= 1.:
            raise ValueError("roughness outside proof domain")
        self.a = r*r
        self.a2 = r**4
        self.delta = 0. if r >= CUTOFF else max(0., 1. - pi*CAP*self.a2)
        self.beta = self.delta / DELTA_MAX

    def multipliers(self, y):
        """Ratio to unrestricted GGX at projected-area quantile y."""
        d = self.delta
        if d == 0.:
            return (1.,)*5
        clip = min(1., (1.-d)/(1. - (1. - self.a2)*y)**2)
        quad = -1. + y*(14./3. - 4.*y)
        # At beta -> 0 this form avoids subtracting nearly equal numbers.
        den = self.beta + (1.-self.beta)*y
        narrow = (self.beta/den)**2 * cubic(y/den)
        return 1., clip, 1.+d*quad, 1.+d*cubic(y), 1.+d*narrow

    def projection(self, v):
        """T = twice the projected area minus v. Clip keeps the old masking term."""
        vv = v*v
        t = sqrt(vv + self.a2*(1.-vv))
        if self.delta == 0.:
            return (t,)*5
        u = vv/(t*t)
        dt = self.delta*t*u*(1.-u)
        b = sqrt(vv + self.beta*self.a2*(1.-vv))
        w = vv/(b*b)
        narrow = self.delta*self.beta*b*w*(1.-w)*(9.-5.*w)/64.
        return t, t, t-dt/6., t-dt*(9.-5.*u)/64., t-narrow

    def split(self, v, order=24):
        """One-bounce (E, B) pairs via half-vector integration, including grazing."""
        if not 0. <= v <= 1.:
            raise ValueError("NoV outside proof domain")
        vx = sqrt(1.-v*v)
        tv = self.projection(v)
        a = self.a
        # p = a tan(theta). Split where the visible azimuth changes, p = 1,
        # the two distribution widths, and the hard-clipping kink.
        cuts = {0., atan2(v, a*(1.+vx)), pi/4, atan2(1., a), atan2(1.+vx, a*v)}
        if self.delta:
            y_clip = (1.-sqrt(1.-self.delta))/(1.-self.a2)
            cuts.update((asin(sqrt(y_clip)), atan(sqrt(self.beta))))
        cuts = sorted(cuts)
        rule = gauss(order)
        energy, bias = [0.]*5, [0.]*5
        for lo, hi in zip(cuts, cuts[1:]):
            for x, wx in rule:
                theta = lo + (hi-lo)*x
                p = a*tan(theta)
                h = 1./sqrt(1.+p*p)
                radial = wx*(hi-lo)*sin(2.*theta)
                factors = self.multipliers(sin(theta)**2)
                horizon = v*(p*p-1.)
                phi_max = pi if horizon <= -2.*vx*p else acos(min(1., horizon/(2.*vx*p)))
                for z, wz in rule:
                    q = v + vx*p*cos(phi_max*z)
                    l = 2.*q*h*h - v
                    if l <= 0.:
                        continue
                    tl = self.projection(l)
                    base = radial*wz*(phi_max/pi)*2.*q*l
                    fresnel = (1.-q*h)**5
                    for i in range(5):
                        w = base*factors[i] / (l*tv[i] + v*tl[i])
                        energy[i] += w
                        bias[i] += w*fresnel
        return tuple(zip(energy, bias))


@lru_cache(None)
def gauss(n):
    """Gauss–Legendre on [0,1] after the endpoint transform x -> x(2-x)."""
    nodes = []
    for i in range(n):
        z = cos(pi*(i+.75)/(n+.5))
        for _ in range(12):
            p, q = 1., z
            for k in range(2, n+1):
                p, q = q, ((2*k-1)*z*q - (k-1)*p)/k
            derivative = n*(p-z*q)/(1.-z*z)
            step = q/derivative
            if abs(step) < 5e-16:
                break
            z -= step
        else:
            raise ArithmeticError("Legendre root failed to converge")
        x = (1.+z)*.5
        nodes.append((x*(2.-x), 2.*(1.-x)/((1.-z*z)*derivative**2)))
    return tuple(nodes)


def sweep():
    views = sorted({10.**(-6.+i/32.) for i in range(193)} | {i*.008/64 for i in range(65)})
    grid = [(FLOOR+(CUTOFF-FLOOR)*j/10., v) for j in range(11) for v in views]
    rows = [Lobes(r).split(v) for r, v in grid]
    print(f"{len(grid)} pairs, comparing each candidate with unrestricted isotropic GGX")
    for i, name in enumerate(NAMES[1:], 1):
        errors, ratios = [], []
        for row in rows:
            e, b = row[0]
            de, db = row[i][0]-e, row[i][1]-b
            errors.extend((de-db, db))
            ratios.append(abs(de/e))
        rms = sqrt(fsum(x*x for x in errors)/len(errors))
        r, v = grid[ratios.index(max(ratios))]
        print(f"{name:<10} RMS_AB={rms:.9g} peak_AB={max(map(abs, errors)):.9g} "
              f"peak_relative_E={max(ratios):.9g} at r={r:.9g}, v={v:.9g}")
    print("max absolute E and B drift on every 53rd pair with order 48",
          max(abs(x-y) for (r, v), row in zip(grid[::53], rows[::53])
              for coarse, fine in zip(row, Lobes(r).split(v, 48)) for x, y in zip(coarse, fine)))
    for r, v in ((FLOOR, 1.), (FLOOR, .001), (.047875, .001)):
        row = Lobes(r).split(v, 48)
        print(f"r={r} v={v} E departures", dict(zip(NAMES, (e-row[0][0] for e, _ in row))))


if __name__ == "__main__":
    sweep()
