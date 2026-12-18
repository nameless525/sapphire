//! The waves on water (M6 H1a; spec §5.21): the one wave model every reader of a water surface's motion takes,
//! the renderer's water shader (`waves.wgsl`, which mirrors [`ResolvedWaves`] operation for operation) and the
//! CPU's twin of it, which a swimmer's rendered bob reads (A19) and floaters (H5), the ocean's grid (H1b), its
//! shore waves (H2) and the water editor (H7) will.
//!
//! - **A wave set** ([`WaveSet`]): at most [`MAX_WAVES`] Gerstner waves, each a heading, a wavelength, an
//!   amplitude and a steepness, moving at the deep-water speed for its length (`√(g λ / 2π)`) unless it names its
//!   own; and at most [`MAX_DETAILS`] detail normals, short plane waves that bend the surface's normal and move
//!   nothing. **Validation** ([`WaveSet::new`]) holds that no crest folds over: each amplitude is at most a
//!   fourteenth of its wavelength (a Stokes wave's steepest), at most [`MAX_AMPLITUDE`], and the Gerstner waves'
//!   `steepness × number × amplitude` (number `2π / λ`) add to at most 1, where the surface would loop. A refusal
//!   names the field and the number that broke it.
//! - **Resolved** ([`WaveSet::resolve`], [`ResolvedWaves`]): what the GPU reads, byte for byte, and what the twin
//!   samples, so the two differ only in the last bits of their `sin` and `cos`. Each wave's speed becomes whole
//!   cycles in [`WAVE_PERIOD`] (the shaders' clock's, which wraps an hour), so the wrap never jumps, and both
//!   reduce a phase to a cycle with `fract` before the `sin`, so an hour-old clock keeps its precision.
//! - **The sea's state** ([`SeaState`]): a body's set as authored is its storm's, and the weather's sea share (0
//!   calm, 1 a storm's, `WeatherFrame::sea`) scales each wave's amplitude and steepness by the share, wavelengths
//!   and speeds held: the surface is the same sum of the same waves at any share, flat at 0. A tier draws its first
//!   few waves (`WaterSettings::waves`), and the twin then sums those alone.
//!
//! **The surface** is Gerstner's: the point at rest at `p` (world X and Z) moves to
//! `p + Σ Q A D cos θ` across and `Σ A sin θ` up, `θ = 2π (D·p / λ − f t)`, so points crowd into the crests. Its
//! slope (rise per metre along world X and Z) is the height's gradient over `p` carried through that move's
//! Jacobian, exactly, plus the detail normals' `Σ k a D cos θ`. A point of the world is reached from its rest by a
//! few Newton steps ([`ResolvedWaves::height`]). Nothing here enters the simulation: its water is flat.
//!
//! **At the sea's coast** (M6 H2): shore waves and swash from the sea's info texture, a train of
//! breakers running in along the shore distance's gradient as the bed shoals, and the waterline's band rising up
//! the sand and back; the twin samples the same texture as the grid does ([`ShoreMap`],
//! [`ResolvedWaves::height_at_coast`]).

mod coast;

pub use coast::*;

use std::f32::consts::TAU;

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};

/// The most Gerstner waves a set holds and the GPU sums (`waves.wgsl`'s `WAVES_MAX`).
pub const MAX_WAVES: usize = 4;

/// The most detail normals a set holds (`waves.wgsl`'s `WAVES_DETAILS`).
pub const MAX_DETAILS: usize = 2;

/// The most one authored wave may rise, metres (m6-plan §3, "Water beyond the lake"). It bounds each wave alone,
/// not a set: a set's sum, the most its surface rises and a swimmer's drawn bob reaches against the simulation's
/// flat surface ([`ResolvedWaves::max_amplitude`]), can be [`MAX_WAVES`] times it, 1.4 m.
pub const MAX_AMPLITUDE: f32 = 0.35;

/// The most a wave's amplitude may be of its wavelength: a fourteenth, a Stokes wave's steepest (a height of a
/// seventh of its length).
pub const MAX_STEEPNESS_RATIO: f32 = 1.0 / 14.0;

/// The pull of gravity in the deep-water speed, metres a second squared.
pub const GRAVITY: f32 = 9.81;

/// The clock's period, seconds: the shaders' clock wraps to it (`material::SHADER_TIME_PERIOD`), and every wave
/// runs a whole number of cycles in it (`waves.wgsl`'s `WAVES_PERIOD`).
pub const WAVE_PERIOD: f32 = 3600.0;

