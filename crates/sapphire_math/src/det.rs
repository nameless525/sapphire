//! Deterministic transcendental functions for simulation code (spec §5.4).
//!
//! # Determinism scope
//!
//! Replays must be bit-identical **within a target architecture**: every aarch64 build (macOS,
//! iOS, Android, Linux on ARM) reproduces every other aarch64 run, and every x86_64 build
//! (Windows, Linux, Steam Deck) every x86_64 run. Replay checksums are recorded per
//! architecture. Bit-identical results *across* architectures are a non-goal until lockstep
//! netcode needs them, except for what a bake writes (see "Guidance" below).
//!
//! Two things break cross-architecture equality today:
//! - **glam's SIMD types.** `Vec3A`, `Vec4`, `Quat`, `Mat4` and `Affine3A` use NEON on aarch64
//!   and SSE2 on x86_64, and the two backends sum horizontal products in a different order
//!   (`Quat::dot` is `(x + y) + (z + w)` on NEON and `(x + z) + (y + w)` on SSE2), and `normalize`
//!   multiplies by the length's reciprocal on NEON where SSE2 divides by the length. The last bit of
//!   a dot product, a normalization or a rotation then differs between architectures.
//! - **The platform C math library.** `f32::sin` and friends call glibc, Apple's libm, Bionic or
//!   the MSVC CRT, which round differently in the last bit or two, even on one architecture.
//!   One differing bit in a hit angle or a knockback curve diverges a replay within a few
//!   ticks.
//!
//! This module removes the second problem: it wraps the `libm` crate, a pure-Rust port of musl's
//! libm, which computes the same bits on every target and OS. Basic arithmetic and `sqrt` are
//! IEEE-exact, and Rust never fuses multiply-adds on its own, so scalar `f32` code built from
//! them and these functions is reproducible everywhere.
//!
//! glam's own trigonometry uses the platform functions: with its default `std` math,
//! `Quat::from_axis_angle`, `Quat::from_rotation_*`, `Quat::to_axis_angle`, `Quat::from_euler`,
//! `Vec3::slerp`, `Vec3::rotate_y`, `Vec2::from_angle` and the matrix constructors all call them.
//! Simulation code uses this module's replacements instead, which do the same jobs in scalar
//! arithmetic with `libm`. Turning on glam's `libm` or `scalar-math` feature instead was rejected:
//! Cargo unifies features across a build, so it would slow every glam call in the renderer, or
//! change its layouts and its goldens.
//!
//! # Guidance for simulation code
//!
//! - Use these functions, not `std`'s, for transcendental math in the fixed step (combat, AI,
//!   movement). Presentation code may use `std`.
//! - **The simulation's crates are held to it:** their `clippy.toml` bans `std`'s functions and
//!   glam's helpers that reach them, with this module named as the way out, and `cargo xtask
//!   check-layers` holds those crates to that list (`[simulation]` in `xtask/layers.toml`).
//! - **Anything that bakes into cooked data must match across architectures,** because one replay
//!   file holds one hash of the move data for all of them: a cook uses scalar [`Vec3`], `f32`, `Mat3`
//!   and `Affine3` (matrices of [`Vec3`]) with this module, never `Vec3A`, `Vec4`, `Affine3A` or `Quat`
//!   arithmetic: [`quat_mul`], [`quat_conjugate`], [`quat_rotate`], [`quat_normalize`] and
//!   [`quat_is_normalized`] stand in for `Quat`'s, which only carries values there, and
//!   [`quat_from_mat3`] for `Quat::from_mat3` and the `normalize` after it, which a bake turning
//!   frames into rotations would otherwise reach. The simulation's `clippy.toml` bans the named methods
//!   that differ, and tests pin the test content's hash (M2 G2) and tables baked from clips (M2 N1,
//!   `sapphire_pipeline`'s `moves`). They can't ban `Quat`'s operators, so `quat * vec` in a bake is
//!   still caught only by those tests.
//! - Simulation state that will one day need to match across architectures (anything lockstep
//!   netcode would exchange) should do the same. This is advice for now, not enforced. Everything
//!   here works on scalars inside, so it agrees across architectures itself, and its [`Quat`]
//!   results are plain values whatever the backend.

use std::f32::consts::{PI, TAU};

use glam::{Affine3, Affine3A, Mat3, Mat3A, Mat4, Quat, Vec2, Vec3};

/// Sine of `x` radians.
#[inline]
#[must_use]
pub fn sin(x: f32) -> f32 {
    libm::sinf(x)
}

/// Cosine of `x` radians.
#[inline]
#[must_use]
pub fn cos(x: f32) -> f32 {
    libm::cosf(x)
}

/// Sine and cosine of `x` radians, computed together.
#[inline]
#[must_use]
pub fn sin_cos(x: f32) -> (f32, f32) {
    libm::sincosf(x)
}

/// Tangent of `x` radians.
#[inline]
#[must_use]
pub fn tan(x: f32) -> f32 {
    libm::tanf(x)
}

/// Arcsine of `x`, in radians within [−π/2, π/2]. NaN outside [−1, 1].
#[inline]
#[must_use]
pub fn asin(x: f32) -> f32 {
    libm::asinf(x)
}

/// Arccosine of `x`, in radians within [0, π]. NaN outside [−1, 1].
#[inline]
#[must_use]
pub fn acos(x: f32) -> f32 {
    libm::acosf(x)
}

/// Arctangent of `x`, in radians within [−π/2, π/2].
#[inline]
#[must_use]
pub fn atan(x: f32) -> f32 {
    libm::atanf(x)
}

/// Four-quadrant arctangent of `y / x`, in radians within [−π, π].
#[inline]
#[must_use]
pub fn atan2(y: f32, x: f32) -> f32 {
    libm::atan2f(y, x)
}

/// e raised to `x`.
#[inline]
#[must_use]
pub fn exp(x: f32) -> f32 {
    libm::expf(x)
}

/// 2 raised to `x`.
#[inline]
#[must_use]
pub fn exp2(x: f32) -> f32 {
    libm::exp2f(x)
}

/// Natural logarithm of `x`.
#[inline]
#[must_use]
pub fn ln(x: f32) -> f32 {
    libm::logf(x)
}

/// Base-2 logarithm of `x`.
#[inline]
#[must_use]
pub fn log2(x: f32) -> f32 {
    libm::log2f(x)
}

/// `base` raised to `exponent`.
#[inline]
#[must_use]
pub fn pow(base: f32, exponent: f32) -> f32 {
    libm::powf(base, exponent)
}

/// Length of a 2D vector without underflow or overflow in the intermediate squares.
#[inline]
#[must_use]
pub fn hypot(x: f32, y: f32) -> f32 {
    libm::hypotf(x, y)
}

/// Cube root of `x`, negative for a negative `x`.
#[inline]
#[must_use]
pub fn cbrt(x: f32) -> f32 {
    libm::cbrtf(x)
}

/// A rotation of `angle` radians about the unit vector `axis`, computed deterministically
/// (unlike `Quat::from_axis_angle`).
#[inline]
#[must_use]
pub fn quat_from_axis_angle(axis: Vec3, angle: f32) -> Quat {
    debug_assert!(axis.is_normalized(), "axis {axis} is not unit length");
    let (s, c) = sin_cos(angle * 0.5);
    let v = axis * s;
    Quat::from_xyzw(v.x, v.y, v.z, c)
}

/// The shortest rotation from one unit vector to another. For exact opposition the
/// half-turn axis is selected from `from`.
#[must_use]
pub fn quat_from_rotation_arc(from: Vec3, to: Vec3) -> Quat {
    const NEAR_UNIT: f32 = 1.0 - 2.0 * f32::EPSILON;
    let dot = from.dot(to);
    if dot > NEAR_UNIT {
        Quat::IDENTITY
    } else if dot < -0.9995 {
        // Near a half turn 1 + dot can round to zero or retain only normalization error.
        // Form the axis in wider arithmetic before normalizing a very short cross product.
        let cross = from.as_dvec3().cross(to.as_dvec3());
        let length = cross.length();
        if length <= f64::from(f32::EPSILON) {
            quat_from_axis_angle(from.any_orthonormal_vector(), PI)
        } else {
            quat_from_axis_angle((cross / length).as_vec3(), atan2(length as f32, dot))
        }
    } else {
        let cross = from.cross(to);
        quat_normalize(Quat::from_xyzw(cross.x, cross.y, cross.z, 1.0 + dot))
    }
}

/// A rotation of `angle` radians about +X (unlike `Quat::from_rotation_x`).
#[inline]
#[must_use]
pub fn quat_from_rotation_x(angle: f32) -> Quat {
    let (s, c) = sin_cos(angle * 0.5);
    Quat::from_xyzw(s, 0.0, 0.0, c)
}

/// A rotation of `angle` radians about +Y, up: a yaw (unlike `Quat::from_rotation_y`).
#[inline]
#[must_use]
pub fn quat_from_rotation_y(angle: f32) -> Quat {
    let (s, c) = sin_cos(angle * 0.5);
    Quat::from_xyzw(0.0, s, 0.0, c)
}

/// A rotation of `angle` radians about +Z (unlike `Quat::from_rotation_z`).
#[inline]
#[must_use]
pub fn quat_from_rotation_z(angle: f32) -> Quat {
    let (s, c) = sin_cos(angle * 0.5);
    Quat::from_xyzw(0.0, 0.0, s, c)
}

