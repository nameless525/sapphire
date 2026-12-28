//! O2. Preflight once per parameter set. With h=y*dt and a=y*(x-goal),
//! one critical step maps (a,v) by e * [[1+h,h],[-h,1-h]]. Its largest
//! singular value is e*(sqrt(1+h²)+h), since the two squared singular
//! values before decay are 1+2h² ± 2h*sqrt(1+h²). Holden's rational
//! approximation alone can exceed unit gain at small h. Limit its gain
//! on asymmetric channels. Symmetric channels keep the prior response.

use super::{det_sqrt_f64, fast_negexp};

/// x and goal must each be bounded by max_position, and |v| by max_speed.
/// Reject a parameter set if any intermediate in the scalar order can
/// overflow. This does not advance the channel or change a live binding.
pub(super) fn coefficients(
    dt: f32,
    rise: f32,
    fall: f32,
    max_position: f32,
    max_speed: f32,
) -> Option<[f32; 2]> {
    if ![dt, max_position, max_speed]
        .iter()
        .all(|x| x.is_finite() && *x >= 0.0)
    {
        return None;
    }
    let prepare = |y: f32| {
        if !(y.is_finite() && y > 0.0) {
            return None;
        }
        if dt == 0.0 {
            return Some(1.0);
        }
        let j0 = max_position * 2.0;
        let j1 = max_speed + j0 * y;
        let h = y * dt;
        let e = fast_negexp(h);
        if !(max_position + (j0 + j1 * dt)).is_finite()
            || !(max_speed + (j1 * y) * dt).is_finite()
            || !(e > 0.0)
        {
            return None;
        }
        if rise == fall {
            return Some(e);
        }
        // Bound the rounded h actually used for the coefficient. The
        // recurrence itself rounds at each f32 operation, so there is a
        // separate finite-precision error in addition to this real bound.
        let h = f64::from(h);
        let bound = 1.0 / (det_sqrt_f64(1.0 + h * h) + h);
        if f64::from(e) <= bound {
            return Some(e);
        }
        let rounded = bound as f32;
        let above = u32::from(f64::from(rounded) > bound);
        Some(f32::from_bits(rounded.to_bits() - above))
    };
    Some([prepare(rise)?, prepare(fall)?])
}

#[cfg(test)]
mod tests {
    use super::super::{det_negexp_f32, o2_holden_step_asymmetric as step, Rng};
    use super::*;

    #[test]
    fn crossing_start_exact_landing_and_subnormal_product_stop_on_the_positive_tick() {
        let dt = 1.0 / 60.0;
        let [rise, fall] = coefficients(dt, 16.0, 8.0, 1.0, 60.0).unwrap();
        for (x, v) in [
            (0.5, 60.0),
            (0.5, -60.0),
            (0.0, 38.0),
            (1.0, -34.0),
            (0.0, 60.0),
            (1.0, -60.0),
        ] {
            for [r, f] in [
                [rise, fall],
                [det_negexp_f32(16.0 * dt), det_negexp_f32(8.0 * dt)],
            ] {
                let landed = step(x, v, 0.5, dt, 16.0, r, 8.0, f);
                assert_eq!(landed, (0.5, 0.0));
                assert_eq!(step(landed.0, landed.1, 0.5, dt, 16.0, r, 8.0, f), landed);
            }
        }
        // Both factors are normal. Their product rounds to negative zero.
        let goal = 1e-30f32;
        let raw = 64.0 * 1e-30f32;
        assert_eq!((-goal) * (raw - goal), 0.0);
        assert_eq!(
            step(0.0, 64.0, goal, 1e-30, 16.0, 1.0, 8.0, 1.0),
            (goal, 0.0)
        );
    }

