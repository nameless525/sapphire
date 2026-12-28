//! The producer works in rebased metres. Only the verifier can accept a witness.
use std::ops::{Add, Div, Mul, Neg, Sub};

#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct V(pub f64, pub f64, pub f64);

pub const X: V = V(1., 0., 0.);
pub const Y: V = V(0., 1., 0.);
pub const Z: V = V(0., 0., 1.);
pub const ZERO: V = V(0., 0., 0.);

// Baseline x86-64 can lower f64::round_ties_even to the host rint symbol.
// Strip the integral part explicitly. Beyond 2^52 all finite inputs are
// integral already. Producers validate SI domains before narrowing.
#[inline]
pub(crate) fn nearest(x: f64) -> i64 {
    let whole = x as i64;
    let fraction = x - whole as f64;
    if fraction.abs() > 0.5 || (fraction.abs() == 0.5 && whole & 1 != 0) {
        whole.saturating_add(if fraction > 0. { 1 } else { -1 })
    } else {
        whole
    }
}
impl V {
    pub fn array(self) -> [f64; 3] {
        [self.0, self.1, self.2]
    }
    pub fn dot(self, b: Self) -> f64 {
        self.0 * b.0 + self.1 * b.1 + self.2 * b.2
    }
    pub fn cross(self, b: Self) -> Self {
        V(self.1 * b.2 - self.2 * b.1, self.2 * b.0 - self.0 * b.2, self.0 * b.1 - self.1 * b.0)
    }
    pub fn norm2(self) -> f64 {
        self.dot(self)
    }
    pub fn norm(self) -> f64 {
        self.norm2().sqrt()
    }
    pub fn unit(self) -> Self {
        self / self.norm()
    }
    pub fn largest(self) -> f64 {
        self.0.abs().max(self.1.abs()).max(self.2.abs())
    }
    pub fn bounded(self, bound: f64) -> bool {
        self.array().iter().all(|x| x.abs() <= bound)
    }
    pub fn quantize(self, scale: f64) -> [i32; 3] {
        self.array().map(|x| nearest(x * scale).clamp(i32::MIN as i64, i32::MAX as i64) as i32)
    }
}

impl<T: Into<f64> + Copy> From<[T; 3]> for V {
    fn from([a, b, c]: [T; 3]) -> V {
        V(a.into(), b.into(), c.into())
    }
}
impl Add for V {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        V(self.0 + b.0, self.1 + b.1, self.2 + b.2)
    }
}
impl Sub for V {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        V(self.0 - b.0, self.1 - b.1, self.2 - b.2)
    }
}
impl Neg for V {
    type Output = Self;
    fn neg(self) -> Self {
        V(-self.0, -self.1, -self.2)
    }
}
impl Mul<f64> for V {
    type Output = Self;
    fn mul(self, b: f64) -> Self {
        V(self.0 * b, self.1 * b, self.2 * b)
    }
}
impl Div<f64> for V {
    type Output = Self;
    fn div(self, b: f64) -> Self {
        V(self.0 / b, self.1 / b, self.2 / b)
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Wrench {
    pub f: V,
    pub m: V,
}
impl Wrench {
    pub fn at(&mut self, arm: V, force: V) {
        self.f = self.f + force;
        self.m = self.m + arm.cross(force);
    }
    pub fn max_component(self) -> f64 {
        self.f.largest().max(self.m.largest())
    }
}