/// The unit rotation of a frame whose columns are orthonormal (unlike `Quat::from_mat3` followed by
/// `Quat::normalize`). It reads the largest of the four components from the diagonal, as glam and
/// DirectXMath do, the rest from the sums and differences across it, and normalizes in scalars, so a
/// bake that turns frames into joint rotations writes the same bits on every target.
#[must_use]
pub fn quat_from_mat3(frame: &Mat3) -> Quat {
    let (m00, m01, m02) = frame.x_axis.into();
    let (m10, m11, m12) = frame.y_axis.into();
    let (m20, m21, m22) = frame.z_axis.into();
    let q = if m22 <= 0.0 {
        let dif10 = m11 - m00;
        let omm22 = 1.0 - m22;
        if dif10 <= 0.0 {
            let four_xsq = omm22 - dif10;
            let inv4x = 0.5 / four_xsq.sqrt();
            [four_xsq * inv4x, (m01 + m10) * inv4x, (m02 + m20) * inv4x, (m12 - m21) * inv4x]
        } else {
            let four_ysq = omm22 + dif10;
            let inv4y = 0.5 / four_ysq.sqrt();
            [(m01 + m10) * inv4y, four_ysq * inv4y, (m12 + m21) * inv4y, (m20 - m02) * inv4y]
        }
    } else {
        let sum10 = m11 + m00;
        let opm22 = 1.0 + m22;
        if sum10 <= 0.0 {
            let four_zsq = opm22 - sum10;
            let inv4z = 0.5 / four_zsq.sqrt();
            [(m02 + m20) * inv4z, (m12 + m21) * inv4z, four_zsq * inv4z, (m01 - m10) * inv4z]
        } else {
            let four_wsq = opm22 + sum10;
            let inv4w = 0.5 / four_wsq.sqrt();
            [(m12 - m21) * inv4w, (m20 - m02) * inv4w, (m01 - m10) * inv4w, four_wsq * inv4w]
        }
    };
    quat_unit(q)
}

/// The unit axis and the angle in radians, within [−π, π], of the unit quaternion `q`, as
/// `Quat::to_axis_angle` gives them. A rotation too small to name an axis comes back as +X and 0.
#[must_use]
pub fn quat_to_axis_angle(q: Quat) -> (Vec3, f32) {
    let [x, y, z, w] = q.to_array();
    let length = (x * x + y * y + z * z).sqrt();
    if length < 1e-8 {
        return (Vec3::X, 0.0);
    }
    (Vec3::new(x / length, y / length, z / length), wrap_angle(2.0 * atan2(length, w)))
}

/// The dot product of two quaternions, summed in one order on every architecture (glam's differs
/// between NEON and SSE2).
#[inline]
fn quat_dot(a: [f32; 4], b: [f32; 4]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}

/// The weighted sum of two quaternions, renormalized, in scalar arithmetic.
#[inline]
fn quat_blend(a: [f32; 4], a_weight: f32, b: [f32; 4], b_weight: f32) -> Quat {
    quat_unit(std::array::from_fn(|i| a[i] * a_weight + b[i] * b_weight))
}

/// Four components at unit length, in scalar arithmetic: the identity if they have no length.
#[inline]
fn quat_unit(q: [f32; 4]) -> Quat {
    let length = quat_dot(q, q).sqrt();
    if length == 0.0 {
        return Quat::IDENTITY;
    }
    Quat::from_array(q.map(|component| component / length))
}

/// `q` at unit length, with the same bits on every architecture, which [`Quat::normalize`] doesn't
/// have (see the module docs). A `q` with no length gives the identity.
#[must_use]
pub fn quat_normalize(q: Quat) -> Quat {
    quat_unit(q.to_array())
}

/// Whether `q`'s length squared is within 2e-4 of 1, as [`Quat::is_normalized`] asks, with the same answer on every
/// architecture, which that one doesn't have at the edge.
#[must_use]
pub fn quat_is_normalized(q: Quat) -> bool {
    let q = q.to_array();
    (quat_dot(q, q) - 1.0).abs() <= 2e-4
}

/// `q` at unit length as glam's NEON [`Quat::normalize`] gives it on AArch64 (the dot of its products as
/// `(x + y) + (z + w)`, then each component times the length's reciprocal), in scalars, so every
/// architecture gives those bits. A cook that must write what AArch64's run time made from a pose before
/// (a ragdoll profile's rest rotations, M6 A13) uses it; anything new uses [`quat_normalize`]. A `q` with
/// no length gives the identity. A change to what it gives changes cooked ragdoll profiles: bump
/// `sapphire_pipeline::ragdoll::COOKER` with it.
#[must_use]
pub fn quat_normalize_as_neon(q: Quat) -> Quat {
    let [x, y, z, w] = q.to_array();
    let length = ((x * x + y * y) + (z * z + w * w)).sqrt();
    if length == 0.0 {
        return Quat::IDENTITY;
    }
    let reciprocal = 1.0 / length;
    Quat::from_xyzw(x * reciprocal, y * reciprocal, z * reciprocal, w * reciprocal)
}

/// `a` after `b`: what `a * b` means for rotations, with its sums in one order on every architecture.
#[must_use]
pub fn quat_mul(a: Quat, b: Quat) -> Quat {
    let [ax, ay, az, aw] = a.to_array();
    let [bx, by, bz, bw] = b.to_array();
    Quat::from_xyzw(
        (aw * bx + ax * bw) + (ay * bz - az * by),
        (aw * by - ax * bz) + (ay * bw + az * bx),
        (aw * bz + ax * by) + (az * bw - ay * bx),
        (aw * bw - ax * bx) + (-(ay * by) - az * bz),
    )
}

/// The rotation that undoes the unit rotation `q`.
#[inline]
#[must_use]
pub fn quat_conjugate(q: Quat) -> Quat {
    let [x, y, z, w] = q.to_array();
    Quat::from_xyzw(-x, -y, -z, w)
}

/// `v` turned by the unit rotation `q`: what `q * v` means, on the plain [`Vec3`], which has no SIMD
/// path.
#[must_use]
pub fn quat_rotate(q: Quat, v: Vec3) -> Vec3 {
    let [x, y, z, w] = q.to_array();
    let axis = Vec3::new(x, y, z);
    v * (w * w - axis.length_squared()) + axis * (v.dot(axis) * 2.0) + axis.cross(v) * (w * 2.0)
}

/// The inverse of `m`, with the bits glam's `Mat4::inverse` has on x86-64 on every architecture.
///
/// glam inverts by cofactors in the same order on both backends but sums the determinant's four
/// products `(first + third) + (second + fourth)` on SSE2 and `(first + second) + (third + fourth)` on
/// NEON, so its last bits differ by architecture. This is the cofactor expansion in scalars with SSE2's
/// sum: cooks written on x86-64 keep their bytes and AArch64's now match them (M4 C6). A singular `m`
/// gives non-finite values, as glam's does.
#[must_use]
pub fn mat4_inverse(m: &Mat4) -> Mat4 {
    let [[m00, m01, m02, m03], [m10, m11, m12, m13], [m20, m21, m22, m23], [m30, m31, m32, m33]] =
        m.to_cols_array_2d();
    let coef = |a: f32, b: f32, c: f32, d: f32| a * b - c * d;
    let fac0 = [
        coef(m22, m33, m32, m23),
        coef(m22, m33, m32, m23),
        coef(m12, m33, m32, m13),
        coef(m12, m23, m22, m13),
    ];
    let fac1 = [
        coef(m21, m33, m31, m23),
        coef(m21, m33, m31, m23),
        coef(m11, m33, m31, m13),
        coef(m11, m23, m21, m13),
    ];
    let fac2 = [
        coef(m21, m32, m31, m22),
        coef(m21, m32, m31, m22),
        coef(m11, m32, m31, m12),
        coef(m11, m22, m21, m12),
    ];
    let fac3 = [
        coef(m20, m33, m30, m23),
        coef(m20, m33, m30, m23),
        coef(m10, m33, m30, m13),
        coef(m10, m23, m20, m13),
    ];
    let fac4 = [
        coef(m20, m32, m30, m22),
        coef(m20, m32, m30, m22),
        coef(m10, m32, m30, m12),
        coef(m10, m22, m20, m12),
    ];
    let fac5 = [
        coef(m20, m31, m30, m21),
        coef(m20, m31, m30, m21),
        coef(m10, m31, m30, m11),
        coef(m10, m21, m20, m11),
    ];
    let vec0 = [m10, m00, m00, m00];
    let vec1 = [m11, m01, m01, m01];
    let vec2 = [m12, m02, m02, m02];
    let vec3 = [m13, m03, m03, m03];
    // Each column lane by lane: `(a·p − b·q) + c·r`, then the cofactors' alternating signs.
    let column = |[a, b, c]: [[f32; 4]; 3], [p, q, r]: [[f32; 4]; 3], first_sign: f32| -> [f32; 4] {
        std::array::from_fn(|lane| {
            let sign = if lane % 2 == 0 { first_sign } else { -first_sign };
            ((a[lane] * p[lane] - b[lane] * q[lane]) + c[lane] * r[lane]) * sign
        })
    };
    let inverse = [
        column([vec1, vec2, vec3], [fac0, fac1, fac2], 1.0),
        column([vec0, vec2, vec3], [fac0, fac3, fac4], -1.0),
        column([vec0, vec1, vec3], [fac1, fac3, fac5], 1.0),
        column([vec0, vec1, vec2], [fac2, fac4, fac5], -1.0),
    ];
    let products: [f32; 4] = std::array::from_fn(|k| [m00, m01, m02, m03][k] * inverse[k][0]);
    let scale = 1.0 / ((products[0] + products[2]) + (products[1] + products[3]));
    Mat4::from_cols_array_2d(&inverse.map(|column| column.map(|value| value * scale)))
}