    #[test]
    fn redraw_preserves_bits_bad_parameters_fail_and_symmetric_motion_is_unchanged() {
        for dt in [0.0f32, -0.0, -0.1, f32::NAN, f32::INFINITY] {
            let (x, v) = step(-0.0, -0.0, 1.0 / 4096.0, dt, 16.0, 1.0, 8.0, 1.0);
            assert_eq!([x.to_bits(), v.to_bits()], [(-0.0f32).to_bits(); 2]);
            assert_eq!(step(0.5, 60.0, 0.5, dt, 16.0, 1.0, 8.0, 1.0), (0.5, 60.0));
            assert_eq!(coefficients(dt, 16.0, 8.0, 1.0, 60.0).is_some(), dt == 0.0);
        }
        let dt = 1.0 / 60.0;
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY, 1e20, f32::MAX] {
            assert_eq!(coefficients(dt, 16.0, bad, 1.0, 60.0), None);
        }
        let y = 3.0f32;
        let e = fast_negexp(y * dt);
        assert_eq!(coefficients(dt, y, y, 1.0, 60.0), Some([e, e]));
        let (x, v) = step(0.5, 1.0, 0.5, dt, y, e, y, e);
        assert_eq!((x, v), (0.5 + e * dt, e * (1.0 - y * dt)));
        let next = f32::from_bits(y.to_bits() + 1);
        let [r, f] = coefficients(dt, y, next, 1.0, 60.0).unwrap();
        assert_eq!(step(0.5, 1.0, 0.5, dt, y, r, next, f), (0.5, 0.0));
    }

    #[test]
    fn a_small_step_can_add_energy_without_the_singular_value_limit() {
        let (dt, y) = (1.0 / 60.0, 3.0f32);
        let h = y * dt;
        let literal = fast_negexp(h);
        let [safe, other] = coefficients(dt, y, 4.0, 1.0, 60.0).unwrap();
        let (x, v) = (-0.5, -0.0374766);
        let energy = |(x, v): (f32, f32)| f64::from(y * x).powi(2) + f64::from(v).powi(2);
        let before = energy((x, v));
        let update = |e| energy(step(x, v, 0.0, dt, y, e, 4.0, other));
        assert!(update(literal) > before * 1.00003);
        assert!(safe < literal);
        assert!(update(safe) <= before * (1.0 + 3e-7));
    }

    #[test]
    fn asymmetric_channels_contract_up_to_rounding_and_never_change_sides() {
        let mut rng = Rng::new(0x9422);
        for _ in 0..20000 {
            let rise = rng.f32_range(0.01, 240.0);
            let fall = rng.f32_range(0.01, 120.0);
            let dt = 1.0 / 60.0;
            let [r, f] = coefficients(dt, rise, fall, 1.0, 60.0).unwrap();
            let x = rng.f32_range(-1.0, 1.0);
            let v = rng.f32_range(-60.0, 60.0);
            let y = if x < 0.0 { rise } else { fall };
            let (nx, nv) = step(x, v, 0.0, dt, rise, r, fall, f);
            let energy =
                |x: f32, v: f32| (f64::from(y) * f64::from(x)).powi(2) + f64::from(v).powi(2);
            assert!(energy(nx, nv) <= energy(x, v) * (1.0 + 2e-6));
            assert!((x < 0.0 && nx < 0.0) || (x > 0.0 && nx > 0.0) || (nx, nv) == (0.0, 0.0));
        }
    }

    #[test]
    fn sleep_requires_both_strict_inequalities_and_positive_time() {
        let dt = 1.0 / 60.0;
        let [r, f] = coefficients(dt, 16.0, 8.0, 1.0, 60.0).unwrap();
        let tick = |x, v| step(x, v, 0.0, dt, 16.0, r, 8.0, f);
        let p = 1.0 / 2048.0f32;
        let v = 1.0 / 64.0f32;
        let below = |x: f32| f32::from_bits(x.to_bits() - 1);
        assert_eq!(tick(below(p), below(v)), (0.0, 0.0));
        assert_ne!(tick(p, below(v)), (0.0, 0.0));
        assert_ne!(tick(below(p), v), (0.0, 0.0));
        let (x, v) = step(0.0, 60.0, -0.0, dt, 16.0, r, 8.0, f);
        assert_eq!([x.to_bits(), v.to_bits()], [0, 0]);
    }
}
