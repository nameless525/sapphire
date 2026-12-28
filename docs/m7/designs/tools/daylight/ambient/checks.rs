//! Diagnostic reference and adverse controls. CPU checks are usable without a GPU.
use super::project::{Basis, Packed, RGB};
#[derive(Clone, Copy, Debug)]
pub enum Arm {
    World,
    Sun,
    Low,
    Endpoint,
    Rebased,
    Monomial,
}
pub const ARMS: [Arm; 6] = [
    Arm::World,
    Arm::Sun,
    Arm::Low,
    Arm::Endpoint,
    Arm::Rebased,
    Arm::Monomial,
];
impl Arm {
    pub fn ep(self) -> &'static str {
        match self {
            Self::World => "world_l2",
            Self::Sun => "sun_l2",
            Self::Low => "low_orders",
            Self::Endpoint => "endpoint",
            Self::Rebased => "rebased",
            Self::Monomial => "monomial",
        }
    }
    pub fn basis(self) -> Basis {
        match self {
            Self::World => Basis::World,
            Self::Sun => Basis::Sun,
            Self::Rebased => Basis::Rebased,
            Self::Monomial => Basis::Monomial,
            _ => Basis::Extended,
        }
    }
    // Independent of the modified shader basis. Recover the residuals by evaluating
    // the original polynomial and its tangent at the downward-facing normal.
    pub fn eval(self, p: &Packed, [x, y, z]: RGB, axis: [f64; 2]) -> RGB {
        let u = x * axis[0] + z * axis[1];
        std::array::from_fn(|i| {
            let mut coeff: [f64; 9] = std::array::from_fn(|j| p[9 * i + j] as f64);
            // Invert the host transforms to evaluate the old form independently.
            if matches!(self, Self::Rebased) {
                coeff[0] += coeff[2] - coeff[4];
                coeff[1] += coeff[5];
                coeff[3] -= coeff[8];
                coeff[4] -= coeff[6];
                coeff[5] -= coeff[7];
            }
            if matches!(self, Self::Rebased | Self::Monomial) {
                coeff[8] /= 14.;
                coeff[7] /= 7.;
                coeff[6] = (coeff[6] - 7. * coeff[8]) / 4.375;
                coeff[0] -= 0.375 * coeff[6] + coeff[8];
                coeff[3] += 2. * coeff[8];
                coeff[4] += 3.75 * coeff[6] + 8. * coeff[8];
                coeff[5] += 3. * coeff[7];
            }
            let c = |j: usize| coeff[j];
            if matches!(self, Self::World) {
                return c(0)
                    + c(1) * x
                    + c(2) * y
                    + c(3) * z
                    + c(4) * x * x
                    + c(5) * y * y
                    + c(6) * x * y
                    + c(7) * x * z
                    + c(8) * y * z;
            }
            let t = y * y;
            let mut a = c(0) + c(1) * u + c(2) * y + c(3) * u * u + c(4) * t + c(5) * u * y;
            if matches!(self, Self::Sun) {
                return a;
            }
            a += c(6) * (3. - 30. * t + 35. * t * t) / 8.
                + c(7) * u * y * (7. * t - 3.)
                + c(8) * (2. * u * u + t - 1.) * (7. * t - 1.);
            if matches!(self, Self::Endpoint | Self::Rebased) {
                let e = c(0) - c(2) + c(4) + c(6);
                let g = c(1) - c(5) - 4. * c(7);
                let f = t * (-35. + 315. * t - 693. * t * t + 429. * t * t * t) / 16.;
                let h = y * t.powi(16) * (1295. - 3034. * t + 1763. * t * t) / 24.;
                a += -e * f + g * u * h;
            }
            a
        })
    }
}