/// What the Jacobian's determinant is held above where crests near a fold, so the slope there stays finite
/// (`waves.wgsl`'s `WAVES_FOLD_FLOOR`).
pub const FOLD_FLOOR: f32 = 0.02;

/// How many Newton steps find the rest point under a point of the world ([`ResolvedWaves::height`]).
pub const HEIGHT_STEPS: usize = 4;

/// How many times a Newton step that would miss by more is halved ([`ResolvedWaves::height`]): near the fold limit
/// a full step overshoots, and a set at Σ Q·k·A = 0.99 would miss by a metre undamped.
pub const HEIGHT_HALVINGS: usize = 4;

/// One Gerstner wave as authored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wave {
    /// The way it travels across the world, (x, z): any length but zero.
    pub direction: [f32; 2],
    /// Crest to crest, metres, above 0.
    pub wavelength: f32,
    /// How far it rises over rest, metres: at most a fourteenth of its wavelength and [`MAX_AMPLITUDE`].
    pub amplitude: f32,
    /// How sharp its crests are, 0 (a sine) to 1.
    pub steepness: f32,
    /// How fast it travels, metres a second: none for the deep-water speed for its length.
    pub speed: Option<f32>,
}

/// One detail normal as authored: a short plane wave that bends the surface's normal and moves nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DetailNormal {
    /// The way it travels across the world, (x, z): any length but zero.
    pub direction: [f32; 2],
    /// Crest to crest, metres, above 0.
    pub wavelength: f32,
    /// The height its slope is drawn from, metres: at most a fourteenth of its wavelength.
    pub amplitude: f32,
    /// How fast it travels, metres a second: none for the deep-water speed for its length.
    pub speed: Option<f32>,
}

/// A wave set refused: the field (`waves[1].amplitude`, `waves` for the waves' sum), what is wrong and the number
/// that broke it.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveError {
    pub field: String,
    pub reason: &'static str,
    pub value: f32,
}

impl std::fmt::Display for WaveError {
    /// The documents' convention: the field's path in backticks first (M6 T6), then the rule, then the number.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "`{}` {} ({})", self.field, self.reason, self.value)
    }
}

impl std::error::Error for WaveError {}

/// A validated set of waves ([`WaveSet::new`]): its storm's, which the sea's share scales ([`SeaState`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaveSet {
    waves: [Wave; MAX_WAVES],
    wave_count: usize,
    details: [DetailNormal; MAX_DETAILS],
    detail_count: usize,
}

impl Default for Wave {
    fn default() -> Self {
        Self { direction: [1.0, 0.0], wavelength: 1.0, amplitude: 0.0, steepness: 0.0, speed: None }
    }
}

impl Default for DetailNormal {
    fn default() -> Self {
        Self { direction: [1.0, 0.0], wavelength: 1.0, amplitude: 0.0, speed: None }
    }
}

impl WaveSet {
    /// No waves: flat water.
    pub const FLAT: Self = Self {
        waves: [Wave { direction: [1.0, 0.0], wavelength: 1.0, amplitude: 0.0, steepness: 0.0, speed: None };
            MAX_WAVES],
        wave_count: 0,
        details: [DetailNormal { direction: [1.0, 0.0], wavelength: 1.0, amplitude: 0.0, speed: None };
            MAX_DETAILS],
        detail_count: 0,
    };

    /// `waves` and `details` checked (see the [module docs](self)), or the first field that breaks a rule.
    pub fn new(waves: &[Wave], details: &[DetailNormal]) -> Result<Self, WaveError> {
        let refuse = |field: String, reason, value: f32| Err(WaveError { field, reason, value });
        if waves.len() > MAX_WAVES {
            return refuse("waves".into(), "holds at most 4 waves", waves.len() as f32);
        }
        if details.len() > MAX_DETAILS {
            return refuse("details".into(), "holds at most 2 detail normals", details.len() as f32);
        }
        let mut fold = 0.0;
        for (index, wave) in waves.iter().enumerate() {
            let field = |name: &str| format!("waves[{index}].{name}");
            check_shape(&field, wave.direction, wave.wavelength, wave.amplitude, wave.speed)?;
            if !(0.0..=1.0).contains(&wave.steepness) {
                return refuse(field("steepness"), "must be 0 to 1", wave.steepness);
            }
            fold += wave.steepness * number(wave.wavelength) * wave.amplitude;
        }
        if fold > 1.0 {
            return refuse(
                "waves".into(),
                "fold: their steepness × number × amplitude must add to at most 1",
                fold,
            );
        }
        for (index, detail) in details.iter().enumerate() {
            let field = |name: &str| format!("details[{index}].{name}");
            check_shape(&field, detail.direction, detail.wavelength, detail.amplitude, detail.speed)?;
        }
        let mut set = Self::FLAT;
        set.waves[..waves.len()].copy_from_slice(waves);
        set.wave_count = waves.len();
        set.details[..details.len()].copy_from_slice(details);
        set.detail_count = details.len();
        Ok(set)
    }

