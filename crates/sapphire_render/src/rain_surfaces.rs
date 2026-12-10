//! Rain on surfaces (M6 W7, spec §5.12 "Wet surfaces"): rings in puddles, streaks down walls and the shelter
//! that keeps the ground under a roof dry, over M5 L4's wet surfaces.
//!
//! # What it draws
//!
//! All of it is in the environment's wet pipelines (`WET_SURFACES`, the `environment`
//! module): a dry frame draws through pipelines built without it, the shader as it was, so nothing here moves
//! a dry frame's pixels. Water rings in the same rain through its own tier's layers and the same shelter map
//! (M6 H6, the [`water`](crate::water) module's "Rain on water").
//!
//! - **The shelter.** The exposure map W6's stage lays about the camera (the
//!   [`precipitation`](crate::precipitation) module's [`ShelterMap`](crate::ShelterMap)) multiplies the
//!   frame's wetness, the puddles and with them the rings: a floor under a roof at full wetness shades as a dry
//!   one. The environment reads it 0.25 m off the surface along its face (a wall under an eave is sheltered, a
//!   roof's own top isn't), filtered across the four nearest texels so a roof's edge is a soft line rather than
//!   the map's half-metre steps. Group 0 of the world's pipelines binds the map (binding 23), the
//!   renderer's 1 × 1 open map while the stage lays none; the frame's uniforms carry where it lies, its size 0
//!   with no map, which reads everywhere open.
//! - **Rings** (`rings.wgsl`, the ring include water shares): each of a tier's ring layers is a lattice of
//!   [`RING_CELL`] cells, each of which may hold one ring a [`RING_PERIOD`], with the chance the frame's ring
//!   rate gives: the live rain's density (its `Rain` layers', at most 1) times the weather's `rings` share
//!   (`WeatherEnvironment::rings`, keyed by the weather's states). A ring is a hash of its cell and its period:
//!   where it starts and when, spreading and fading over its life, so a frame is a function of its time alone and
//!   nothing is kept between frames. A ring never reaches past half a cell, so a point reads the four cells
//!   nearest it a layer. The rings tilt the puddle's normal, fading where a pixel covers more than their waves
//!   can show.
//! - **Streaks** down walls while rain falls: wet tracks in columns along the wall, each with drips running
//!   down it, as functions of the wall's facing, world position and time, raising the film there (gloss and
//!   darkening by porosity), fading where a pixel is wider than a track. Their strength is the rain's density.
//!
//! # Tiers
//!
//! [`RainSurfaceSettings`], `tiers.ron`'s `rain_surfaces`: three ring layers on the desktop tiers and two on
//! Mobile-High, streaks on all three; Mobile-Low, which has no puddles, neither: its wet surfaces darken by
//! the shelter alone. Ripples are a setting so that the row's kill line (over 0.1 ms on Desktop-Low) is a
//! setting too; the sandbox's `--ripples off` (dev builds) is the arm a bench prices them against.
//!
//! # Counters (R9)
//!
//! [`RainSurfaceStats`] in `RenderStats::rain_surfaces`: the ring layers a puddle's pixel walked this frame,
//! whether streaks drew and whether the wet frame read a laid shelter map.

use bevy_reflect::Reflect;
use sapphire_look::PrecipitationKind;
use serde::{Deserialize, Serialize};

use crate::precipitation::PrecipitationFrame;

/// The most ring layers a tier may walk ([`RainSurfaceSettings::ripples`]).
pub const MAX_RING_LAYERS: u32 = 4;

/// A ring layer's cells, meters a side (`rings.wgsl`'s `RING_CELL`).
pub const RING_CELL: f32 = 0.5;
/// How often a cell may hold a ring, seconds (`rings.wgsl`'s `RING_PERIOD`).
pub const RING_PERIOD: f32 = 1.0;

/// The ring include's constant (`rings.wgsl`): on in the environment's wet pipelines and in water's on the tiers
/// that ring it (M6 H6, [`WaterSettings::rain_rings`](crate::WaterSettings::rain_rings)), so no other program
/// that includes it rings in the rain.
pub(crate) const RAIN_RINGS: &str = "RAIN_RINGS";

