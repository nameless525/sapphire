//! Independent accumulation reference used for both weather and stage tests.
use super::tod::weather::{ShareKey, TemperatureKey, WeatherState};
use sapphire_look::Weather;

pub(super) fn shares_of(weather: Weather) -> [f64; 5] {
    [weather.wetness, weather.puddles, weather.snow, weather.sand, weather.ice].map(f64::from)
}

/// The CPU reference: the shares' differential equations written out again from the module docs, each
/// share's rate `(target - share) / τ`, integrated by fourth-order Runge-Kutta in steps of 5 ms. It shares
/// no code with the integrator: not its couplings, its drying or its closed form.
pub(super) struct Reference {
    pub(super) shares: [f64; 5],
}

impl Reference {
    fn rates(state: Option<&WeatherState>, shares: [f64; 5]) -> [f64; 5] {
        let key = state.and_then(|state| state.accumulation).unwrap_or_default();
        let pair = |share: Option<ShareKey>| {
            share.map_or((0.0, 0.0), |share| (f64::from(share.target), f64::from(share.rise)))
        };
        let (mut wet, mut puddles, mut snow, sand, mut ice) =
            (pair(key.wetness), pair(key.puddles), pair(key.snow), pair(key.sand), pair(key.ice));
        let temperature = state.and_then(|state| state.temperature).unwrap_or(TemperatureKey::Mild);
        let freezing = temperature == TemperatureKey::Freezing;
        if matches!(temperature, TemperatureKey::Warm | TemperatureKey::Mild) {
            if snow.0 > wet.0 {
                wet = snow;
            }
            snow = (0.0, 0.0);
        }
        if freezing {
            for water in [wet, puddles] {
                if water.0 > ice.0 {
                    ice = water;
                }
            }
            (wet, puddles) = ((0.0, 0.0), (0.0, 0.0));
        }
        if shares[2] > 0.5 {
            puddles = (0.0, 0.0);
        }
        let sand_drying = if wet.0 > 0.0 { wet.1.min(1_800.0) } else { 1_800.0 };
        let targets = [wet, puddles, snow, sand, ice];
        let drying = [180.0, 900.0, 1_200.0, sand_drying, 900.0];
        std::array::from_fn(|share| {
            let ((target, rise), now) = (targets[share], shares[share]);
            if target > now {
                (target - now) / rise
            } else if target < now && !(freezing && (share == 2 || share == 4)) {
                (target - now) / drying[share]
            } else {
                0.0
            }
        })
    }

    pub(super) fn advance(&mut self, state: Option<&WeatherState>, seconds: f64) {
        let steps = (seconds / 0.005).round().max(1.0) as u32;
        let h = seconds / f64::from(steps);
        let add = |a: [f64; 5], b: [f64; 5], scale: f64| -> [f64; 5] {
            std::array::from_fn(|i| a[i] + b[i] * scale)
        };
        for _ in 0..steps {
            let s = self.shares;
            let k1 = Self::rates(state, s);
            let k2 = Self::rates(state, add(s, k1, h / 2.0));
            let k3 = Self::rates(state, add(s, k2, h / 2.0));
            let k4 = Self::rates(state, add(s, k3, h));
            self.shares =
                std::array::from_fn(|i| s[i] + h / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]));
        }
    }
}