    /// The Gerstner waves, in the order authored: a tier that draws fewer draws the first.
    #[must_use]
    pub fn waves(&self) -> &[Wave] {
        &self.waves[..self.wave_count]
    }

    #[must_use]
    pub fn details(&self) -> &[DetailNormal] {
        &self.details[..self.detail_count]
    }

    /// The set as the GPU reads it and the twin samples it, at a storm's share.
    #[must_use]
    pub fn resolve(&self) -> ResolvedWaves {
        let mut resolved = ResolvedWaves::zeroed();
        for (index, wave) in self.waves().iter().enumerate() {
            let number = number(wave.wavelength);
            resolved.travel[index] = travel(wave.direction, wave.wavelength, wave.speed);
            let reach = wave.steepness * wave.amplitude;
            resolved.shape[index] = [wave.amplitude, reach, reach * number, number * wave.amplitude];
        }
        for (index, detail) in self.details().iter().enumerate() {
            resolved.detail_travel[index] = travel(detail.direction, detail.wavelength, detail.speed);
            resolved.detail_slope[index] = number(detail.wavelength) * detail.amplitude;
        }
        resolved.live = [self.wave_count as u32, self.detail_count as u32, 0, 0];
        resolved
    }
}

/// A wave's or a detail normal's heading, length, amplitude and speed checked.
fn check_shape(
    field: &dyn Fn(&str) -> String,
    direction: [f32; 2],
    wavelength: f32,
    amplitude: f32,
    speed: Option<f32>,
) -> Result<(), WaveError> {
    let refuse = |name: &str, reason, value: f32| Err(WaveError { field: field(name), reason, value });
    let length = Vec2::from(direction).length();
    if !length.is_finite() || length <= 1e-6 {
        return refuse("direction", "must be finite and not zero", length);
    }
    if !wavelength.is_finite() || wavelength <= 0.0 || !number(wavelength).is_finite() {
        return refuse("wavelength", "must be positive and finite with a finite wave number", wavelength);
    }
    if !amplitude.is_finite() || amplitude < 0.0 {
        return refuse("amplitude", "must be finite and 0 or more", amplitude);
    }
    if amplitude > MAX_AMPLITUDE {
        return refuse("amplitude", "must be at most 0.35 m", amplitude);
    }
    if amplitude > wavelength * MAX_STEEPNESS_RATIO {
        return refuse("amplitude", "must be at most a fourteenth of its wavelength", amplitude);
    }
    if let Some(speed) = speed
        && (!speed.is_finite() || speed <= 0.0)
    {
        return refuse("speed", "must be finite and above 0", speed);
    }
    if !travel(direction, wavelength, speed)[3].is_finite() {
        return refuse("speed", "must give a finite number of cycles per period", speed.unwrap_or_default());
    }
    Ok(())
}

/// The wave number of `wavelength`: radians a metre.
fn number(wavelength: f32) -> f32 {
    TAU / wavelength
}

/// A wave's travel as [`ResolvedWaves::travel`] holds it: its unit heading, its cycles a metre, and its cycles in
/// [`WAVE_PERIOD`] at `speed` (the deep-water speed without one), whole.
fn travel(direction: [f32; 2], wavelength: f32, speed: Option<f32>) -> [f32; 4] {
    let heading = Vec2::from(direction).normalize();
    let speed = speed.unwrap_or_else(|| {
        let squared = GRAVITY * wavelength / TAU;
        if squared.is_finite() {
            squared.sqrt()
        } else {
            // Widen only the overflowing product to preserve ordinary waves' cycle rounding.
            (f64::from(GRAVITY) * f64::from(wavelength) / f64::from(TAU)).sqrt() as f32
        }
    });
    let cycles = (speed / wavelength * WAVE_PERIOD).round_ties_even();
    [heading.x, heading.y, 1.0 / wavelength, cycles]
}