/// Group 0's binding of the shelter map in the world's frame group (`environment.wgsl`'s `shelter_map`).
pub(crate) const SHELTER_BINDING: u32 = 23;

/// What rain does to surfaces on a tier (M6 W7, `tiers.ron`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default, deny_unknown_fields)]
pub struct RainSurfaceSettings {
    /// Ring layers a puddle's pixel walks, at most [`MAX_RING_LAYERS`]: 0 draws no ring.
    pub ripples: u32,
    /// Whether rain streaks down walls.
    pub streaks: bool,
}

impl Default for RainSurfaceSettings {
    /// The desktop tiers'.
    fn default() -> Self {
        Self { ripples: 3, streaks: true }
    }
}

impl RainSurfaceSettings {
    /// Checks every knob is in its range, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if self.ripples > MAX_RING_LAYERS {
            return Err(("rain_surfaces.ripples", "must be within 0..=4"));
        }
        Ok(())
    }

    /// The frame's `rain` uniform (frame.wgsl's `FrameUniforms::rain`) for what falls: x the ring layers a
    /// puddle walks, y a cell's chance of a ring each period, z the streaks' strength, w 0. All 0 with no rain.
    #[must_use]
    pub fn uniform(&self, frame: &PrecipitationFrame) -> [f32; 4] {
        let rain = rain_density(frame);
        let rate = rain * share(frame.rings);
        let layers = if rate > 0.0 { self.ripples.min(MAX_RING_LAYERS) } else { 0 };
        let streaks = if self.streaks { rain } else { 0.0 };
        [layers as f32, rate, streaks, 0.0]
    }
}

/// A share as the shaders read it: 0 to 1, and 0 where it isn't finite.
fn share(value: f32) -> f32 {
    if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 }
}

/// How hard rain falls this frame: its layers' densities summed, at most 1. Snow neither rings nor streaks.
#[must_use]
pub fn rain_density(frame: &PrecipitationFrame) -> f32 {
    let rain = frame.layers.iter().flatten().filter(|layer| layer.kind == PrecipitationKind::Rain);
    share(rain.map(|layer| share(layer.density)).sum())
}

/// Rain on the frame's surfaces (rule R9), in [`RenderStats::rain_surfaces`](crate::RenderStats).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RainSurfaceStats {
    /// Ring layers a puddle's pixel walked: the tier's on a wet frame with rain ringing, 0 otherwise.
    pub rings: u32,
    /// 1 on a wet frame whose walls streak, 0 otherwise.
    pub streaks: u32,
    /// 1 on a wet frame that read a shelter map the stage laid, 0 on a dry frame or with none laid.
    pub shelter: u32,
}

impl RainSurfaceStats {
    /// A frame's: `wet` whether it draws through the wet pipelines, `rain` its `rain` uniform, `sheltered`
    /// whether a map is laid.
    pub(crate) fn of(wet: bool, rain: [f32; 4], sheltered: bool) -> Self {
        if !wet {
            return Self::default();
        }
        Self { rings: rain[0] as u32, streaks: u32::from(rain[2] > 0.0), shelter: u32::from(sheltered) }
    }
}

#[cfg(test)]
mod tests {
    use sapphire_look::Precipitation;

    use super::*;

    fn layer(kind: PrecipitationKind, density: f32) -> Option<Precipitation> {
        Some(Precipitation { kind, density, ..Precipitation::default() })
    }

    #[test]
    fn rings_follow_the_rain_and_the_share_and_snow_rings_nothing() {
        let settings = RainSurfaceSettings::default();
        let mut frame = PrecipitationFrame::default();
        assert_eq!(settings.uniform(&frame), [0.0; 4], "nothing falls");
        frame.layers[0] = layer(PrecipitationKind::Rain, 0.7);
        assert_eq!(settings.uniform(&frame), [0.0, 0.0, 0.7, 0.0], "rain without the share streaks alone");
        frame.rings = 0.5;
        assert_eq!(settings.uniform(&frame), [3.0, 0.35, 0.7, 0.0]);
        frame.layers[1] = layer(PrecipitationKind::Rain, 0.6);
        frame.layers[2] = layer(PrecipitationKind::Snow, 1.0);
        assert_eq!(settings.uniform(&frame), [3.0, 0.5, 1.0, 0.0], "rain at most 1, snow left out");
        frame.layers = [layer(PrecipitationKind::Snow, 1.0), None, None];
        assert_eq!(settings.uniform(&frame), [0.0; 4]);
        frame.layers[0] = layer(PrecipitationKind::Rain, f32::NAN);
        frame.rings = f32::INFINITY;
        assert_eq!(settings.uniform(&frame), [0.0; 4], "what isn't finite is none");
    }