/// The inverse of `m`, whatever its scale and shear, with the bits glam's `Mat3A::inverse` has on
/// x86-64 on every architecture.
///
/// Both of glam's backends divide the columns' cross products by the determinant, but NEON's
/// `Vec3A::cross` fuses. [`Mat3`] is scalar and does the same sums in SSE2's order.
///
/// It's as exact as NEON's. On the test characters' joints every entry is within 3e-7 of the inverse's
/// largest, and the error grows as `m` flattens: 5e-6 where one axis is a hundredth of the others.
/// Taking `m` for a rotation and one scale and transposing it is less work, but was off by up to
/// 1.3e-5 on the same joints: down a chain, products of `f32` rotations drift from being one.
///
/// A flat `m` has no inverse, and there's no telling from the result: it's infinities and NaNs, or,
/// where rounding leaves a little determinant, finite entries that mean nothing, as glam's are. One
/// whose determinant is under about 3e-39 (a scale of 1e-13) gives infinities and NaNs. One whose
/// determinant overflows gives zeros, and NaNs from a scale of about 1e20, where the cross products
/// overflow as well.
#[inline]
#[must_use]
pub fn mat3a_inverse(m: &Mat3A) -> Mat3A {
    Mat3A::from(Mat3::from(*m).inverse())
}

/// The inverse of `m`, such as a character's place in the world, with the bits glam's
/// `Affine3A::inverse` has on x86-64 on every architecture. [`mat3a_inverse`] says how exact it is and
/// what an `m` with no inverse gives.
#[inline]
#[must_use]
pub fn affine3a_inverse(m: &Affine3A) -> Affine3A {
    Affine3A::from(Affine3::from(*m).inverse())
}

/// The lesser of `a` and `b`, −0 counting as less than 0, and a NaN ignored (IEEE 754-2019's
/// `minimumNumber`): AArch64's `f32::min` on every architecture.
///
/// `f32::min` may return either zero when given 0 and −0. AArch64's `fminnm` returns −0; x86-64's
/// `minss` returns its second operand, and which that is hangs on how LLVM orders them. A cook that
/// keeps a zero's sign (a texture coordinate a weld keys on, a bound written out) differed by
/// architecture through it (M4 C6).
#[inline]
#[must_use]
pub fn min(a: f32, b: f32) -> f32 {
    if a < b || (a == b && a.is_sign_negative()) || b.is_nan() { a } else { b }
}

/// The greater of `a` and `b`, 0 counting as greater than −0, and a NaN ignored (IEEE 754-2019's
/// `maximumNumber`): AArch64's `f32::max` on every architecture. See [`min`].
#[inline]
#[must_use]
pub fn max(a: f32, b: f32) -> f32 {
    if a > b || (a == b && a.is_sign_positive()) || b.is_nan() { a } else { b }
}

/// `from` and `to` as arrays, with `to` flipped into `from`'s hemisphere, so a blend takes the
/// shortest arc, and their dot product, which is then at least 0.
#[inline]
fn same_hemisphere(from: Quat, to: Quat) -> ([f32; 4], [f32; 4], f32) {
    let (a, b) = (from.to_array(), to.to_array());
    let dot = quat_dot(a, b);
    if dot < 0.0 { (a, b.map(|component| -component), -dot) } else { (a, b, dot) }
}

/// The unit rotation `t` of the way from `from` to `to` by a straight line and a renormalization,
/// along the shortest arc. Faster than [`quat_slerp`], and its speed drifts only for wide angles,
/// so it suits blending neighbouring samples of a table.
#[must_use]
pub fn quat_nlerp(from: Quat, to: Quat, t: f32) -> Quat {
    let (a, b, _) = same_hemisphere(from, to);
    quat_blend(a, 1.0 - t, b, t)
}

/// The unit rotation `t` of the way from `from` to `to` along the shortest arc, at constant angular
/// speed, and past either end for a `t` outside 0 to 1. Rotations less than about 3.6° apart blend as
/// [`quat_nlerp`] does, where the arc is too short to divide by.
#[must_use]
pub fn quat_slerp(from: Quat, to: Quat, t: f32) -> Quat {
    let (a, b, dot) = same_hemisphere(from, to);
    if dot > 0.9995 {
        return quat_blend(a, 1.0 - t, b, t);
    }
    let theta = acos(dot);
    let sin_theta = sin(theta);
    quat_blend(a, sin((1.0 - t) * theta) / sin_theta, b, sin(t * theta) / sin_theta)
}

/// The angle in radians, within [0, π], of the rotation between two unit quaternions. Measured
/// with [`atan2`], so it keeps its precision near 0, where `acos` loses it.
#[must_use]
pub fn quat_angle_between(from: Quat, to: Quat) -> f32 {
    let (a, b, dot) = same_hemisphere(from, to);
    if dot > 0.9995 {
        // Chords preserve tiny turns even when the dot rounds to one.
        let difference = std::array::from_fn(|i| a[i] - b[i]);
        let sum = std::array::from_fn(|i| a[i] + b[i]);
        return 4.0 * atan2(quat_dot(difference, difference).sqrt(), quat_dot(sum, sum).sqrt());
    }
    2.0 * atan2(((1.0 - dot) * (1.0 + dot)).sqrt(), dot)
}

/// `from` turned toward `to` by at most `max_angle` radians, along the shortest arc. A negative
/// `max_angle` turns away, by at most as far as `to` is. Lands on `to` when it is within reach.
#[must_use]
pub fn quat_rotate_towards(from: Quat, to: Quat, max_angle: f32) -> Quat {
    let angle = quat_angle_between(from, to);
    if angle == 0.0 || max_angle == 0.0 {
        return from;
    }
    quat_slerp(from, to, (max_angle / angle).clamp(-1.0, 1.0))
}

/// `v` rotated by `angle` radians about +Y: the same as `Quat::from_rotation_y(angle) * v`, or
/// `v.rotate_y(angle)`.
#[inline]
#[must_use]
pub fn rotate_y(v: Vec3, angle: f32) -> Vec3 {
    let (s, c) = sin_cos(angle);
    Vec3::new(v.x * c + v.z * s, v.y, v.z * c - v.x * s)
}

/// The horizontal unit direction a character with this yaw faces: +Z at yaw 0, turning toward +X
/// (spec §5.4: every object faces +Z).
#[inline]
#[must_use]
pub fn direction_from_yaw(yaw: f32) -> Vec3 {
    let (s, c) = sin_cos(yaw);
    Vec3::new(s, 0.0, c)
}

/// The yaw of a direction, ignoring its height: the inverse of [`direction_from_yaw`]. A vertical
/// or zero direction has yaw 0.
#[inline]
#[must_use]
pub fn yaw_of_direction(direction: Vec3) -> f32 {
    if direction.x == 0.0 && direction.z == 0.0 {
        return 0.0;
    }
    atan2(direction.x, direction.z)
}

/// The yaw of what a rotation does to forward (+Z), for a rotation that isn't only a yaw.
#[must_use]
pub fn yaw_of_quat(q: Quat) -> f32 {
    let [x, y, z, w] = q.to_array();
    atan2(2.0 * (x * z + w * y), 1.0 - 2.0 * (x * x + y * y))
}

/// `angle` wrapped into [−π, π], by plain arithmetic.
#[inline]
#[must_use]
pub fn wrap_angle(angle: f32) -> f32 {
    angle - TAU * (angle / TAU).round()
}

/// `angle` turned toward `target` the short way round by at most `max_step` radians. For a turning
/// speed: the result isn't wrapped, so a yaw stays continuous, and it lands on `target` once
/// within reach, give or take whole turns.
#[inline]
#[must_use]
pub fn turn_towards(angle: f32, target: f32, max_step: f32) -> f32 {
    angle + wrap_angle(target - angle).clamp(-max_step, max_step)
}

/// The angle in radians, within [0, π], between two vectors, which needn't be unit length. Measured
/// with [`atan2`], so it keeps its precision near 0 and π; two zero vectors read 0.
#[inline]
#[must_use]
pub fn angle_between(a: Vec3, b: Vec3) -> f32 {
    if a == Vec3::ZERO || b == Vec3::ZERO {
        return 0.0;
    }
    atan2(a.cross(b).length(), a.dot(b))
}

/// The unit vector at `angle` radians from +X toward +Y (unlike `Vec2::from_angle`).
#[inline]
#[must_use]
pub fn vec2_from_angle(angle: f32) -> Vec2 {
    let (s, c) = sin_cos(angle);
    Vec2::new(c, s)
}

/// A vector's angle in radians from +X toward +Y, within [−π, π] (unlike `Vec2::to_angle`).
#[inline]
#[must_use]
pub fn vec2_to_angle(v: Vec2) -> f32 {
    atan2(v.y, v.x)
}

/// The signed angle in radians from `a` to `b`, within [−π, π], positive from +X toward +Y.
#[inline]
#[must_use]
pub fn vec2_angle_to(a: Vec2, b: Vec2) -> f32 {
    atan2(a.perp_dot(b), a.dot(b))
}

/// The shortest tangent (the sine of the angle) along which [`slerp_direction`] still turns
/// near-opposite directions onto each other: about 0.0002°, ten times what rounding leaves
/// exactly opposite directions.
const NEAR_OPPOSITE_TANGENT: f32 = 4e-6;