/// A wave set resolved: what the GPU reads (`waves.wgsl`'s `Waves`, std140, 192 bytes) and what the twin samples,
/// at one sea state and tier ([`SeaState::waves`]). Zeroed, it is flat water.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct ResolvedWaves {
    /// Each Gerstner wave's travel: xy its heading (x, z), unit; z its cycles a metre; w its whole cycles in
    /// [`WAVE_PERIOD`].
    pub travel: [[f32; 4]; MAX_WAVES],
    /// Each wave's shape: x its amplitude `A`; y its reach across, `Q A`; z its share of a fold, `Q k A`; w its peak
    /// slope, `k A`.
    pub shape: [[f32; 4]; MAX_WAVES],
    /// Each detail normal's travel, as the waves'.
    pub detail_travel: [[f32; 4]; MAX_DETAILS],
    /// Each detail normal's peak slope, `k a`, in x and y; z, w 0.
    pub detail_slope: [f32; 4],
    /// x: the Gerstner waves summed; y: the detail normals; z, w: 0.
    pub live: [u32; 4],
}

impl Default for ResolvedWaves {
    fn default() -> Self {
        Self::zeroed()
    }
}

/// `x`'s fraction, as WGSL's `fract`: `x - floor(x)`, 0 to 1.
fn fract(x: f32) -> f32 {
    x - x.floor()
}

/// A wave's phase at rest point `rest` at `time` (the shaders' clock, seconds), radians, 0 to 2π
/// (`waves.wgsl`'s `waves_phase`).
fn phase(travel: [f32; 4], rest: Vec2, time: f32) -> f32 {
    let cycles = fract(travel[3] * (time / WAVE_PERIOD));
    TAU * fract((travel[0] * rest.x + travel[1] * rest.y) * travel[2] - cycles)
}

impl ResolvedWaves {
    /// How many Gerstner waves are summed.
    #[must_use]
    pub fn wave_count(&self) -> usize {
        (self.live[0] as usize).min(MAX_WAVES)
    }

    /// How many detail normals are summed.
    #[must_use]
    pub fn detail_count(&self) -> usize {
        (self.live[1] as usize).min(MAX_DETAILS)
    }

    /// Whether the surface moves or bends at all.
    #[must_use]
    pub fn is_flat(&self) -> bool {
        self.wave_count() == 0 && self.detail_count() == 0
    }

    /// The most the surface rises or falls from rest, metres: the amplitudes' sum.
    #[must_use]
    pub fn max_amplitude(&self) -> f32 {
        self.shape[..self.wave_count()].iter().map(|shape| shape[0]).sum()
    }

    /// The most a point moves across, metres: the reaches' sum.
    #[must_use]
    pub fn max_reach(&self) -> f32 {
        self.shape[..self.wave_count()].iter().map(|shape| shape[1]).sum()
    }

    /// How far the point at rest at `rest` (world X and Z) moves at `time` (the shaders' clock, seconds): across
    /// in x and z, up in y (`waves.wgsl`'s `waves_displacement`).
    #[must_use]
    pub fn displacement(&self, rest: Vec2, time: f32) -> Vec3 {
        let mut moved = Vec3::ZERO;
        for (travel, shape) in self.travel.iter().zip(&self.shape).take(self.wave_count()) {
            let (sin, cos) = phase(*travel, rest, time).sin_cos();
            moved.x += travel[0] * shape[1] * cos;
            moved.z += travel[1] * shape[1] * cos;
            moved.y += shape[0] * sin;
        }
        moved
    }

    /// The surface's slope (rise per metre along world X and Z) where the point at rest at `rest` has moved to at
    /// `time`, detail normals included (`waves.wgsl`'s `waves_slope`).
    #[must_use]
    pub fn slope(&self, rest: Vec2, time: f32) -> Vec2 {
        let (gradient, jacobian) = self.gradient(rest, time);
        let mut slope = solve(jacobian, gradient);
        for (travel, peak) in self.detail_travel.iter().zip(self.detail_slope).take(self.detail_count()) {
            let cos = phase(*travel, rest, time).cos();
            slope += Vec2::new(travel[0], travel[1]) * (peak * cos);
        }
        slope
    }