    #[test]
    fn a_tier_without_ripples_or_streaks_draws_neither() {
        let mut frame = PrecipitationFrame::default();
        frame.layers[0] = layer(PrecipitationKind::Rain, 1.0);
        frame.rings = 1.0;
        let low = RainSurfaceSettings { ripples: 0, streaks: false };
        assert_eq!(low.uniform(&frame), [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(
            RainSurfaceStats::of(true, low.uniform(&frame), true),
            RainSurfaceStats { rings: 0, streaks: 0, shelter: 1 }
        );
        let high = RainSurfaceSettings::default().uniform(&frame);
        assert_eq!(
            RainSurfaceStats::of(true, high, false),
            RainSurfaceStats { rings: 3, streaks: 1, shelter: 0 }
        );
        assert_eq!(
            RainSurfaceStats::of(false, high, true),
            RainSurfaceStats::default(),
            "a dry frame reads none"
        );
        assert!(RainSurfaceSettings { ripples: 5, streaks: true }.validate().is_err());
        assert!(RainSurfaceSettings { ripples: 4, streaks: true }.validate().is_ok());
    }

    /// `rings.wgsl`'s ring include on the CPU, for the GPU's to be held to: its constants, its hash and its
    /// ring, line for line.
    mod model {
        use crate::rain_surfaces::{RING_CELL, RING_PERIOD};

        pub const LIFE: f32 = 0.65;
        const SPEED: f32 = 0.3;
        const HALF_WIDTH: f32 = 0.04;
        const WAVELENGTH: f32 = 0.035;
        const TILT: f32 = 0.35;

        fn hash(cell: [i32; 2], salt: u32) -> [f32; 4] {
            let mut v = [cell[0] as u32, cell[1] as u32, salt, salt ^ 0x9e37_79b9];
            for x in &mut v {
                *x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            }
            let mix = |v: &mut [u32; 4]| {
                v[0] = v[0].wrapping_add(v[1].wrapping_mul(v[3]));
                v[1] = v[1].wrapping_add(v[2].wrapping_mul(v[0]));
                v[2] = v[2].wrapping_add(v[0].wrapping_mul(v[1]));
                v[3] = v[3].wrapping_add(v[1].wrapping_mul(v[2]));
            };
            mix(&mut v);
            for x in &mut v {
                *x ^= *x >> 16;
            }
            mix(&mut v);
            v.map(|x| (x >> 8) as f32 / 16_777_216.0)
        }

        fn in_cell(cell: [f32; 2], index: u32, point: [f32; 2], time: f32, rate: f32) -> [f32; 2] {
            let lattice = [cell[0] as i32, cell[1] as i32];
            let salt = index.wrapping_mul(0x632b_e5ab);
            let periods = time / RING_PERIOD + hash(lattice, salt)[0];
            let period = periods.floor();
            let age = (periods - period) * RING_PERIOD;
            let ring = hash(
                lattice,
                salt.wrapping_add(0x85eb_ca6b)
                    .wrapping_add(((period as i32 % 3600) as u32).wrapping_mul(0x27d4_eb2f)),
            );
            if age >= LIFE || ring[2] >= rate {
                return [0.0; 2];
            }
            let toward =
                [(point[0] - (cell[0] + ring[0])) * RING_CELL, (point[1] - (cell[1] + ring[1])) * RING_CELL];
            let radius = toward[0].hypot(toward[1]);
            let off = radius - SPEED * age;
            if off.abs() >= HALF_WIDTH {
                return [0.0; 2];
            }
            let k = std::f32::consts::TAU / WAVELENGTH;
            let across = off / HALF_WIDTH;
            let bump = (1.0 - across * across) * (1.0 - across * across);
            let bump_rise = -4.0 * across * (1.0 - across * across) / HALF_WIDTH;
            let rise = bump_rise * (k * off).sin() / k + bump * (k * off).cos();
            let fade = 1.0 - age / LIFE;
            let strength = TILT * fade * fade * (0.6 + 0.4 * ring[3]);
            let scale = strength * rise / radius.max(1e-4);
            [toward[0] * scale, toward[1] * scale]
        }

        /// `ring_slope(index, ground, time)` with the frame's ring rate `rate`.
        pub fn slope(index: u32, ground: [f32; 2], time: f32, rate: f32) -> [f32; 2] {
            let shift = [(0.37 * index as f32).fract(), (0.71 * index as f32).fract()];
            let point = [ground[0] / RING_CELL + shift[0], ground[1] / RING_CELL + shift[1]];
            let low = [(point[0] - 0.5).floor(), (point[1] - 0.5).floor()];
            let mut sum = [0.0; 2];
            for corner in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]] {
                let ring = in_cell([low[0] + corner[0], low[1] + corner[1]], index, point, time, rate);
                sum = [sum[0] + ring[0], sum[1] + ring[1]];
            }
            sum
        }
    }

