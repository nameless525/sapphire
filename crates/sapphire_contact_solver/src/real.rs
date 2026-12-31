//! The number a solve is written in.
//!
//! Everything between a problem and its answer is generic over [`Real`]. The engine runs it with `f32`, and a test runs
//! the same code with a number that counts what is done to it, which is how each case is held to its price.

use std::fmt::Debug;
use std::ops::{Add, Div, Mul, Neg, Sub};

use sapphire_math::det;

pub(crate) trait Real:
    Copy
    + Debug
    + Default
    + PartialOrd
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    const ZERO: Self;
    const ONE: Self;

    fn of(value: f32) -> Self;
    fn get(self) -> f32;
    fn sqrt(self) -> Self;
    fn atan2(self, x: Self) -> Self;
    fn sin_cos(self) -> (Self, Self);

    fn abs(self) -> Self {
        if self < Self::ZERO { -self } else { self }
    }

    fn max(self, other: Self) -> Self {
        if self > other { self } else { other }
    }

    fn min(self, other: Self) -> Self {
        if self < other { self } else { other }
    }
}

impl Real for f32 {
    const ZERO: Self = 0.0;
    const ONE: Self = 1.0;

    fn of(value: f32) -> Self {
        value
    }

    fn get(self) -> f32 {
        self
    }

    fn sqrt(self) -> Self {
        Self::sqrt(self)
    }

    fn atan2(self, x: Self) -> Self {
        det::atan2(self, x)
    }

    fn sin_cos(self) -> (Self, Self) {
        det::sin_cos(self)
    }
}
