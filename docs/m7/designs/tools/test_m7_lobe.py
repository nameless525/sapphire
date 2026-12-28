"""Off-line checks of opt-in isotropic lobes. No renderer, native build or adapter."""
import math
from pathlib import Path
import sys
import unittest

if __package__:
    from .lighting import lobe
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from lighting import lobe


def projected_t(model, v, n=2048):
    """Integrate positive projected area directly, using a Simpson rule in radius."""
    values = [0.]*5
    vx = math.sqrt(1.-v*v)
    for i in range(n+1):
        theta = math.pi*i/(2*n)
        s = vx*model.a*math.tan(theta)
        # Azimuthal mean of max(v + s cos(phi), 0).
        mean = v if s <= v else (v*math.acos(-v/s) + math.sqrt(s*s-v*v))/math.pi
        w = 1 if i in (0, n) else 4 if i%2 else 2
        base = w*math.sin(2*theta)*mean
        for j, ratio in enumerate(model.multipliers(math.sin(theta)**2)):
            values[j] += base*ratio
    return [x*math.pi/(3*n) - v for x in values]


def visible(model, v, bits=14):
    """Reweight ordinary GGX visible normals from spherical-cap samples."""
    n = 1 << bits
    vx = math.sqrt(1.-v*v)
    tv = model.projection(v)
    sx, sz = model.a*vx/tv[0], v/tv[0]
    e, b = [0.]*5, [0.]*5
    for i in range(n):
        phi = math.tau * int(format(i, f"0{bits}b")[::-1], 2) / n
        z = (1.+sz)*(i+.5)/n - sz
        radius = math.sqrt(1.-z*z)
        x, y, z = sx + radius*math.cos(phi), radius*math.sin(phi), z+sz
        quantile = (x*x+y*y)/(x*x+y*y+z*z)
        x, y = model.a*x, model.a*y
        norm = math.hypot(x, y, z)
        vh = (vx*x + v*z)/norm
        l = 2.*vh*z/norm - v
        if l > 0.:
            tl = model.projection(l)
            for j, ratio in enumerate(model.multipliers(quantile)):
                w = ratio*l*(v+tv[0])/(l*tv[j]+v*tl[j])
                e[j] += w
                b[j] += w*(1.-vh)**5
    return [(x/n, y/n) for x, y in zip(e, b)]


class BoundedLobes(unittest.TestCase):
    def test_profiles_are_monotone_and_capped_on_domain(self):
        for r in (.045, .046, .047875, math.nextafter(lobe.CUTOFF, 0.), lobe.CUTOFF, .5, 1.):
            model = lobe.Lobes(r)
            peak = 1./(math.pi*model.a2)
            previous = [math.inf]*5
            for k in range(1025):
                y = k/1024.
                d = peak*(1.-(1.-model.a2)*y)**2
                for j, ratio in enumerate(model.multipliers(y)):
                    self.assertGreater(ratio, 0.)
                    self.assertLessEqual(d*ratio, previous[j]+1e-9)
                    if j and k == 0:
                        self.assertAlmostEqual(d*ratio, min(peak, lobe.CAP), delta=2e-10)
                    previous[j] = d*ratio
        with self.assertRaises(ValueError):
            lobe.Lobes(.044)

    def test_projected_area_and_wrong_mask_control(self):
        for r in (.045, .046, .047875):
            model = lobe.Lobes(r)
            for v in (0., .00025, .001, .002, .02, .5, 1.):
                numerical = projected_t(model, v)
                exact = model.projection(v)
                for j in (0, 2, 3, 4):
                    self.assertAlmostEqual(numerical[j]/exact[j], 1., delta=2e-6)
        model = lobe.Lobes(.045)
        # Unchanged GGX masking would miss the cubic area by over half a percent.
        self.assertGreater(abs(projected_t(model, .002)[3]/model.projection(.002)[0]-1.), .005)
        hard_loss = (1.-math.sqrt(1.-model.delta))**2 / (1.-model.a2)
        self.assertAlmostEqual(.5*(1.-projected_t(model, 1.)[1]), hard_loss, delta=2e-7)
        self.assertGreater(hard_loss, .0145)

    def test_spherical_cap_crosscheck(self):
        for r, v in ((.045, 0.), (.045, .001), (.045, 1.), (.046, .002), (.047875, .0005)):
            model = lobe.Lobes(r)
            for quad, cap in zip(model.split(v), visible(model, v)):
                for x, y in zip(quad, cap):
                    self.assertAlmostEqual(x, y, delta=2e-4)

    def test_peak_recovery_and_counterexamples(self):
        model = lobe.Lobes(.045)
        ggx, hard, quad, cubic, narrow = model.split(1.)
        self.assertGreater(ggx[0]-hard[0], .0145)
        self.assertLess(abs(cubic[0]-ggx[0]), 2e-7)
        self.assertEqual(cubic, narrow)
        self.assertGreater(model.multipliers(.45)[3], 1.066)
        # Pre-clipping and then redistributing would cap the center twice.
        self.assertLess(lobe.CAP*model.multipliers(0.)[3], 47000.)
        ggx, hard, quad, cubic, narrow = lobe.Lobes(.047875).split(.001)
        self.assertGreater(abs(cubic[0]-ggx[0]), 10*abs(hard[0]-ggx[0]))
        self.assertLess(abs(narrow[0]-ggx[0]), .2*abs(hard[0]-ggx[0]))

    def test_inactive_branch_and_exact_rough_limit(self):
        for r in (lobe.CUTOFF, .05, .25, 1.):
            model = lobe.Lobes(r)
            self.assertEqual(model.delta, 0.)
            self.assertEqual(len(set(model.split(.0625))), 1)
        for v in (.0625, .25, 1.):
            e = lobe.Lobes(1.).split(v)[0][0]
            self.assertAlmostEqual(e, 1.-v*math.log1p(1./v), delta=1e-8)


if __name__ == "__main__":
    unittest.main()