/// The unit vector `t` of the way from `from`'s direction to `to`'s along the great circle
/// between them, at constant angular speed (spherical linear interpolation), computed
/// deterministically. Neither input needs to be unit length; a zero vector counts as +Y.
///
/// Directions less than about 2° apart blend linearly and renormalize, where the circle is too
/// short to divide by. Directions less than about 2° from opposite, where dividing by the
/// angle's sine loses precision, turn in the plane of `from` and `to`'s part perpendicular to
/// it, still along the short arc and onto `to`. Only opposite directions (to within rounding)
/// have no unique circle: the blend turns about an axis perpendicular to `from`, chosen from
/// `from` alone, so the same inputs always take the same path.
#[must_use]
pub fn slerp_direction(from: Vec3, to: Vec3, t: f32) -> Vec3 {
    let a = from.try_normalize().unwrap_or(Vec3::Y);
    let b = to.try_normalize().unwrap_or(Vec3::Y);
    let cos = a.dot(b).clamp(-1.0, 1.0);
    if cos > 0.9995 {
        return a.lerp(b, t).try_normalize().unwrap_or(a);
    }
    if cos < -0.9995 {
        // `to`'s part perpendicular to `from`: the arc's tangent at `from`, with the sine of the
        // angle between them as its length. Rounding leaves exactly opposite directions at most
        // about 4e-7 of it, so anything well above that is a real arc (review FI-005).
        let axis = a.as_dvec3().cross(b.as_dvec3());
        let tangent = axis.cross(a.as_dvec3()).as_vec3();
        let sin_angle = tangent.length();
        if sin_angle > NEAR_OPPOSITE_TANGENT {
            let (sin_turn, cos_turn) = sin_cos(atan2(sin_angle, cos) * t);
            return (a * cos_turn + tangent * (sin_turn / sin_angle)).normalize();
        }
        // Any axis perpendicular to `from`: the cross product with whichever world axis it is
        // furthest from.
        let other = if a.x.abs() < 0.9 { Vec3::X } else { Vec3::Z };
        let axis = a.cross(other).normalize();
        let (sin_turn, cos_turn) = sin_cos(t * PI);
        return (a * cos_turn + axis.cross(a) * sin_turn).normalize();
    }
    let angle = acos(cos);
    let sin_angle = sin(angle);
    (a * (sin((1.0 - t) * angle) / sin_angle) + b * (sin(t * angle) / sin_angle)).normalize()
}

/// The angular velocity that turns `from` into `to` over `seconds`, the short way round.
#[must_use]
pub fn spin(from: Quat, to: Quat, seconds: f32) -> Vec3 {
    let [x, y, z, w] = quat_mul(to, quat_conjugate(from)).to_array();
    let rate = 2.0 / seconds;
    let sign = if w < 0.0 { -rate } else { rate };
    Vec3::new(x * sign, y * sign, z * sign)
}

