//! Vectors, turns and what pushes and moves a rigid part, over any [`Real`].
//!
//! `glam`'s are `f32` alone. These are plain scalars in one order, so they give the same bits on every machine.

use std::ops::{Add, Neg, Sub};

use sapphire_math::{Quat, Vec3};

use crate::real::Real;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Vector<R>(pub [R; 3]);

impl<R: Real> Vector<R> {
    pub fn of(v: Vec3) -> Self {
        Self(v.to_array().map(R::of))
    }

    pub fn get(self) -> Vec3 {
        Vec3::from_array(self.0.map(R::get))
    }

    /// The same in another number.
    pub fn to<S: Real>(self) -> Vector<S> {
        Vector(self.0.map(|part| S::of(part.get())))
    }

    /// The unit vector along axis `k`.
    pub fn unit(k: usize) -> Self {
        let mut v = Self::default();
        v.0[k] = R::ONE;
        v
    }

    pub fn dot(self, other: Self) -> R {
        let ([a, b, c], [x, y, z]) = (self.0, other.0);
        a * x + b * y + c * z
    }

    pub fn cross(self, other: Self) -> Self {
        let ([a, b, c], [x, y, z]) = (self.0, other.0);
        Self([b * z - c * y, c * x - a * z, a * y - b * x])
    }

    pub fn times(self, by: R) -> Self {
        Self(self.0.map(|part| part * by))
    }

    pub fn squared(self) -> R {
        self.dot(self)
    }

    pub fn length(self) -> R {
        self.squared().sqrt()
    }
}

impl<R: Real> Add for Vector<R> {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        let ([a, b, c], [x, y, z]) = (self.0, other.0);
        Self([a + x, b + y, c + z])
    }
}

impl<R: Real> Sub for Vector<R> {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        let ([a, b, c], [x, y, z]) = (self.0, other.0);
        Self([a - x, b - y, c - z])
    }
}

impl<R: Real> Neg for Vector<R> {
    type Output = Self;

    fn neg(self) -> Self {
        Self(self.0.map(|part| -part))
    }
}

/// A unit quaternion.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rotation<R> {
    pub v: Vector<R>,
    pub w: R,
}

impl<R: Real> Default for Rotation<R> {
    fn default() -> Self {
        Self { v: Vector::default(), w: R::ONE }
    }
}

impl<R: Real> Rotation<R> {
    /// `q` at unit length.
    pub fn of(q: Quat) -> Self {
        let [x, y, z, w] = q.to_array().map(R::of);
        Self { v: Vector([x, y, z]), w }.normalized()
    }

    pub fn get(self) -> Quat {
        let [x, y, z] = self.v.0.map(R::get);
        Quat::from_xyzw(x, y, z, self.w.get())
    }

    /// `self` after `other`.
    pub fn after(self, other: Self) -> Self {
        Self {
            v: other.v.times(self.w) + self.v.times(other.w) + self.v.cross(other.v),
            w: self.w * other.w - self.v.dot(other.v),
        }
    }

    pub fn inverse(self) -> Self {
        Self { v: -self.v, w: self.w }
    }

    pub fn normalized(self) -> Self {
        let by = R::ONE / (self.v.squared() + self.w * self.w).sqrt();
        Self { v: self.v.times(by), w: self.w * by }
    }

    pub fn turn(self, v: Vector<R>) -> Vector<R> {
        let twice = self.v.cross(v);
        let twice = twice + twice;
        v + twice.times(self.w) + self.v.cross(twice)
    }

    /// The small turn `about`, whose length is its angle in radians to the second order: Cayley's map, which needs no
    /// sine and never gives a turn that isn't one.
    pub fn small(about: Vector<R>) -> Self {
        Self { v: about.times(R::of(0.5)), w: R::ONE }
    }

    /// Twice the sine of half its angle, along its axis, the short way round.
    pub fn twice_the_half_sine(self) -> Vector<R> {
        self.v.times(R::of(if self.w < R::ZERO { -2.0 } else { 2.0 }))
    }

    pub fn axes(self) -> Axes<R> {
        let ([x, y, z], w) = (self.v.0, self.w);
        let (x2, y2, z2) = (x + x, y + y, z + z);
        let (xx, yy, zz) = (x * x2, y * y2, z * z2);
        let (xy, xz, yz) = (x * y2, x * z2, y * z2);
        let (wx, wy, wz) = (w * x2, w * y2, w * z2);
        Axes([
            Vector([R::ONE - (yy + zz), xy + wz, xz - wy]),
            Vector([xy - wz, R::ONE - (xx + zz), yz + wx]),
            Vector([xz + wy, yz - wx, R::ONE - (xx + yy)]),
        ])
    }
}

/// A frame's own three axes, told in another's.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Axes<R>(pub [Vector<R>; 3]);

impl<R: Real> Axes<R> {
    /// `v` of this frame, in the other.
    pub fn out(&self, v: Vector<R>) -> Vector<R> {
        let [x, y, z] = v.0;
        self.0[0].times(x) + self.0[1].times(y) + self.0[2].times(z)
    }

    /// `v` of the other frame, in this one.
    pub fn own(&self, v: Vector<R>) -> Vector<R> {
        Vector(self.0.map(|axis| axis.dot(v)))
    }

    /// The axes of a frame that has `other` in this one.
    pub fn then(&self, other: &Self) -> Self {
        Self(other.0.map(|axis| self.out(axis)))
    }
}

/// A force and the torque it has about the member's pelvis.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Wrench<R> {
    pub force: Vector<R>,
    pub torque: Vector<R>,
}

impl<R: Real> Wrench<R> {
    pub fn plus(self, by: R, other: &Self) -> Self {
        Self { force: self.force + other.force.times(by), torque: self.torque + other.torque.times(by) }
    }

    pub fn dot(&self, motion: &Motion<R>) -> R {
        self.force.dot(motion.moves) + self.torque.dot(motion.turns)
    }
}

/// How a rigid part moves: the way of the point of it that is at the member's pelvis, and its small turn.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Motion<R> {
    pub moves: Vector<R>,
    pub turns: Vector<R>,
}

impl<R: Real> Motion<R> {
    /// The small turn `turns` about a point that is `from` the pelvis.
    pub fn about(from: Vector<R>, turns: Vector<R>) -> Self {
        Self { moves: from.cross(turns), turns }
    }

    /// The way of the point that is `from` the pelvis.
    pub fn at(&self, from: Vector<R>) -> Vector<R> {
        self.moves + self.turns.cross(from)
    }

    pub fn plus(self, by: R, other: &Self) -> Self {
        Self { moves: self.moves + other.moves.times(by), turns: self.turns + other.turns.times(by) }
    }
}
