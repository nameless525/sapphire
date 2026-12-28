//! Clear upper-hemisphere diffuse sky projection. Display only.
//! The horizontal sun vector is a unit world XZ direction. At the
//! zenith the answer is rotation invariant. Use [1,0] there.
use super::r8::{det_exp_f32, det_sqrt_f64};
use std::array::from_fn;
use std::f64::consts::PI;
include!("nodes.rs");
pub type RGB = [f64; 3];
pub type Moments = [RGB; 3];
pub type Packed = [f32; 28];
const R: RGB = [5.802e-6, 13.558e-6, 33.1e-6];
const M: f64 = 3.996e-6;
const O: RGB = [0.650e-6, 1.881e-6, 0.085e-6];
#[inline]
fn exp(x: f64) -> f64 {
    det_exp_f32(x as f32) as f64
}
#[inline]
fn mean(x: f64) -> f64 {
    if x < 0.03125 {
        1. - x * (0.5 - x / 6.)
    } else {
        (1. - exp(-x)) / x
    }
}
#[inline]
fn ozone(h: f64, d: f64) -> f64 {
    if h + d <= 10000. || h >= 40000. {
        return 0.;
    }
    let inv = 1. / d.max(1e-9);
    let ramp = |q: f64| q.max(0.) + 0.5 * d * ((q + d) * inv).clamp(0., 1.).powi(2);
    ((ramp(h - 10000.) - 2. * ramp(h - 25000.) + ramp(h - 40000.)) / 15000.).clamp(0., 1.)
}
#[derive(Clone, Copy)]
pub struct Sky {
    pub h: f64,
    pub s: f64,
    pub sx: f64,
    e: [f64; 2],
    m: [f64; 2],
}
impl Sky {
    pub fn accepts(h: f64, s: f64) -> bool {
        (0.0..=8000.).contains(&h) && (0.0..=1.).contains(&s)
    }
    pub fn new(h: f64, s: f64) -> Self {
        assert!(Self::accepts(h, s));
        Self {
            h,
            s,
            sx: det_sqrt_f64(1. - s * s),
            e: [8000., 1200.].map(|r| exp(-h / r)),
            m: [8000., 1200.].map(|r| mean(s * 28000. / r)),
        }
    }
    pub fn col(&self, v: f64) -> Moments {
        let mut ans = [[0.; 3]; 3];
        for &(u, w) in GL12 {
            let t = 45000. * u * u;
            let h = self.h + v * t;
            let d = t * v;
            let weight = 1260000. * u * w;
            let e = [8000., 1200.].map(|r| exp(-h / r));
            let av: [f64; 2] = from_fn(|i| {
                let x = d / [8000., 1200.][i];
                if x < 0.03125 {
                    self.e[i] * mean(x)
                } else {
                    (self.e[i] - e[i]) / x
                }
            });
            let oz0 = ozone(self.h, d);
            let oz1 = ozone(h, 28000. * self.s);
            for c in 0..3 {
                let tau = t * (R[c] * av[0] + M * 1.11 * av[1] + O[c] * oz0);
                let sun =
                    28000. * (R[c] * e[0] * self.m[0] + M * 1.11 * e[1] * self.m[1] + O[c] * oz1);
                let tt = weight * exp(-tau - sun);
                ans[0][c] += tt * e[0] * R[c] * (3. / (16. * PI));
                ans[1][c] += tt * e[1] * (M * 3. * 0.36 / (8. * PI * 2.64 * 0.008));
                ans[2][c] += weight * exp(-tau) * e[0] * R[c] * 0.08;
            }
        }
        ans
    }
}
// 5 Fourier coefficients of (D-F*cos phi)^(-3/2), with D>|F|.
fn f5(a: f64, b: f64) -> [f64; 5] {
    let d = 1. + 40. * (1. - a);
    let f = 40. * b;
    let h = 0.5 * (d + det_sqrt_f64((d - f) * (d + f)));
    let t = f / (2. * h);
    debug_assert!(t <= 0.8000001);
    let x = t * t;
    let mut p = FOURIER[15];
    for j in (0..15).rev() {
        for k in 0..5 {
            p[k] = p[k] * x + FOURIER[j][k];
        }
    }
    let mut scale = 1. / (h * det_sqrt_f64(h) * (1. - x) * (1. - x));
    for q in &mut p {
        *q *= scale;
        scale *= t;
    }
    p
}
// Return mean RGB times 1, cos phi, cos 2phi around the ring.
pub fn spectral(a: f64, b: f64, [r, m, c]: Moments) -> Moments {
    let f = f5(a, b);
    let p = [1. + a * a + 0.5 * b * b, a * b, 0.25 * b * b];
    from_fn(|j| {
        let g = p[0] * f[j]
            + p[1] * (f[j.abs_diff(1)] + f[j + 1])
            + p[2] * (f[j.abs_diff(2)] + f[j + 2]);
        from_fn(|k| p[j] * r[k] + g * m[k] + if j == 0 { c[k] } else { 0. })
    })
}
#[derive(Clone, Copy)]
pub enum Basis {
    World,
    Sun,
    Extended,
    Rebased,
    Monomial,
}
/// In-plane directions for the extension use x along the horizontal sun.
/// All formats are nine floats per channel, channel-major, then one pad.
pub fn project<F>(sky: Sky, mode: Basis, axis: [f64; 2], f: F) -> Packed
where
    F: Fn(f64, f64, Moments) -> Moments,
{
    assert!((axis[0] * axis[0] + axis[1] * axis[1] - 1.).abs() < 1e-6);
    let extra = !matches!(mode, Basis::World | Basis::Sun);
    let mut z = [[0.; 9]; 3];
    for &(v, w) in GL24 {
        let rho = det_sqrt_f64(1. - v * v);
        let [e, x, q] = f(v * sky.s, rho * sky.sx, sky.col(v));
        let wt = w * 2. * PI;
        let a = v * v;
        for k in 0..3 {
            let add = [
                e[k],
                rho * x[k],
                v * e[k],
                0.5 * rho * rho * (e[k] + q[k]),
                a * e[k],
                rho * v * x[k],
            ];
            for i in 0..6 {
                z[k][i] += wt * add[i];
            }
            if extra {
                z[k][6] += wt * e[k] * (3. + a * (-30. + 35. * a)) / 8.;
                z[k][7] += wt * x[k] * rho * v * (7. * a - 3.);
                z[k][8] += wt * q[k] * (1. - a) * (7. * a - 1.);
            }
        }
    }
    let [u, v] = axis;
    let mut packed = [0.; 28];
    for k in 0..3 {
        let [j, bx, by, xx, yy, xy, l0, l1, l2] = z[k];
        let zz = j - xx - yy;
        let s = 15. / 32.;
        let a = -3. / 32.;
        let w = if matches!(mode, Basis::World) {
            let wx = u * u * xx + v * v * zz;
            let wz = v * v * xx + u * u * zz;
            [
                3. / 32. * j + s * wz,
                bx * u * 0.5,
                by * 0.5,
                bx * v * 0.5,
                s * (wx - wz),
                s * (yy - wz),
                2. * s * xy * u,
                2. * s * (xx - zz) * u * v,
                2. * s * xy * v,
            ]
        } else {
            [
                3. / 32. * j + s * zz,
                bx * 0.5,
                by * 0.5,
                s * (xx - zz),
                s * (yy - zz),
                2. * s * xy,
                a * l0,
                a * 5. / 8. * l1,
                a * 5. / 16. * l2,
            ]
        };
        // Fold degree four into plain products, then optionally shift to
        // products vanishing at y=-1 and isolate downward value and slope.
        let w = if matches!(mode, Basis::Rebased | Basis::Monomial) {
            [
                w[0] + 0.375 * w[6] + w[8],
                w[1],
                w[2],
                w[3] - 2. * w[8],
                w[4] - 3.75 * w[6] - 8. * w[8],
                w[5] - 3. * w[7],
                4.375 * w[6] + 7. * w[8],
                7. * w[7],
                14. * w[8],
            ]
        } else {
            w
        };
        let w = if matches!(mode, Basis::Rebased) {
            [
                w[0] - w[2] + w[4] + w[6],
                w[1] - w[5] - w[7],
                w[2],
                w[3] + w[8],
                w[4] + w[6],
                w[5] + w[7],
                w[6],
                w[7],
                w[8],
            ]
        } else {
            w
        };
        for i in 0..9 {
            packed[9 * k + i] = w[i] as f32;
        }
    }
    packed
}