    /// The height's gradient over the rest point, and the move's Jacobian (symmetric: xx, xz, zz).
    fn gradient(&self, rest: Vec2, time: f32) -> (Vec2, [f32; 3]) {
        let mut gradient = Vec2::ZERO;
        let mut jacobian = [1.0, 0.0, 1.0];
        for (travel, shape) in self.travel.iter().zip(&self.shape).take(self.wave_count()) {
            let (sin, cos) = phase(*travel, rest, time).sin_cos();
            let heading = Vec2::new(travel[0], travel[1]);
            gradient += heading * (shape[3] * cos);
            let fold = shape[2] * sin;
            jacobian[0] -= fold * heading.x * heading.x;
            jacobian[1] -= fold * heading.x * heading.y;
            jacobian[2] -= fold * heading.y * heading.y;
        }
        (gradient, jacobian)
    }

    /// The surface's height over rest at the point of the world `ground` (X and Z) at `time`: the height of the
    /// rest point that moves there, found by [`HEIGHT_STEPS`] Newton steps from `ground` itself, each halved up to
    /// [`HEIGHT_HALVINGS`] times while it would miss by more than the last.
    #[must_use]
    pub fn height(&self, ground: Vec2, time: f32) -> f32 {
        if self.wave_count() == 0 {
            return 0.0;
        }
        self.displacement(self.rest_under(ground, time), time).y
    }

    /// The surface's height over rest and its slope (rise per metre along world X and Z, detail normals included) at
    /// the point of the world `ground` at `time`, from one search for the rest point that moves there: what
    /// [`Self::height`] answers, and [`Self::slope`] at that rest point (M6 H5's floaters).
    #[must_use]
    pub fn surface(&self, ground: Vec2, time: f32) -> (f32, Vec2) {
        if self.wave_count() == 0 {
            return (0.0, self.slope(ground, time));
        }
        let rest = self.rest_under(ground, time);
        (self.displacement(rest, time).y, self.slope(rest, time))
    }

    /// The rest point that moves over `ground` at `time`, found by [`HEIGHT_STEPS`] Newton steps from `ground`
    /// itself, each halved up to [`HEIGHT_HALVINGS`] times while it would miss by more than the last.
    fn rest_under(&self, ground: Vec2, time: f32) -> Vec2 {
        let miss_from = |rest: Vec2| {
            let moved = self.displacement(rest, time);
            rest + Vec2::new(moved.x, moved.z) - ground
        };
        let mut rest = ground;
        let mut miss = miss_from(rest);
        for _ in 0..HEIGHT_STEPS {
            let (_, jacobian) = self.gradient(rest, time);
            let mut step = solve(jacobian, miss);
            let mut next = (rest - step, miss_from(rest - step));
            for _ in 0..HEIGHT_HALVINGS {
                if next.1.length_squared() < miss.length_squared() {
                    break;
                }
                step *= 0.5;
                next = (rest - step, miss_from(rest - step));
            }
            (rest, miss) = next;
        }
        rest
    }
}

/// `jacobian⁻¹ v` for a symmetric 2×2 (xx, xz, zz), its determinant held above [`FOLD_FLOOR`].
fn solve(jacobian: [f32; 3], v: Vec2) -> Vec2 {
    let [xx, xz, zz] = jacobian;
    let determinant = (xx * zz - xz * xz).max(FOLD_FLOOR);
    Vec2::new(zz * v.x - xz * v.y, xx * v.y - xz * v.x) / determinant
}

/// A body's waves in the frame's weather: its set as authored, a storm's, scaled by the sea's share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeaState {
    /// The set at a storm's share, resolved ([`WaveSet::resolve`]).
    pub storm: ResolvedWaves,
    /// The sea's share, 0 (calm: flat) to 1 (a storm's), as the weather resolves it (`WeatherFrame::sea`).
    pub share: f32,
}