/// `v`, no longer than `most`, and nothing if it isn't finite.
#[must_use]
pub fn held(v: Vec3, most: f32) -> Vec3 {
    if !v.is_finite() {
        return Vec3::ZERO;
    }
    let square = v.length_squared();
    if square > most * most { v * (most / square.sqrt()) } else { v }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

    use super::*;

    #[test]
    fn rotation_arc_covers_alignment_oblique_and_antiparallel_vectors() {
        let from = Vec3::new(-0.17, 0.86, 0.3).normalize();
        for to in [from, -from, Vec3::new(0.59, 0.33, 0.21).normalize()] {
            let rotation = quat_from_rotation_arc(from, to);
            assert!(rotation.is_finite());
            assert!(quat_rotate(rotation, from).abs_diff_eq(to, 2e-6));
        }
        assert_eq!(quat_from_rotation_arc(from, from), Quat::IDENTITY);
    }

    #[test]
    fn exact_and_resolvable_near_reversals_reach_the_target() {
        for x in 1..=40 {
            for y in 1..=40 {
                for z in 1..=40 {
                    let from = Vec3::new(x as f32, y as f32, z as f32).normalize();
                    let rotation = quat_from_rotation_arc(from, -from);
                    assert!(rotation.is_normalized());
                    assert!(quat_rotate(rotation, from).abs_diff_eq(-from, 2e-6), "{from}");
                }
            }
        }
        let from = Vec3::new(1.0, 1.0, 6.0);
        for perturbation in [-1e-4, -5e-6, 5e-6, 1e-4] {
            let to = (-from.normalize() + Vec3::X * perturbation).normalize();
            let rotation = quat_from_rotation_arc(from.normalize(), to);
            assert!(quat_rotate(rotation, from.normalize()).abs_diff_eq(to, 2e-6));
            let mid = slerp_direction(from, to, 0.5);
            assert!((angle_between(from, mid) - angle_between(mid, to)).abs() < 2e-4);
        }
    }

    #[test]
    fn tiny_turns_respect_their_budget_and_stationary_poses_stay_put() {
        for rotation in rotations() {
            assert_eq!(quat_angle_between(rotation, -rotation), 0.0);
            assert_eq!(quat_angle_between(rotation, rotation), 0.0);
        }
        for angle in [1e-6, 1e-5, 0.0004, 0.001] {
            let to = quat_from_rotation_y(angle);
            assert!((quat_angle_between(Quat::IDENTITY, to) - angle).abs() < 1e-8);
            for step in [-0.5 * angle, 0.0, 0.5 * angle] {
                let turned = quat_rotate_towards(Quat::IDENTITY, to, step);
                assert!((yaw_of_quat(turned) - step).abs() < 1e-8);
            }
        }
    }

    #[test]
    fn vertical_and_zero_directions_ignore_zero_signs() {
        for x in [-0.0, 0.0] {
            for z in [-0.0, 0.0] {
                for y in [-1.0, -0.0, 0.0, 1.0] {
                    let v = Vec3::new(x, y, z);
                    assert_eq!(yaw_of_direction(v), 0.0);
                    assert_eq!(angle_between(v, -Vec3::ZERO), 0.0);
                }
            }
            assert_eq!(yaw_of_direction(Vec3::new(x, 0.0, -1.0)), PI.copysign(x));
        }
    }

    /// What glam 0.33's two backends compute for `Quat::normalize`, written out in scalars.
    fn neon_normalize(q: [f32; 4]) -> [f32; 4] {
        let [x, y, z, w] = q;
        let recip = 1.0 / ((x * x + y * y) + (z * z + w * w)).sqrt();
        q.map(|component| component * recip)
    }

    fn sse2_normalize(q: [f32; 4]) -> [f32; 4] {
        let [x, y, z, w] = q;
        let length = ((x * x + z * z) + (y * y + w * w)).sqrt();
        q.map(|component| component / length)
    }

    /// Rows the two backends disagree on, with what [`quat_normalize`] must give on every target. The
    /// first is a rotation from the test content, which differs by the reciprocal alone. The second
    /// also differs by the order of the sum, so all three answers are different.
    const NORMALIZED: [([f32; 4], [u32; 4]); 2] = [
        ([0.0, 0.3826834, 0.0, 0.9238795], [0, 0x3ec3_ef15, 0, 0x3f6c_835f]),
        ([0.9, 0.05, -0.3, 0.31], [0x3f66_8fbc, 0x3d4c_f18b, 0xbe99_b528, 0x3e9e_d4cb]),
    ];

    #[test]
    fn quat_normalize_has_one_answer_on_every_architecture() {
        let bits = |q: [f32; 4]| q.map(f32::to_bits);
        for (q, expected) in NORMALIZED {
            assert_eq!(bits(quat_normalize(Quat::from_array(q)).to_array()), expected, "{q:?}");
            assert_ne!(
                bits(neon_normalize(q)),
                bits(sse2_normalize(q)),
                "this row can't tell them apart: {q:?}"
            );
        }
        assert_eq!(quat_normalize(Quat::from_xyzw(0.0, 0.0, 0.0, 0.0)), Quat::IDENTITY);
    }

    /// The module docs' account of `Quat::normalize` holds for the glam this builds against, on
    /// whichever backend this runs. If an upgrade fails this, read its source again: the bans and the
    /// docs say why it can't reach a bake.
    #[test]
    fn glams_normalize_does_what_the_docs_say() {
        for (q, _) in NORMALIZED {
            let glam = Quat::from_array(q).normalize().to_array();
            if cfg!(target_arch = "aarch64") {
                assert_eq!(glam, neon_normalize(q), "{q:?}");
            } else if cfg!(target_arch = "x86_64") {
                assert_eq!(glam, sse2_normalize(q), "{q:?}");
            }
        }
    }

    /// Rotations at the edge of what's a unit's length: what [`quat_is_normalized`] must say on every target, and what
    /// glam says on NEON and on SSE2, which add the four squares in orders of their own.
    const AT_THE_EDGE: [([u32; 4], [bool; 3]); 4] = [
        ([0xbee8_50ca, 0xbe5a_a2ee, 0xbf5d_5bbc, 0xbcd2_277b], [true, false, false]),
        ([0x3f19_3241, 0xbe76_5625, 0xbedd_5066, 0x3f21_4b9f], [false, true, true]),
        ([0x3f3c_0ead, 0x3e07_6a9b, 0xbf1b_6c8c, 0x3e8b_b9cd], [true, false, true]),
        ([0x3f3f_fec4, 0x3e1e_d5e4, 0x3f14_b57e, 0x3e8c_fd9f], [false, true, false]),
    ];

    #[test]
    fn quat_is_normalized_has_one_answer_on_every_architecture() {
        for (bits, [expected, neon, sse2]) in AT_THE_EDGE {
            let q = Quat::from_array(bits.map(f32::from_bits));
            assert_eq!(quat_is_normalized(q), expected, "{q:?}");
            // Glam's own, for whoever reads the bans after an upgrade.
            if cfg!(target_arch = "aarch64") {
                assert_eq!(q.is_normalized(), neon, "{q:?}");
            } else if cfg!(target_arch = "x86_64") {
                assert_eq!(q.is_normalized(), sse2, "{q:?}");
            }
        }
        for (q, expected) in [
            ([0.0; 4], false),
            ([f32::NAN; 4], false),
            ([0.0, 0.6, 0.0, 0.8], true),
            ([0.0, 0.0, 0.0, 1.1], false),
        ] {
            assert_eq!(quat_is_normalized(Quat::from_array(q)), expected, "{q:?}");
        }
    }

    /// Matrices a cook inverts: a skinned model's bind transforms (turned, scaled, moved) and a
    /// general one. The first is one whose determinant's sum NEON and SSE2 order apart.
    fn inverted() -> [Mat4; 3] {
        let turn = Quat::from_xyzw(-0.583_606_36, 0.624_370_2, 0.337_267_28, 0.394_735_66);
        [
            Mat4::from_scale_rotation_translation(
                Vec3::new(1.061_920_5, 1.079_167_6, 0.995_608),
                turn,
                Vec3::new(0.367_365_12, 0.382_244_35, 0.071_820_26),
            ),
            Mat4::from_rotation_translation(quat_from_axis_angle(Vec3::Y, 0.4), Vec3::new(-0.3, 0.9, 0.05)),
            Mat4::from_cols_array(&[
                0.9, 0.1, -0.2, 0.01, 0.05, 1.1, 0.3, -0.02, 0.2, -0.25, 0.8, 0.03, 0.4, -1.2, 2.5, 1.05,
            ]),
        ]
    }

    /// [`mat4_inverse`]'s bits, the same on every target: glam's own on x86-64.
    const GOLDEN_INVERSE: [u32; 16] = [
        0xbbdd_6502,
        0xbf6c_0ad1,
        0x3dcc_2e43,
        0x8000_0000,
        0xbede_ff3e,
        0x3dad_4839,
        0x3f62_c327,
        0x0000_0000,
        0xbf55_bb3e,
        0xbd16_3b34,
        0xbeed_0184,
        0x0000_0000,
        0x3e6a_6bde,
        0x3e9e_3791,
        0xbeaf_166d,
        0x3f80_0001,
    ];

    /// [`quat_rotate`]'s bits for `quat_rotate_is_glams_on_x86_64`'s rotation.
    #[test]
    fn min_and_max_order_the_zeros_and_skip_nan() {
        let bits = |x: f32| x.to_bits();
        for (a, b) in [(0.0, -0.0), (-0.0, 0.0)] {
            assert_eq!(bits(min(a, b)), bits(-0.0));
            assert_eq!(bits(max(a, b)), bits(0.0));
        }
        assert_eq!((min(f32::NAN, 2.0), min(2.0, f32::NAN), max(f32::NAN, -1.0)), (2.0, 2.0, -1.0));
        assert_eq!((min(-3.0, 1.5), max(-3.0, 1.5), min(f32::INFINITY, 4.0)), (-3.0, 1.5, 4.0));
        // AArch64's own `min` and `max` are the reference.
        #[cfg(target_arch = "aarch64")]
        for (a, b) in [(0.0, -0.0), (-0.0, 0.0), (1.0, 1.0), (-2.5, 7.0), (f32::NAN, 1.0), (1.0, f32::NAN)] {
            assert_eq!((bits(min(a, b)), bits(max(a, b))), (bits(a.min(b)), bits(a.max(b))), "{a} {b}");
        }
    }

    const GOLDEN_GLAM_TURN: [u32; 3] = [0x3fcc_e05e, 0xbfc5_acba, 0x3dcc_7e36];

    #[test]
    fn mat4_inverse_has_x86_64s_bits_on_every_architecture() {
        let bits = |m: Mat4| m.to_cols_array().map(f32::to_bits);
        let ours = bits(mat4_inverse(&inverted()[0]));
        assert_eq!(ours, GOLDEN_INVERSE, "{ours:#010x?}");
        for m in inverted() {
            assert!((mat4_inverse(&m) * m).abs_diff_eq(Mat4::IDENTITY, 1e-5), "{m}");
            if cfg!(target_arch = "x86_64") {
                assert_eq!(bits(mat4_inverse(&m)), bits(m.inverse()), "{m}");
            }
        }
        if cfg!(target_arch = "aarch64") {
            assert_ne!(ours, bits(inverted()[0].inverse()), "this matrix can't tell NEON from SSE2");
        }
    }

    /// Places a body's solve inverts, and awkward ones: a character's (turned, scaled, moved), a tiny
    /// one, a sheared one and one nearly flat.
    fn places() -> [Affine3A; 4] {
        let turn = quat_from_axis_angle(Vec3::new(0.48, 0.6, 0.64), 1.1);
        let other = quat_from_axis_angle(Vec3::new(0.8, 0.0, -0.6), -0.7);
        let at = Vec3::new(4.3, 2.1, -3.7);
        let scaled = |scale| Affine3A::from_scale_rotation_translation(scale, turn, at);
        [
            scaled(Vec3::splat(0.83)),
            scaled(Vec3::splat(1e-6)),
            scaled(Vec3::new(0.4, 1.0, 2.1)) * Affine3A::from_quat(other),
            scaled(Vec3::new(1.0, 1.0, 1e-3)) * Affine3A::from_quat(other),
        ]
    }

    /// [`affine3a_inverse`]'s bits for the first of [`places`], the same on every target.
    const GOLDEN_PLACE: [u32; 12] = [
        0x3f32_bbc6,
        0xbefe_c57c,
        0x3f58_b306,
        0x3f60_756a,
        0x3f48_932f,
        0xbe86_73e4,
        0xbee2_4f46,
        0x3f44_a82c,
        0x3f50_ef18,
        0xc0cf_52e1,
        0x4055_8ba4,
        0xbd8c_9bc0,
    ];

    #[test]
    fn affine3a_inverse_has_x86_64s_bits_on_every_architecture() {
        let bits = |m: Affine3A| m.to_cols_array().map(f32::to_bits);
        let ours = bits(affine3a_inverse(&places()[0]));
        assert_eq!(ours, GOLDEN_PLACE, "{ours:#010x?}");
        for m in places() {
            let whole = affine3a_inverse(&m);
            assert_eq!(whole.matrix3, mat3a_inverse(&m.matrix3), "{m}");
            if cfg!(target_arch = "x86_64") {
                assert_eq!(bits(whole), bits(m.inverse()), "{m}");
            }
        }
        if cfg!(target_arch = "aarch64") {
            assert_ne!(ours, bits(places()[0].inverse()), "this place can't tell NEON from SSE2");
        }
    }

    /// Against the inverse in `f64`, as a share of its largest entry.
    #[test]
    fn affine3a_inverse_is_as_exact_as_its_docs_say() {
        for (m, within) in places().into_iter().zip([3e-7, 3e-7, 4e-7, 6e-5]) {
            let exact = m.matrix3.as_dmat3().inverse().to_cols_array();
            let largest = exact.iter().fold(0.0f64, |most, x| most.max(x.abs()));
            let ours = affine3a_inverse(&m).matrix3.as_dmat3().to_cols_array();
            let off = ours.iter().zip(exact).fold(0.0f64, |most, (x, y)| most.max((x - y).abs())) / largest;
            assert!(off < within, "{off:e} for {m}");
        }
    }

    #[test]
    fn a_matrix_with_no_inverse_gives_what_the_docs_say() {
        let scaled = |scale| affine3a_inverse(&Affine3A::from_scale(scale));
        assert!(!scaled(Vec3::new(1.0, 1.0, 0.0)).is_finite());
        assert!(!scaled(Vec3::splat(1e-13)).is_finite());
        assert!(scaled(Vec3::splat(1e-12)).is_finite());
        assert_eq!(scaled(Vec3::splat(1e13)).matrix3, Mat3A::ZERO);
    }

    /// [`quat_rotate`] is glam's `quat * vec` on x86-64, and not on AArch64, whose `Vec3A::cross` fuses
    /// its multiply and subtract (`vfmsq_f32`) where SSE2 rounds each.
    #[test]
    fn quat_rotate_is_glams_on_x86_64() {
        let q = Quat::from_xyzw(-0.143_297_18, -0.321_592_27, 0.803_283_04, -0.480_396_42);
        let v = Vec3::new(0.199_634_31, 1.857_096_9, 1.211_686_8);
        let ours = quat_rotate(q, v).to_array().map(f32::to_bits);
        assert_eq!(ours, GOLDEN_GLAM_TURN, "{ours:#010x?}");
        let glam = (q * v).to_array().map(f32::to_bits);
        if cfg!(target_arch = "x86_64") {
            assert_eq!(glam, ours);
        } else if cfg!(target_arch = "aarch64") {
            assert_ne!(glam, ours, "this rotation can't tell NEON from SSE2");
        }
    }

    /// Frames that reach each of [`quat_from_mat3`]'s four branches, by the component that's largest.
    fn frames() -> [Mat3; 4] {
        let tilt = Vec3::new(0.3, -0.5, 0.81).normalize();
        [
            Mat3::from_quat(quat_from_axis_angle(Vec3::X, 2.9)),
            Mat3::from_quat(quat_from_axis_angle(Vec3::new(0.2, 0.97, 0.1).normalize(), 3.0)),
            Mat3::from_quat(quat_from_axis_angle(tilt, 2.6)),
            Mat3::from_quat(quat_from_axis_angle(tilt, 0.7)),
        ]
    }

    #[test]
    fn a_frame_turns_into_the_rotation_it_holds() {
        for (index, frame) in frames().into_iter().enumerate() {
            let q = quat_from_mat3(&frame);
            let largest = q
                .to_array()
                .iter()
                .map(|c| c.abs())
                .enumerate()
                .fold((0, 0.0), |best, (i, c)| if c > best.1 { (i, c) } else { best });
            assert_eq!(largest.0, index, "frame {index} reaches another branch: {q}");
            assert!(q.abs_diff_eq(Quat::from_mat3(&frame).normalize(), 1e-6), "{q}");
            assert!((quat_dot(q.to_array(), q.to_array()) - 1.0).abs() < 1e-6);
            for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                assert!(quat_rotate(q, axis).abs_diff_eq(frame * axis, 1e-6), "frame {index}: {axis}");
            }
        }
        assert_eq!(quat_from_mat3(&Mat3::IDENTITY), Quat::IDENTITY);
    }

    /// What [`quat_from_mat3`] gives on every target for one frame per branch, by bits.
    #[test]
    fn quat_from_mat3_has_one_answer_on_every_architecture() {
        let frames = [
            Mat3::from_cols_array(&[1.0, 0.0, 0.0, 0.0, -0.6, 0.8, 0.0, -0.8, -0.6]),
            Mat3::from_cols_array(&[-0.6, 0.0, -0.8, 0.0, 1.0, 0.0, 0.8, 0.0, -0.6]),
            Mat3::from_cols_array(&[-0.6, 0.8, 0.0, -0.8, -0.6, 0.0, 0.0, 0.0, 1.0]),
            Mat3::from_cols_array(&[0.28, 0.96, 0.0, -0.96, 0.28, 0.0, 0.0, 0.0, 1.0]),
        ];
        let expected: [[u32; 4]; 4] = [
            [0x3f64_f92f, 0, 0, 0x3ee4_f92f],
            [0, 0x3f64_f92f, 0, 0x3ee4_f92f],
            [0, 0, 0x3f64_f92f, 0x3ee4_f92f],
            [0, 0, 0x3f19_999a, 0x3f4c_cccd],
        ];
        let bits = frames.map(|frame| quat_from_mat3(&frame).to_array().map(f32::to_bits));
        assert_eq!(bits, expected, "{bits:#010x?}");
    }

    #[test]
    fn exact_identities() {
        assert_eq!(sin(0.0), 0.0);
        assert_eq!(cos(0.0), 1.0);
        assert_eq!(tan(0.0), 0.0);
        assert_eq!(exp(0.0), 1.0);
        assert_eq!(ln(1.0), 0.0);
        assert_eq!(pow(2.0, 10.0), 1024.0);
        assert_eq!(pow(9.0, 0.5), 3.0);
        assert_eq!(atan2(0.0, 1.0), 0.0);
        assert_eq!(atan2(1.0, 0.0), FRAC_PI_2);
        assert_eq!(atan2(0.0, -1.0), PI);
        assert_eq!(atan2(1.0, 1.0), FRAC_PI_4);
    }

    #[test]
    fn agrees_with_std_to_an_ulp_or_two() {
        let mut x = -10.0_f32;
        while x <= 10.0 {
            let close = |a: f32, b: f32| (a - b).abs() <= 2.0 * f32::EPSILON * a.abs().max(1.0);
            assert!(close(sin(x), x.sin()), "sin({x})");
            assert!(close(cos(x), x.cos()), "cos({x})");
            assert_eq!(sin_cos(x), (sin(x), cos(x)), "sin_cos({x})");
            assert!(close(exp(x * 0.5), (x * 0.5).exp()), "exp({x})");
            assert!(close(atan2(x, 3.0), x.atan2(3.0)), "atan2({x})");
            if x > 0.0 {
                assert!(close(ln(x), x.ln()), "ln({x})");
                assert!(close(pow(x, 1.7), x.powf(1.7)), "pow({x})");
            }
            x += 0.137;
        }
    }

    /// Golden bit patterns. `libm` is pure software, so these must hold on every target; a
    /// failure means a `libm` upgrade changed results and recorded replays need re-baselining.
    #[test]
    fn golden_bits() {
        let cases: [(&str, f32, u32); 7] = [
            ("sin(1)", sin(1.0), GOLDEN[0]),
            ("cos(1)", cos(1.0), GOLDEN[1]),
            ("tan(0.5)", tan(0.5), GOLDEN[2]),
            ("atan2(0.3, -0.7)", atan2(0.3, -0.7), GOLDEN[3]),
            ("exp(2.5)", exp(2.5), GOLDEN[4]),
            ("ln(10)", ln(10.0), GOLDEN[5]),
            ("pow(1.1, 7.3)", pow(1.1, 7.3), GOLDEN[6]),
        ];
        for (name, value, bits) in cases {
            assert_eq!(value.to_bits(), bits, "{name} = {value} ({:#010x})", value.to_bits());
        }
    }

    #[test]
    fn slerp_follows_the_great_circle_at_constant_speed() {
        let (from, to) = (Vec3::X, Vec3::Y);
        for step in 0..=8 {
            let t = step as f32 / 8.0;
            let v = slerp_direction(from * 2.0, to * 0.5, t);
            assert!(v.is_normalized());
            let expected = Vec3::new((t * FRAC_PI_2).cos(), (t * FRAC_PI_2).sin(), 0.0);
            assert!(v.abs_diff_eq(expected, 1e-6), "{t}: {v} vs {expected}");
        }
        // Nearly parallel and opposite directions still give unit vectors on a path.
        let near = slerp_direction(Vec3::X, Vec3::new(1.0, 1e-4, 0.0), 0.5);
        assert!(near.is_normalized() && near.y > 0.0);
        for from in [Vec3::X, Vec3::Y, Vec3::new(0.3, -0.7, 0.2)] {
            let half = slerp_direction(from, -from, 0.5);
            assert!(half.is_normalized() && half.dot(from).abs() < 1e-5, "a quarter turn from {from}");
            assert!(slerp_direction(from, -from, 1.0).abs_diff_eq(-from.normalize(), 1e-5));
        }
        assert_eq!(slerp_direction(Vec3::ZERO, Vec3::ZERO, 0.3), Vec3::Y);
    }

    /// Review FI-005: directions within about 2° of opposite, but not opposite, still have one
    /// shortest arc, and the blend takes it to `to`, not a half turn about an axis chosen from
    /// `from` alone.
    #[test]
    fn slerp_near_opposite_takes_the_short_arc() {
        let from = Vec3::Y;
        for (side, to) in [(-1.0, Vec3::new(-0.02, -1.0, 0.0)), (1.0, Vec3::new(0.02, -1.0, 0.0))] {
            let to = to.normalize();
            assert!(from.dot(to) < -0.9995, "inside the near-opposite band");
            let end = slerp_direction(from, to, 1.0);
            assert!(end.abs_diff_eq(to, 1e-5), "t = 1 lands on {to}, not {end}");
            // Halfway along the short arc is the direction between them, about ±X.
            let half = slerp_direction(from, to, 0.5);
            let between = (from + to).normalize();
            assert!(half.abs_diff_eq(between, 1e-4), "halfway is {between}, not {half}");
            assert!(half.x * side > 0.99, "{to} turns toward {side} X: {half}");
            assert!(slerp_direction(from, to, 0.0).abs_diff_eq(from, 1e-6));
        }
    }

    /// Sweeps pairs across the near-opposite threshold (cos −0.9995, about 178.2°): every blend is
    /// a finite unit vector on the short arc at constant angular speed, and nothing jumps where
    /// the branches meet.
    #[test]
    fn slerp_is_continuous_across_the_near_opposite_threshold() {
        let from = Vec3::new(0.3, -0.7, 0.2).normalize();
        // A direction perpendicular to `from`, along which `to` swings away from the antipode.
        let side = from.cross(Vec3::X).normalize();
        let threshold = acos(-0.9995);
        let mut previous_half: Option<Vec3> = None;
        for step in 0..=400 {
            // Separations from 177.2° to π − 1e-4 rad, crossing the threshold.
            let separation = (threshold - 0.0175) + (PI - 1e-4 - threshold + 0.0175) * step as f32 / 400.0;
            let (s, c) = sin_cos(separation);
            let to = (from * c + side * s).normalize();
            let total = angle_between(from, to);
            for k in 0..=10 {
                let t = k as f32 / 10.0;
                let v = slerp_direction(from, to, t);
                assert!(v.is_finite() && v.is_normalized(), "{separation}, {t}: {v}");
                assert!(
                    (angle_between(from, v) - t * total).abs() < 2e-4,
                    "{separation}, {t}: {} from `from`, expected {}",
                    angle_between(from, v),
                    t * total
                );
                assert!(
                    (angle_between(v, to) - (1.0 - t) * total).abs() < 2e-4,
                    "{separation}, {t}: off the short arc"
                );
            }
            // The halfway direction moves smoothly as `to` does: no flip at the threshold.
            let half = slerp_direction(from, to, 0.5);
            if let Some(previous) = previous_half {
                assert!(angle_between(previous, half) < 1e-3, "{separation}: halfway jumped");
            }
            previous_half = Some(half);
        }
    }

    /// Exactly opposite directions, whatever their lengths, still take the axis chosen from
    /// `from` alone: rounding leaves them at most about 4e-7 of a tangent (measured over a million
    /// random pairs), well below the near-opposite turn's threshold.
    #[test]
    fn slerp_of_opposite_directions_of_any_length_is_deterministic() {
        let mut state = 0x1234_5678_u32;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0
        };
        let bits = |v: Vec3| v.to_array().map(f32::to_bits);
        for _ in 0..100_000 {
            let v = Vec3::new(next(), next(), next()) * (next() * 40.0).exp2();
            let k = (next() * 10.0).exp2();
            if v.try_normalize().is_none() {
                continue;
            }
            for t in [0.25, 0.5, 1.0] {
                let opposite = slerp_direction(v, -v * k, t);
                assert_eq!(bits(opposite), bits(slerp_direction(v, -v, t)), "{v}, {k}, {t}");
            }
        }
    }

    /// The near-opposite fix leaves every pair outside its band bit-identical: the parallel and
    /// general branches are unchanged.
    #[test]
    fn slerp_outside_the_near_opposite_band_is_unchanged() {
        /// `slerp_direction` before review FI-005, for directions at least about 1.8° from
        /// opposite.
        fn before(from: Vec3, to: Vec3, t: f32) -> Vec3 {
            let a = from.try_normalize().unwrap_or(Vec3::Y);
            let b = to.try_normalize().unwrap_or(Vec3::Y);
            let cos = a.dot(b).clamp(-1.0, 1.0);
            if cos > 0.9995 {
                return a.lerp(b, t).try_normalize().unwrap_or(a);
            }
            let angle = acos(cos);
            let sin_angle = sin(angle);
            (a * (sin((1.0 - t) * angle) / sin_angle) + b * (sin(t * angle) / sin_angle)).normalize()
        }
        // A fixed xorshift sequence, so the pairs are the same on every run.
        let mut state = 0x9e37_79b9_u32;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0
        };
        let mut checked = 0;
        while checked < 20_000 {
            let from = Vec3::new(next(), next(), next());
            let to = Vec3::new(next(), next(), next());
            let t = next() * 0.75 + 0.5;
            let (a, b) = (from.try_normalize().unwrap_or(Vec3::Y), to.try_normalize().unwrap_or(Vec3::Y));
            if a.dot(b).clamp(-1.0, 1.0) < -0.9995 {
                continue;
            }
            let (ours, theirs) = (slerp_direction(from, to, t), before(from, to, t));
            assert_eq!(
                ours.to_array().map(f32::to_bits),
                theirs.to_array().map(f32::to_bits),
                "{from}, {to}, {t}"
            );
            checked += 1;
        }
    }

    /// The additions' bit patterns: `libm` and scalar arithmetic, so they hold on every target.
    #[test]
    fn golden_bits_of_the_simulations_helpers() {
        let q = quat_from_axis_angle(Vec3::new(0.48, 0.6, 0.64), 1.1);
        let r = quat_from_rotation_y(-0.7);
        let cases: [(&str, u32, u32); 12] = [
            ("asin(0.3)", asin(0.3).to_bits(), GOLDEN_HELPERS[0]),
            ("atan(0.7)", atan(0.7).to_bits(), GOLDEN_HELPERS[1]),
            ("exp2(1.5)", exp2(1.5).to_bits(), GOLDEN_HELPERS[2]),
            ("log2(10)", log2(10.0).to_bits(), GOLDEN_HELPERS[3]),
            ("slerp.x", quat_slerp(q, r, 0.3).x.to_bits(), GOLDEN_HELPERS[4]),
            ("slerp.w", quat_slerp(q, r, 0.3).w.to_bits(), GOLDEN_HELPERS[5]),
            ("nlerp.y", quat_nlerp(q, r, 0.3).y.to_bits(), GOLDEN_HELPERS[6]),
            ("angle", quat_angle_between(q, r).to_bits(), GOLDEN_HELPERS[7]),
            ("rotate_y.x", rotate_y(Vec3::new(1.0, 2.0, 3.0), 0.9).x.to_bits(), GOLDEN_HELPERS[8]),
            ("yaw", yaw_of_quat(q).to_bits(), GOLDEN_HELPERS[9]),
            ("wrap", wrap_angle(11.0).to_bits(), GOLDEN_HELPERS[10]),
            ("between", angle_between(Vec3::X, Vec3::new(1.0, 2.0, 2.0)).to_bits(), GOLDEN_HELPERS[11]),
        ];
        for (name, bits, golden) in cases {
            assert_eq!(bits, golden, "{name}: {bits:#010x}");
        }
    }

    #[test]
    fn inverse_functions_agree_with_std() {
        let close = |a: f32, b: f32| (a - b).abs() <= 2.0 * f32::EPSILON * a.abs().max(1.0);
        for step in -20..=20 {
            let x = step as f32 / 20.0;
            assert!(close(asin(x), x.asin()), "asin({x})");
            assert!(close(atan(x * 3.0), (x * 3.0).atan()), "atan({x})");
            assert!(close(exp2(x * 5.0), (x * 5.0).exp2()), "exp2({x})");
            if step > 0 {
                assert!(close(log2(x * 7.0), (x * 7.0).log2()), "log2({x})");
            }
        }
    }

    /// A spread of unit rotations, away from the near-parallel blend and the axis singularities.
    fn rotations() -> [Quat; 5] {
        [
            Quat::IDENTITY,
            Quat::from_axis_angle(Vec3::new(1.0, 2.0, -0.5).normalize(), 0.7),
            Quat::from_axis_angle(Vec3::new(-0.3, 0.2, 0.9).normalize(), 2.4),
            Quat::from_rotation_y(-1.9),
            Quat::from_euler(glam::EulerRot::YXZ, 0.8, -0.4, 1.3),
        ]
    }

    /// Whether two quaternions are the same rotation, either sign.
    fn same_rotation(a: Quat, b: Quat, tolerance: f32) -> bool {
        a.abs_diff_eq(b, tolerance) || a.abs_diff_eq(-b, tolerance)
    }

    #[test]
    fn rotations_match_glams() {
        for angle in [-3.0, -1.2, 0.0, 0.3, 1.5, FRAC_PI_2, 2.9, PI] {
            assert!(quat_from_rotation_x(angle).abs_diff_eq(Quat::from_rotation_x(angle), 1e-6), "x {angle}");
            assert!(quat_from_rotation_y(angle).abs_diff_eq(Quat::from_rotation_y(angle), 1e-6), "y {angle}");
            assert!(quat_from_rotation_z(angle).abs_diff_eq(Quat::from_rotation_z(angle), 1e-6), "z {angle}");
            let v = Vec3::new(0.4, -1.5, 2.2);
            assert!(rotate_y(v, angle).abs_diff_eq(v.rotate_y(angle), 1e-5), "rotate_y {angle}");
            assert!(
                rotate_y(v, angle).abs_diff_eq(Quat::from_rotation_y(angle) * v, 1e-5),
                "the quat {angle}"
            );
            assert!(vec2_from_angle(angle).abs_diff_eq(Vec2::from_angle(angle), 1e-6), "vec2 {angle}");
        }
    }

    /// glam's product is `(lw·r + lx·…) + (ly·… + lz·…)`, whose only fused multiplications are by ±1 on
    /// NEON, so this grouping lands on its bits on both backends. Nothing depends on that but a cook's
    /// bytes staying put when it moved here, and an upgrade may break it: then delete the bits half.
    #[test]
    fn products_and_turns_match_glams() {
        let v = Vec3::new(0.4, -1.5, 2.2);
        for a in rotations() {
            for b in rotations() {
                assert_eq!(quat_mul(a, b).to_array().map(f32::to_bits), (a * b).to_array().map(f32::to_bits));
            }
            assert!(quat_rotate(a, v).abs_diff_eq(a * v, 1e-5), "{a}");
            assert!(same_rotation(quat_conjugate(a), a.inverse(), 0.0), "{a}");
            assert!(quat_rotate(quat_conjugate(a), quat_rotate(a, v)).abs_diff_eq(v, 1e-5), "{a}");
        }
    }

    /// The bits of what stands in for `Quat`'s arithmetic in a bake, on rotations with all four
    /// components non-zero, where a sum's order can show (a yaw or an axis turn can't tell). These are
    /// the same on every target, which CI's three operating systems hold.
    #[test]
    fn golden_bits_of_a_bakes_rotations() {
        let q = Quat::from_array(GOLDEN_FOUR[0].map(f32::from_bits));
        let r = Quat::from_array(GOLDEN_FOUR[1].map(f32::from_bits));
        assert!(q.to_array().iter().chain(&r.to_array()).all(|component| component.abs() > 0.05));
        let bits = |q: Quat| q.to_array().map(f32::to_bits);
        assert_eq!(bits(quat_mul(q, r)), GOLDEN_FOUR[2], "{:#010x?}", bits(quat_mul(q, r)));
        assert_eq!(bits(quat_mul(r, q)), GOLDEN_FOUR[3], "{:#010x?}", bits(quat_mul(r, q)));
        let unit = quat_normalize(quat_mul(q, quat_conjugate(r)));
        assert_eq!(bits(unit), GOLDEN_FOUR[4], "{:#010x?}", bits(unit));
        let turned = quat_rotate(q, Vec3::new(0.25, -1.5, 0.75)).to_array().map(f32::to_bits);
        assert_eq!(turned, GOLDEN_TURN, "{turned:#010x?}");
    }

    const GOLDEN_FOUR: [[u32; 4]; 5] = [
        // Two rotations, as bits, so no parsing or construction stands between them and the sums.
        [0x3ec2_8f5c, 0xbf0c_cccd, 0x3e4c_cccd, 0x3f3a_e148],
        [0xbe99_999a, 0x3e19_999a, 0x3f33_3333, 0x3f26_6666],
        // Worked out apart from this code too, by double rounding in Python, which IEEE single
        // precision's operations survive exactly.
        [0xbec6_24de, 0xbf12_f1aa, 0x3f08_72af, 0x3f07_ef9e],
        [0x3ee2_d0e4, 0x3d9f_be7c, 0x3f3f_be76, 0x3f07_ef9e],
        [0x3f5c_986b, 0xbe0d_3899, 0xbe88_b6ca, 0x3ed1_53e6],
    ];

    const GOLDEN_TURN: [u32; 3] = [0x3f29_1341, 0xbfcb_67a2, 0xbe2d_0136];

    #[test]
    fn slerp_matches_glams_along_the_short_arc() {
        for from in rotations() {
            for to in rotations() {
                for t in [0.0, 0.25, 0.5, 0.9, 1.0] {
                    let ours = quat_slerp(from, to, t);
                    assert!(ours.is_normalized(), "{from} {to} {t}");
                    assert!(same_rotation(ours, from.slerp(to, t), 1e-3), "{from} {to} {t}: {ours}");
                    let line = quat_nlerp(from, to, t);
                    assert!(line.is_normalized(), "{from} {to} {t}");
                    // A chord's halfway point is the arc's, and both ends meet it.
                    if t == 0.0 || t == 0.5 || t == 1.0 {
                        assert!(same_rotation(line, ours, 1e-3), "{from} {to} {t}: {line}");
                    }
                }
                // The opposite sign of one end is the same rotation, so the same path.
                assert!(same_rotation(quat_slerp(from, -to, 0.3), quat_slerp(from, to, 0.3), 1e-5));
            }
        }
    }

    #[test]
    fn slerp_of_nearly_equal_rotations_stays_finite() {
        let a = quat_from_rotation_y(0.5);
        for gap in [0.0, 1e-7, 1e-5, 1e-3, 0.03, 0.04] {
            let b = quat_from_rotation_y(0.5 + gap);
            let middle = quat_slerp(a, b, 0.5);
            assert!(middle.is_normalized());
            assert!(same_rotation(middle, quat_from_rotation_y(0.5 + gap / 2.0), 1e-4), "{gap}: {middle}");
        }
    }

    #[test]
    fn axis_angle_round_trips_and_matches_glams() {
        for q in rotations().into_iter().skip(1) {
            let (axis, angle) = quat_to_axis_angle(q);
            let (glams_axis, glams_angle) = q.to_axis_angle();
            assert!(axis.abs_diff_eq(glams_axis, 1e-5), "{q}");
            assert!((angle - glams_angle).abs() < 1e-5, "{q}");
            assert!(same_rotation(quat_from_axis_angle(axis, angle), q, 1e-5), "{q}");
        }
        assert_eq!(quat_to_axis_angle(Quat::IDENTITY), (Vec3::X, 0.0));
        // Past a half turn it reads as the shorter turn the other way.
        let far = Quat::from_xyzw(0.0, -0.8, 0.0, -0.6);
        let (axis, angle) = quat_to_axis_angle(far);
        assert!(same_rotation(quat_from_axis_angle(axis, angle), far, 1e-5));
        assert!(angle.abs() <= PI);
    }

    #[test]
    fn angles_between_rotations_and_vectors() {
        for from in rotations() {
            for to in rotations() {
                let ours = quat_angle_between(from, to);
                assert!((ours - from.angle_between(to)).abs() < 1e-3, "{from} {to}: {ours}");
                assert_eq!(ours.to_bits(), quat_angle_between(from, -to).to_bits(), "either sign");
            }
        }
        // `acos` would read 0 here; the atan2 form keeps the small angle.
        let small = quat_angle_between(Quat::IDENTITY, quat_from_rotation_y(1e-3));
        assert!((small - 1e-3).abs() < 1e-4, "{small}");

        assert_eq!(angle_between(Vec3::X, Vec3::X), 0.0);
        assert_eq!(angle_between(Vec3::X, Vec3::Y), FRAC_PI_2);
        assert_eq!(angle_between(Vec3::X, -Vec3::X), PI);
        assert_eq!(angle_between(Vec3::ZERO, Vec3::ZERO), 0.0);
        let (a, b) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(-2.0, 0.5, 4.0));
        assert!((angle_between(a * 3.0, b * 0.1) - a.angle_between(b)).abs() < 1e-5);
    }

    #[test]
    fn rotate_towards_stops_at_the_limit_or_on_the_target() {
        let (from, to) = (quat_from_rotation_y(0.0), quat_from_rotation_y(1.0));
        assert!(same_rotation(quat_rotate_towards(from, to, 0.25), quat_from_rotation_y(0.25), 1e-5));
        assert!(same_rotation(quat_rotate_towards(from, to, 2.0), to, 1e-5));
        assert!(same_rotation(quat_rotate_towards(from, to, -0.25), quat_from_rotation_y(-0.25), 1e-5));
        assert_eq!(quat_rotate_towards(from, from, 0.5), from);
    }

    #[test]
    fn yaw_conventions() {
        // The yaw's forward is what the rotation does to +Z (spec §5.4).
        for yaw in [-3.0, -1.0, 0.0, 0.4, FRAC_PI_2, 2.5] {
            let q = quat_from_rotation_y(yaw);
            assert!(direction_from_yaw(yaw).abs_diff_eq(q * Vec3::Z, 1e-6), "{yaw}");
            assert!((yaw_of_direction(direction_from_yaw(yaw)) - yaw).abs() < 1e-6, "{yaw}");
            assert!((yaw_of_quat(q) - yaw).abs() < 1e-5, "{yaw}");
            // A pitch about the character's own side doesn't move where forward points on the floor.
            let pitched = q * quat_from_rotation_x(0.2);
            assert!((yaw_of_quat(pitched) - yaw).abs() < 1e-5, "{yaw}");
        }
        assert_eq!(yaw_of_direction(Vec3::Y), 0.0);
        assert_eq!(yaw_of_direction(Vec3::ZERO), 0.0);
    }

    #[test]
    fn angles_wrap_and_turn_the_short_way() {
        let cases = [(0.0, 0.0), (1.0, 1.0), (TAU, 0.0), (-TAU, 0.0), (TAU + 1.0, 1.0), (-TAU - 1.0, -1.0)];
        for (angle, wrapped) in cases {
            assert!((wrap_angle(angle) - wrapped).abs() < 1e-5, "{angle}");
        }
        assert!(wrap_angle(3.5) < 0.0, "past a half turn is the short way back");
        assert_eq!(turn_towards(0.0, 1.0, 0.25), 0.25);
        assert_eq!(turn_towards(0.0, 1.0, 2.0), 1.0);
        // Across the seam: 3 to −3 is about 0.28 forward, not 6 back. The result stays continuous.
        let across = turn_towards(3.0, -3.0, 0.1);
        assert!((across - 3.1).abs() < 1e-5, "{across}");
    }

    #[test]
    fn vec2_angles() {
        assert_eq!(vec2_to_angle(Vec2::X), 0.0);
        assert_eq!(vec2_to_angle(Vec2::Y), FRAC_PI_2);
        assert_eq!(vec2_angle_to(Vec2::X, Vec2::Y), FRAC_PI_2);
        assert_eq!(vec2_angle_to(Vec2::Y, Vec2::X), -FRAC_PI_2);
        let (a, b) = (Vec2::new(0.3, -0.8), Vec2::new(-1.0, 0.1));
        assert!((vec2_angle_to(a, b) - a.angle_to(b)).abs() < 1e-5);
        assert!((vec2_to_angle(a) - a.to_angle()).abs() < 1e-6);
    }

    const GOLDEN_HELPERS: [u32; 12] = [
        0x3e9c_00ad,
        0x3f1c_5889,
        0x4035_04f3,
        0x4054_9a78,
        0x3e3e_5e52,
        0x3f71_7fee,
        0x3dff_f908,
        0x3fce_0332,
        0x403e_2e8b,
        0x3f4d_bb5f,
        0xbfc8_7ed8,
        0x3f9d_9014,
    ];

    const GOLDEN: [u32; 7] =
        [0x3f57_6aa4, 0x3f0a_5140, 0x3f0b_da7b, 0x402f_261b, 0x4142_eb7f, 0x4013_5d8e, 0x4000_55e0];

    #[test]
    fn quaternion_matches_glam() {
        let axis = Vec3::new(1.0, 2.0, -0.5).normalize();
        for angle in [0.0, 0.3, -1.2, PI, 2.9] {
            let ours = quat_from_axis_angle(axis, angle);
            let glams = Quat::from_axis_angle(axis, angle);
            assert!(ours.abs_diff_eq(glams, 1e-6), "{angle}: {ours} vs {glams}");
            assert!(ours.is_normalized());
        }
    }

    #[test]
    fn a_spin_over_a_step_turns_as_far_as_the_turn() {
        let from = quat_from_axis_angle(Vec3::Y, 0.3);
        let to = quat_mul(quat_from_axis_angle(Vec3::X, 0.01), from);
        let spin = spin(from, to, 0.5);
        assert!((spin - Vec3::X * 0.02).length() < 1e-4, "{spin}");
    }

    #[test]
    fn a_speed_is_held_to_the_most_there_is() {
        assert_eq!(held(Vec3::X * 3.0, 4.0), Vec3::X * 3.0);
        assert!((held(Vec3::new(3.0, 0.0, 4.0), 1.0) - Vec3::new(0.6, 0.0, 0.8)).length() < 1e-6);
        assert_eq!(held(Vec3::X * 3.0, f32::INFINITY), Vec3::X * 3.0);
        assert_eq!(held(Vec3::new(f32::NAN, 1.0, 0.0), 4.0), Vec3::ZERO);
    }
}
