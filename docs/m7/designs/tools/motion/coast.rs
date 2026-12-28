//! Scalar blend parameters, once per actor. See coast.md for the rounding
//! argument and exhaustive sweeps. The trig path stays out of this module.

/// Former cubic approximation, retained as a control for existing callers.
/// Subtracting this from one loses the coast near zero.
#[inline]
pub fn fast_negexp(x: f32) -> f32 {
    let xc = x.max(0.0);
    let xc2 = xc * xc;
    1.0 / (1.0 + xc + 0.48 * xc2 + 0.235 * xc2 * xc)
}

/// Integrate exp(-y*s) from 0 to t. At fixed damping, every operation on
/// elapsed time preserves order, except the two reciprocals which reverse it.
#[inline]
pub fn holden_extrap_dt(y_damp: f32, t_elapsed: f32) -> f32 {
    let t = f64::from(t_elapsed.max(0.0));
    if t == 0.0 {
        return 0.0;
    }
    let y = f64::from(y_damp.max(1e-6));
    let z = (y * t).min(32.0) * (1.0 / 128.0);
    // r approximates exp(z) - 1 directly, with z in (0, 1/4].
    let mut p = 1.0 / 362880.0;
    p = 1.0 / 40320.0 + z * p;
    p = 1.0 / 5040.0 + z * p;
    p = 1.0 / 720.0 + z * p;
    p = 1.0 / 120.0 + z * p;
    p = 1.0 / 24.0 + z * p;
    p = 1.0 / 6.0 + z * p;
    p = 0.5 + z * p;
    let mut r = z * (1.0 + z * p);
    for _ in 0..7 {
        r *= 2.0 + r;
    }
    // Even the smallest positive f32 time yields r > 0 in f64.
    (1.0 / (y + y / r)) as f32
}

/// Finite-support C2 quintic. Evaluate the smaller tail without subtraction
/// from one. The upper half uses symmetry before narrowing to f32.
#[inline]
pub fn quintic_fade(u: f32) -> f32 {
    if u <= 0.0 {
        return 0.0;
    }
    if u >= 1.0 {
        return 1.0;
    }
    let u = f64::from(u);
    let s = if u <= 0.5 { u } else { 1.0 - u };
    let tail = s * s * s * (10.0 + s * (6.0 * s - 15.0));
    (if u <= 0.5 { tail } else { 1.0 - tail }) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn former_coast(y: f32, t: f32) -> f32 {
        let x = t * y;
        if x < 1e-3 {
            t
        } else {
            (1.0 - fast_negexp(x)) / y
        }
    }

    fn former_fade(u: f32) -> f32 {
        let v = 1.0 - u;
        1.0 - v * v * v * (1.0 + 3.0 * u + 6.0 * u * u)
    }

    #[test]
    fn adjacent_times_straddle_the_old_reversal() {
        let a = f32::from_bits(0x3a83_126e);
        let b = f32::from_bits(a.to_bits() + 1);
        assert!(former_coast(1.0, a) > former_coast(1.0, b));
        assert!(holden_extrap_dt(1.0, a) < holden_extrap_dt(1.0, b));
        let c = f32::from_bits(0x3506_37bd);
        assert!(former_fade(c) < 0.0);
        assert!(quintic_fade(c) > 0.0);
        let d = f32::from_bits(0x3ec0_0000);
        let e = f32::from_bits(d.to_bits() + 1);
        assert!(former_fade(d) > former_fade(e));
        assert!(quintic_fade(d) < quintic_fade(e));
    }

    #[test]
    fn old_curve_misses_two_degrees_before_fade() {
        // Test-only f64 oracle. No libm dependency in the kernel.
        let angle = -180.0 * (-2.0_f64).exp_m1();
        let error = |dt: f32| (1440.0 * f64::from(dt) - angle).abs();
        assert!(error(former_coast(8.0, 0.25)) > 2.0);
        assert!(error(holden_extrap_dt(8.0, 0.25)) < 0.00001);
    }

    #[test]
    fn coast_ulps_across_rate_and_time_exponents() {
        let rates = [
            0.0,
            1e-6,
            0.001,
            0.27,
            1.0,
            8.0,
            11.7,
            42.0,
            1e5,
            1e16,
            f32::MAX,
        ];
        for rate in rates {
            let y = f64::from(rate.max(1e-6));
            let mut prev = 0.0;
            for bits in (1..0x7f80_0000).step_by(65537).chain([0x7f7f_ffff]) {
                let t = f32::from_bits(bits);
                let dt = holden_extrap_dt(rate, t);
                let expected = (-(-y * f64::from(t)).exp_m1() / y) as f32;
                assert!(dt.to_bits().abs_diff(expected.to_bits()) <= 1, "{rate} {t}");
                assert!(prev <= dt && dt <= t && dt <= (1.0 / y) as f32);
                prev = dt;
            }
        }
    }

    #[test]
    fn clamped_ends_and_adjacent_time_pairs() {
        for zero in [-1.0, -0.0, 0.0] {
            assert_eq!(quintic_fade(zero).to_bits(), 0);
            assert_eq!(holden_extrap_dt(8.0, zero).to_bits(), 0);
        }
        for mid in [1e-6_f32, 0.001, 0.375, 0.5, 1.0, 2.0, 32.0] {
            let mut last = (0.0, 0.0);
            for bits in mid.to_bits() - 4096..=mid.to_bits() + 4096 {
                let t = f32::from_bits(bits);
                let pair = (holden_extrap_dt(1.0, t), quintic_fade(t));
                assert!(last.0 <= pair.0 && last.1 <= pair.1);
                assert!(pair.0 <= 1.0 && pair.1 <= 1.0);
                last = pair;
            }
        }
    }
}