    #[test]
    fn the_model_keeps_the_include_s_constants() {
        let include = crate::shaders::ShaderFile::Rings.compiled_in();
        for line in [
            format!("const RING_CELL: f32 = {RING_CELL:?};"),
            format!("const RING_PERIOD: f32 = {RING_PERIOD:?};"),
            format!("const RING_LIFE: f32 = {:?};", model::LIFE),
            "const RING_SPEED: f32 = 0.3;".to_owned(),
            "const RING_HALF_WIDTH: f32 = 0.04;".to_owned(),
            "const RING_WAVELENGTH: f32 = 0.035;".to_owned(),
            "const RING_TILT: f32 = 0.35;".to_owned(),
        ] {
            assert!(include.contains(&line), "rings.wgsl has {line}");
        }
    }

    #[test]
    fn a_ring_never_reaches_past_half_a_cell() {
        // So the four cells nearest a point are every cell whose ring can reach it.
        const { assert!(0.3 * model::LIFE + 0.04 < RING_CELL * 0.5) };
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn ring_slopes_match_the_cpu_model() {
        // Points over a 40 m square and a hundred seconds, every layer, at a rate that lights most cells. A
        // ring starts and ends with its fade at 0, so a point at the instant a period turns over is all that
        // can tell the GPU's floor from the CPU's: allowed at one point in a hundred.
        let rate = 0.9;
        let mut state = 0x2545_f491_u32;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32
        };
        let inputs: Vec<[f32; 4]> = (0..1024)
            .map(|index| [next() * 40.0 - 20.0, next() * 40.0 - 20.0, next() * 100.0, (index % 4) as f32])
            .collect();
        let wgsl = format!(
            "struct RingFrame {{ rain: vec4<f32> }}\n@group(0) @binding(0) var<uniform> frame: RingFrame;\n{}",
            crate::shaders::ShaderFile::Rings.compiled_in()
        );
        let uniforms: [f32; 4] = [4.0, rate, 0.0, 0.0];
        let results = crate::shaders::evaluate_on_gpu(
            &wgsl,
            Some(bytemuck::cast_slice(&uniforms)),
            "vec4<f32>(ring_slope(u32(input.w), input.xy, input.z), f32(rain_ring_layers()), 0.0)",
            &inputs,
        );
        let (mut ringing, mut apart) = (0, 0);
        for (input, result) in inputs.iter().zip(&results) {
            assert_eq!(result[2], 0.0, "no program rings unless its pipeline sets RAIN_RINGS");
            let expected = model::slope(input[3] as u32, [input[0], input[1]], input[2], rate);
            ringing += usize::from(expected != [0.0; 2]);
            let error = (result[0] - expected[0]).abs().max((result[1] - expected[1]).abs());
            if error > 2e-3 {
                apart += 1;
            }
        }
        // A layer's ring covers a cell's point about 0.65 s in 1 s at 9 cells in 10, over about a fifth of
        // the cell: one point in nine or so.
        assert!(ringing > inputs.len() / 16, "rings under some of them: {ringing} of {}", inputs.len());
        assert!(apart <= inputs.len() / 100, "{apart} of {} past 2e-3 of the model", inputs.len());
    }
}