impl SeaState {
    /// The waves at this share, the first `limit` of them (a tier's): each amplitude and steepness times the share,
    /// so a wave's height and its peak slope scale by it and its reach across and its share of a fold by its
    /// square, every wavelength and speed held. A share of 0 (or none that is finite) is flat water, nothing
    /// summed.
    #[must_use]
    pub fn waves(&self, limit: usize) -> ResolvedWaves {
        let share = if self.share.is_finite() { self.share.clamp(0.0, 1.0) } else { 0.0 };
        if share == 0.0 {
            return ResolvedWaves::zeroed();
        }
        let mut waves = self.storm;
        for shape in &mut waves.shape {
            *shape = [shape[0] * share, shape[1] * share * share, shape[2] * share * share, shape[3] * share];
        }
        for slope in &mut waves.detail_slope {
            *slope *= share;
        }
        waves.live[0] = self.storm.wave_count().min(limit) as u32;
        // Waves past the tier's limit sum nowhere: zeroed, so a reader that loops further adds nothing.
        for index in waves.wave_count()..MAX_WAVES {
            waves.travel[index] = [0.0; 4];
            waves.shape[index] = [0.0; 4];
        }
        waves
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A storm's set: four waves across each other, their fold sum about 0.5, and two detail normals.
    fn storm() -> WaveSet {
        let wave = |direction, wavelength, amplitude, steepness| Wave {
            direction,
            wavelength,
            amplitude,
            steepness,
            speed: None,
        };
        WaveSet::new(
            &[
                wave([1.0, 0.2], 14.0, 0.32, 0.6),
                wave([0.6, 1.0], 9.0, 0.22, 0.6),
                wave([-0.4, 1.0], 5.5, 0.12, 0.6),
                wave([1.0, -0.7], 3.2, 0.06, 0.6),
            ],
            &[
                DetailNormal { direction: [0.3, 1.0], wavelength: 1.1, amplitude: 0.012, speed: None },
                DetailNormal { direction: [-1.0, 0.4], wavelength: 0.7, amplitude: 0.008, speed: Some(0.5) },
            ],
        )
        .expect("a valid storm")
    }

    fn resolved() -> ResolvedWaves {
        SeaState { storm: storm().resolve(), share: 1.0 }.waves(MAX_WAVES)
    }

    #[test]
    fn resolved_waves_must_have_finite_travel_and_slope() {
        let short = Wave { wavelength: 1e-38, ..Wave::default() };
        let detail = DetailNormal { wavelength: 1e-38, ..DetailNormal::default() };
        assert_eq!(WaveSet::new(&[short], &[]).unwrap_err().field, "waves[0].wavelength");
        assert_eq!(WaveSet::new(&[], &[detail]).unwrap_err().field, "details[0].wavelength");
        let fast = Wave { speed: Some(f32::MAX), ..Wave::default() };
        assert_eq!(WaveSet::new(&[fast], &[]).unwrap_err().field, "waves[0].speed");
        for wavelength in [2.0, f32::MAX] {
            let wave = Wave { wavelength, ..Wave::default() };
            let waves = WaveSet::new(&[wave], &[]).expect("finite").resolve();
            assert!(waves.travel[0].into_iter().all(f32::is_finite));
            assert!(waves.slope(Vec2::ONE, 1.0).is_finite());
        }
    }

    #[test]
    fn a_set_that_folds_is_refused_with_its_sum() {
        let wave =
            Wave { direction: [1.0, 0.0], wavelength: 6.0, amplitude: 0.3, steepness: 1.0, speed: None };
        // One wave at full steepness: k A = 2π × 0.3 / 6 ≈ 0.31. Four of them pass 1.
        assert!(WaveSet::new(&[wave; 3], &[]).is_ok());
        let error = WaveSet::new(&[wave; 4], &[]).unwrap_err();
        assert_eq!(error.field, "waves");
        assert!((error.value - 4.0 * TAU * 0.3 / 6.0).abs() < 1e-5, "{error}");
        assert!(error.to_string().starts_with("`waves` "), "{error}");
    }

    #[test]
    fn an_amplitude_past_a_fourteenth_of_its_wavelength_or_the_cap_is_refused() {
        let wave =
            Wave { direction: [0.0, 1.0], wavelength: 2.8, amplitude: 0.2, steepness: 0.0, speed: None };
        assert!(WaveSet::new(&[wave], &[]).is_ok(), "a fourteenth exactly");
        let steep = Wave { amplitude: 0.21, ..wave };
        let error = WaveSet::new(&[wave, steep], &[]).unwrap_err();
        assert_eq!((error.field.as_str(), error.value), ("waves[1].amplitude", 0.21));
        assert_eq!(error.reason, "must be at most a fourteenth of its wavelength");
        // A long wave holds a high amplitude by its length, but not past the cap.
        let tall = Wave { wavelength: 40.0, amplitude: 0.36, ..wave };
        let error = WaveSet::new(&[tall], &[]).unwrap_err();
        assert_eq!((error.field.as_str(), error.reason), ("waves[0].amplitude", "must be at most 0.35 m"));
        assert!(WaveSet::new(&[Wave { amplitude: MAX_AMPLITUDE, ..tall }], &[]).is_ok());
        let detail = DetailNormal { direction: [1.0, 1.0], wavelength: 0.5, amplitude: 0.05, speed: None };
        assert_eq!(WaveSet::new(&[], &[detail]).unwrap_err().field, "details[0].amplitude");
    }

    #[test]
    fn every_field_out_of_its_range_is_refused_by_name() {
        let wave =
            Wave { direction: [1.0, 0.0], wavelength: 4.0, amplitude: 0.1, steepness: 0.5, speed: None };
        let cases = [
            (Wave { direction: [0.0, 0.0], ..wave }, "waves[0].direction"),
            (Wave { wavelength: 0.0, ..wave }, "waves[0].wavelength"),
            (Wave { wavelength: f32::NAN, ..wave }, "waves[0].wavelength"),
            (Wave { amplitude: -0.1, ..wave }, "waves[0].amplitude"),
            (Wave { steepness: 1.5, ..wave }, "waves[0].steepness"),
            (Wave { speed: Some(0.0), ..wave }, "waves[0].speed"),
        ];
        for (bad, field) in cases {
            assert_eq!(WaveSet::new(&[bad], &[]).unwrap_err().field, field, "{bad:?}");
        }
        assert_eq!(WaveSet::new(&[wave; 5], &[]).unwrap_err().field, "waves");
        let detail = DetailNormal { direction: [1.0, 0.0], wavelength: 1.0, amplitude: 0.01, speed: None };
        assert_eq!(WaveSet::new(&[], &[detail; 3]).unwrap_err().field, "details");
    }

    #[test]
    fn a_wave_runs_whole_cycles_in_the_period_at_its_deep_water_speed() {
        let waves = storm().resolve();
        for (travel, wave) in waves.travel.iter().zip(storm().waves()) {
            let speed = (GRAVITY * wave.wavelength / TAU).sqrt();
            assert_eq!(travel[3], (speed / wave.wavelength * WAVE_PERIOD).round());
            assert_eq!(travel[3].fract(), 0.0);
            assert!((Vec2::new(travel[0], travel[1]).length() - 1.0).abs() < 1e-6);
        }
        // A stated speed is its own: 0.5 m/s over 0.7 m.
        assert_eq!(waves.detail_travel[1][3], (0.5 / 0.7 * WAVE_PERIOD).round());
        // So the surface is the same an instant before the clock wraps and at its wrap.
        let rest = Vec2::new(31.0, -12.5);
        let before = waves.displacement(rest, WAVE_PERIOD - 1e-3);
        let after = waves.displacement(rest, 0.0);
        assert!(before.distance(after) < 5e-3, "{before} against {after}");
    }

    /// The height a point of the world reads is the height of the rest point that moved there, and the slope is the
    /// height's rise per metre across the world, as the displaced surface's finite differences give it.
    #[test]
    fn the_height_and_slope_are_the_displaced_surfaces() {
        let waves = resolved();
        let calm = SeaState { storm: storm().resolve(), share: 0.0 }.waves(MAX_WAVES);
        let no_details = ResolvedWaves { live: [4, 0, 0, 0], ..waves };
        for (index, time) in [0.0, 7.3, 1801.25].into_iter().enumerate() {
            for step in 0..24 {
                let rest = Vec2::new(-20.0 + 1.7 * step as f32, 5.0 - 0.9 * (step + index) as f32);
                let moved = waves.displacement(rest, time);
                let ground = rest + Vec2::new(moved.x, moved.z);
                let height = waves.height(ground, time);
                assert!((height - moved.y).abs() < 1e-4, "{rest}: {height} against {}", moved.y);
                let h = 1e-2;
                let rise = |offset: Vec2| waves.height(ground + offset, time);
                let slope = Vec2::new(
                    (rise(Vec2::X * h) - rise(-Vec2::X * h)) / (2.0 * h),
                    (rise(Vec2::Y * h) - rise(-Vec2::Y * h)) / (2.0 * h),
                );
                let wanted = no_details.slope(rest, time);
                assert!(slope.distance(wanted) < 5e-3, "{rest} at {time}: {slope} against {wanted}");
                assert_eq!(calm.displacement(rest, time), Vec3::ZERO);
                assert_eq!(calm.slope(rest, time), Vec2::ZERO);
            }
        }
    }

    /// At the fold limit (three waves in a line, Σ Q·k·A = 0.99, each at nearly a fourteenth of its wavelength) the
    /// height still finds the rest point that moved there: undamped Newton steps would miss by a metre.
    #[test]
    fn the_height_holds_at_the_fold_limit() {
        let steepness = 0.99 / (3.0 * TAU / 14.2);
        let wave = |wavelength: f32| Wave {
            direction: [1.0, 0.0],
            wavelength,
            amplitude: wavelength / 14.2,
            steepness,
            speed: None,
        };
        let waves = WaveSet::new(&[wave(4.0), wave(3.5), wave(3.0)], &[]).expect("valid, just").resolve();
        let mut worst = 0.0_f32;
        for time in [0.0, 7.3] {
            for step in 0..4800 {
                let rest = Vec2::new(step as f32 * 0.0025, 1.0);
                let moved = waves.displacement(rest, time);
                let ground = rest + Vec2::new(moved.x, moved.z);
                worst = worst.max((waves.height(ground, time) - moved.y).abs());
            }
        }
        assert!(worst < 1e-3, "{worst} m at worst");
    }

    /// A surface sample (M6 H5) is the height's answer to the bit and the slope where the rest point it found has
    /// moved to; on water with only detail normals it reads no height and their slope where it stands.
    #[test]
    fn a_surface_sample_is_the_heights_answer_and_the_slope_there() {
        let waves = storm().resolve();
        for (ground, time) in [(Vec2::new(3.0, -2.0), 0.0), (Vec2::new(-41.5, 17.25), 1234.5)] {
            let (height, slope) = waves.surface(ground, time);
            assert_eq!(height, waves.height(ground, time));
            // The slope there, against the height's own differences across a centimetre.
            let step = 0.005;
            let across = |offset: Vec2| waves.height(ground + offset, time);
            let measured = Vec2::new(
                (across(Vec2::X * step) - across(-Vec2::X * step)) / (2.0 * step),
                (across(Vec2::Y * step) - across(-Vec2::Y * step)) / (2.0 * step),
            );
            let gerstner_only = ResolvedWaves { live: [waves.live[0], 0, 0, 0], ..waves };
            assert!((gerstner_only.surface(ground, time).1 - measured).length() < 2e-3, "{slope} {measured}");
        }
        let details = ResolvedWaves { live: [0, waves.live[1], 0, 0], ..waves };
        let ground = Vec2::new(2.0, 5.0);
        assert_eq!(details.surface(ground, 3.0), (0.0, details.slope(ground, 3.0)));
        assert_ne!(details.slope(ground, 3.0), Vec2::ZERO);
    }

    #[test]
    fn the_sea_share_scales_amplitude_and_steepness_and_holds_every_wavelength() {
        let storm = storm().resolve();
        let half = SeaState { storm, share: 0.5 }.waves(MAX_WAVES);
        assert_eq!(half.travel, storm.travel, "the same waves");
        assert_eq!(half.detail_travel, storm.detail_travel);
        for (scaled, whole) in half.shape.iter().zip(&storm.shape) {
            assert_eq!(*scaled, [whole[0] * 0.5, whole[1] * 0.25, whole[2] * 0.25, whole[3] * 0.5]);
        }
        assert!((half.max_amplitude() - 0.5 * storm.max_amplitude()).abs() < 1e-6);
        assert_eq!(SeaState { storm, share: 1.0 }.waves(MAX_WAVES), storm);
        for share in [0.0, -1.0, f32::NAN] {
            let calm = SeaState { storm, share }.waves(MAX_WAVES);
            assert!(calm.is_flat() && calm == ResolvedWaves::zeroed(), "{share}");
        }
        assert_eq!(SeaState { storm, share: 3.0 }.waves(MAX_WAVES), storm, "held to a storm's");
        // A tier that draws two sums the first two, and the twin with it.
        let two = SeaState { storm, share: 1.0 }.waves(2);
        assert_eq!((two.wave_count(), two.detail_count()), (2, 2));
        assert_eq!(two.shape[2], [0.0; 4]);
        assert!((two.max_amplitude() - 0.54).abs() < 1e-6);
        let rest = Vec2::new(3.0, 4.0);
        let first_two = ResolvedWaves { live: [2, 2, 0, 0], ..storm };
        assert_eq!(two.displacement(rest, 9.0), first_two.displacement(rest, 9.0));
    }

    #[test]
    fn the_resolved_block_is_std140s_192_bytes() {
        assert_eq!(size_of::<ResolvedWaves>(), 192);
        assert_eq!(std::mem::offset_of!(ResolvedWaves, detail_travel), 128);
        assert_eq!(std::mem::offset_of!(ResolvedWaves, live), 176);
    }
}
