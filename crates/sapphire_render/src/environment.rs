//! The environment family's shading (M1 W4, spec §5.12 "Environment"): the settings a tier
//! draws the world with.
//!
//! The shader is `shaders/environment.wgsl`, a stylized GGX for the world, painted rather than
//! physical and kept softer and less contrasty than the anime characters drawn over it (look
//! pillar 4: soft ambient light and tinted shadows). Its header has the model: the world's key
//! light through a terminator remap whose width grows with distance, wrap lighting, time of
//! day's shadow tint, a terminator band, the ambient hemisphere, GGX specular under a clamp,
//! distance desaturation and emission (by time of day's emission scale, but for the share a
//! material keeps steady), and the cast-shadow hook (`cast_shadow`) that shadows (R4) fill. Its
//! materials are cooked
//! [`EnvironmentMaterial`](sapphire_assets::material::EnvironmentMaterial)s, drawn on meshes
//! beside the anime character family's (see the crate docs, "Material families on meshes").
//! Foliage (M1 W6, [`crate::foliage`]) is lit by the same model, sharing its wrap and distance
//! stylization (`wrapped`, `distance_amount`, which moved unchanged into `frame.wgsl`), its
//! terminator remap and time of day's shadow tint, so trees stand in the world's picture.
//!
//! # Wet surfaces (M5 L4)
//!
//! The frame's weather ([`Weather`](crate::Weather)) wets the world before any light is computed:
//! a porous surface darkens and saturates by its porosity, a film of water glosses every surface
//! toward a wet film's roughness and lifts its specular clamp toward a wet ceiling, and puddles
//! stand in a world-space mask on flat, upward-facing ground, flat and mirror-like, reflecting the
//! zone's probes (M5 L3) and the sky. Porosity and a puddle share are material inputs with defaults
//! that need no authoring (`EnvironmentMaterial::porosity`, `EnvironmentMaterial::puddles`); the
//! header of `environment.wgsl` has the model. It is all in the environment surfaces built with
//! `WET_CONSTANT` on, which the renderer swaps in for the frame's surfaces while its weather is
//! wet, and out again when it dries, the swap frame-global, so draw lists don't change. A dry frame
//! draws through pipelines built without it, the shader as it was before weather, byte for byte (a
//! uniform branch alone moved Metal's pixels through fast math). A load that may go wet declares it
//! (`PipelineInventory::wet_surfaces`): both weathers' surfaces are then built and kept, so the
//! swap builds nothing. Undeclared, nothing wet is built until a frame goes wet, which then builds
//! the wet surfaces on its thread as first uses. Rain on them (M6 W7, the
//! [`rain_surfaces`](crate::rain_surfaces) module) is in the same pipelines: the shelter map keeps the ground
//! under a roof dry, and the rain rings the puddles and streaks the walls. The weather's cover (M6 V5, the
//! [`cover_surfaces`](crate::cover_surfaces) module) is built the same way: snow, sand and frost lie only in the
//! surfaces built with `COVER_SURFACES` on, swapped in while the frame is covered, so the surfaces' twins are a
//! two-by-two of wet and covered.
//!
//! # Tiers
//!
//! What phones can't afford is the specular, so each tier picks a specular model
//! ([`EnvironmentSpecular`], `tiers.ron`): the full GGX on desktop, a cheaper GGX that folds
//! visibility and Fresnel into one term on Mobile-High, and none on Mobile-Low, where the world
//! reads by its painted diffuse alone. Everything else (the terminator, wrap, shadow tint, band,
//! desaturation, emission, local lights) runs on every tier: it is a handful of ALU operations
//! that the look depends on. Wet surfaces follow the specular: the desktop tiers and Mobile-High
//! darken, gloss and fill puddles (Mobile-High reflecting its probe without the box's correction),
//! and Mobile-Low, with no specular and no probe on the environment, darkens only.
//!
//! # Later milestones
//!
//! - **Reflections:** the sky cube's prefiltered mips, read through an ambient probe grid's sky
//!   visibility (M1 W5, the [`ambient`](crate::ambient) module), are the only reflection, and
//!   without a grid the ambient hemisphere stands in for it. Local reflection probes (early M2),
//!   then SSR on desktop and Mobile-High, come after them.
//! - **Rain on terrain and foliage:** M6 W7's rings in puddles, streaks down walls and shelter under
//!   roofs ([`rain_surfaces`](crate::rain_surfaces)) are this family's wet surfaces alone.
//! - **Distance stylization** beyond desaturation: a hue drift toward the fog's and the sky's
//!   colors on top of the fog (M1 W3), and the painterly lower-mip read of distant surfaces.
//! - **Screen-space edges** for the environment, from the prepass's normals and depth: the
//!   desktop option the tiers carry as `screen_space_outlines`.

use bevy_reflect::Reflect;
use serde::{Deserialize, Serialize};

/// How the environment shader reflects light, per tier (`tiers.ron`): the specular is what
/// phones can't afford, and everything else the shader does runs on every tier (see the
/// `environment` module).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum EnvironmentSpecular {
    /// No specular: metals shade as diffuse in their own color (Mobile-Low).
    Off,
    /// The GGX distribution with visibility and Fresnel folded into one term at the material's
    /// reflectance, after Zioma's mobile GGX (Mobile-High).
    Approximate,
    /// The GGX distribution, height-correlated Smith visibility and Schlick Fresnel (desktop).
    #[default]
    Full,
}

impl EnvironmentSpecular {
    /// The value of the shader's `ENVIRONMENT_SPECULAR` constant.
    pub(crate) fn constant(self) -> f64 {
        match self {
            Self::Off => 0.0,
            Self::Approximate => 1.0,
            Self::Full => 2.0,
        }
    }
}

/// Where the environment shader reads an ambient probe grid (M1 W5, the
/// [`ambient`](crate::ambient) module), per tier.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum ProbeLookup {
    /// At every pixel, along the pixel's normal (desktop, Mobile-High).
    #[default]
    PerPixel,
    /// At every vertex, along the vertex's normal: its irradiance and weight interpolated across
    /// the triangle, and the ambient specular left to the hemisphere (Mobile-Low, whose specular
    /// is off). Its cost follows the vertices rather than the pixels, and the mobile cook's grid
    /// (3 m between probes) is no finer than the world's vertices.
    PerVertex,
}

/// The environment shader's settings for a renderer, from its quality tier.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub struct EnvironmentSettings {
    pub specular: EnvironmentSpecular,
    /// Where the shader reads a probe grid.
    #[serde(default)]
    pub probes: ProbeLookup,
}

/// The name of the shader's specular constant (`environment.wgsl`).
pub(crate) const SPECULAR_CONSTANT: &str = "ENVIRONMENT_SPECULAR";

/// The name of the shader's wet surfaces constant (`environment.wgsl`, M5 L4): on in the
/// pipelines a wet frame draws through, and left out of a dry frame's, which are the shader as it
/// was before weather.
pub(crate) const WET_CONSTANT: &str = "WET_SURFACES";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_the_desktop_tiers_full_specular() {
        assert_eq!(EnvironmentSettings::default().specular, EnvironmentSpecular::Full);
        let constants =
            [EnvironmentSpecular::Off, EnvironmentSpecular::Approximate, EnvironmentSpecular::Full]
                .map(EnvironmentSpecular::constant);
        assert_eq!(constants, [0.0, 1.0, 2.0]);
    }

    /// A `const NAME: f32 = value;` of `environment.wgsl`.
    fn constant(name: &str) -> f32 {
        let text = crate::shaders::ShaderFile::Environment.compiled_in();
        let at = text.find(&format!("const {name}: f32 = ")).unwrap_or_else(|| panic!("{name}"));
        let line = text[at..].lines().next().expect("a line");
        line.split(" = ").nth(1).and_then(|value| value.trim_end_matches(';').parse().ok()).expect(name)
    }

    #[test]
    fn a_face_with_nothing_to_fill_skips_its_puddle_only_where_none_stands() {
        // With nothing to fill, a puddle stands only where the mask's level changes by more than 0.04 across the
        // pixel (`puddle_cover`'s threshold, 1.02, less half that over the level's highest, 1). Each octave's value
        // noise changes by at most 1.5 a cell along an axis, so the level by `slope` a meter, and across a pixel
        // whose sides are at most `footprint` long by at most 2√2 × slope × footprint (M6 V5c).
        let detail = f64::from(constant("PUDDLE_DETAIL"));
        let slope = 1.5
            * ((1.0 - detail) / f64::from(constant("PUDDLE_CELL"))
                + detail / f64::from(constant("PUDDLE_DETAIL_CELL")));
        let widest = 2.0 * 2f64.sqrt() * slope * f64::from(constant("PUDDLE_DRY_FOOTPRINT"));
        assert!(widest < 0.04 * 0.8, "the level changes by up to {widest} across a pixel skipped");
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn a_round_walls_streaks_stand_as_wide_as_a_flat_ones() {
        // `wall_streak` once round a pillar and along flat walls, at half millimetre steps.
        let text = crate::shaders::ShaderFile::Environment.compiled_in();
        let frame = crate::shaders::ShaderFile::Frame.compiled_in();
        let slice = |text: &'static str, from: &str, to: &str| {
            let start = text.find(from).unwrap_or_else(|| panic!("{from}"));
            let end = start + text[start..].find(to).unwrap_or_else(|| panic!("{to}"));
            &text[start..end]
        };
        let wgsl = [
            slice(text, "const STREAK_SPACING", "// Static permutation bits"),
            slice(frame, "fn safe_normalize2(", "// The sky gradient"),
            slice(text, "fn wall_streak(", "// A surface's porosity"),
            slice(text, "fn puddle_hash(", "// Value noise"),
            "fn streak(input: vec4<f32>) -> vec4<f32> {
                 let facing = vec3<f32>(cos(input.w), 0.0, sin(input.w));
                 return vec4<f32>(wall_streak(input.xyz, facing, 0.0, 0.0), 0.0, 0.0, 0.0);
             }",
        ]
        .join("\n");
        let (step, radius) = (5e-4f32, 0.5f32);
        let turn = std::f32::consts::TAU;
        let count = (turn * radius / step) as usize;
        let evaluator = crate::shaders::GpuEvaluator::new(&wgsl, None, "streak(input)", count);
        // The tracks met along `points`, each `[x, y, z, the facing's angle]`, and the widest, in metres.
        let tracks = |points: &[[f32; 4]]| {
            let wet = evaluator.evaluate(None, points);
            let runs = wet.chunk_by(|a, b| (a[0] > 0.0) == (b[0] > 0.0)).filter(|run| run[0][0] > 0.0);
            runs.fold((0, 0.0f32), |(count, widest), run| (count + 1, widest.max(run.len() as f32 * step)))
        };
        let along = |index: usize| index as f32 * step;
        // At most a track a column, and one more at each eighth's edge.
        let most = (turn * radius / constant("STREAK_SPACING")) as u32 + 8;
        for [x, z] in [[0.0, 0.0], [5.0, 3.0], [80.0, 60.0], [-240.0, 330.0]] {
            let pillar: Vec<[f32; 4]> = (0..count)
                .map(|index| {
                    let angle = along(index) / radius;
                    [x + radius * angle.cos(), 1.0, z + radius * angle.sin(), angle]
                })
                .collect();
            let (round, widest) = tracks(&pillar);
            assert!((4..=most).contains(&round), "{round} tracks round a pillar at {x}, {z}");
            assert!(widest > constant("STREAK_HALF_WIDTH"), "{widest} m wide at most at {x}, {z}");
            for facing in [0.0, 0.7, turn / 8.0, 2.0] {
                let (sin, cos) = f32::sin_cos(facing);
                let wall: Vec<[f32; 4]> =
                    (0..count).map(|i| [x - sin * along(i), 1.0, z + cos * along(i), facing]).collect();
                let (flat, _) = tracks(&wall);
                assert!((4..=most).contains(&flat), "{flat} tracks on a wall facing {facing}");
            }
        }
        // Walls are often built at a sixteenth of a turn, or on a grid two metres across in five: the rounding of a
        // normal must not mix two ways there.
        for facing in [turn / 16.0, f32::atan2(2.0, 5.0)] {
            let (sin, cos) = f32::sin_cos(facing);
            let wall: Vec<[f32; 4]> = (0..count)
                .map(|i| {
                    let rounded = facing + if i % 2 == 0 { 1e-5 } else { -1e-5 };
                    [5.0 - sin * along(i), 1.0, 3.0 + cos * along(i), rounded]
                })
                .collect();
            let (flat, _) = tracks(&wall);
            assert!(
                (4..=most).contains(&flat),
                "{flat} tracks on a wall facing {facing}, its normal rounded"
            );
        }
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn the_puddle_mask_is_0_where_a_face_skips_it() {
        // `puddle_cover` with nothing to fill, at the mask's level across pixels whose sides are
        // PUDDLE_DRY_FOOTPRINT long, in every direction over the ground: 0 to the bit, so skipping the mask there
        // draws the same (M6 V5c). The level's change across the pixel stands in for its `fwidth`.
        let text = crate::shaders::ShaderFile::Environment.compiled_in();
        let from = text.find("fn puddle_hash").expect("the mask's hash");
        let to = text.find("// The weather at a surface").expect("the mask's end");
        let wgsl = format!(
            "const PUDDLE_CELL: f32 = {};\nconst PUDDLE_DETAIL_CELL: f32 = {};\nconst PUDDLE_DETAIL: f32 = {};\n\
             const PUDDLE_DRY_FOOTPRINT: f32 = {};\n{}\n{}",
            constant("PUDDLE_CELL"),
            constant("PUDDLE_DETAIL_CELL"),
            constant("PUDDLE_DETAIL"),
            constant("PUDDLE_DRY_FOOTPRINT"),
            &text[from..to],
            "fn skipped(input: vec4<f32>) -> vec4<f32> {
                 let at = input.xy;
                 let across = PUDDLE_DRY_FOOTPRINT * vec2<f32>(cos(input.z), sin(input.z));
                 let down = PUDDLE_DRY_FOOTPRINT * vec2<f32>(-sin(input.w), cos(input.w));
                 let level = puddle_level(at);
                 let width = abs(puddle_level(at + across) - level) + abs(puddle_level(at + down) - level);
                 return vec4<f32>(puddle_cover(level, width, 0.0), width, level, 0.0);
             }"
        );
        let count = 60_000;
        let inputs: Vec<[f32; 4]> = (0..count)
            .map(|index| {
                let t = index as f32;
                [
                    (t * 0.618_034).fract() * 400.0 - 200.0,
                    (t * 0.414_214).fract() * 400.0 - 200.0,
                    t * 0.37,
                    t * 0.71,
                ]
            })
            .collect();
        let results = crate::shaders::evaluate_on_gpu(&wgsl, None, "skipped(input)", &inputs);
        let widest = results.iter().map(|result| result[1]).fold(0.0, f32::max);
        for result in &results {
            assert_eq!(result[0].to_bits(), 0, "a puddle at level {} changing by {}", result[2], result[1]);
        }
        assert!(widest > 0.004, "the pixels' levels change, by up to {widest}");
        // The bound is what keeps it 0: at twenty times the footprint the level changes by past 0.04 across a
        // pixel, and a level that high changing that fast lays a puddle with nothing to fill.
        let wide = wgsl.replace(
            &format!("const PUDDLE_DRY_FOOTPRINT: f32 = {};", constant("PUDDLE_DRY_FOOTPRINT")),
            &format!("const PUDDLE_DRY_FOOTPRINT: f32 = {};", 20.0 * constant("PUDDLE_DRY_FOOTPRINT")),
        );
        assert_ne!(wide, wgsl);
        let results = crate::shaders::evaluate_on_gpu(&wide, None, "skipped(input)", &inputs);
        let widest = results.iter().map(|result| result[1]).fold(0.0, f32::max);
        assert!(widest > 0.04, "the pixels' levels change by up to {widest} at twenty times the footprint");
        let stands = crate::shaders::evaluate_on_gpu(
            &wgsl,
            None,
            "vec4<f32>(puddle_cover(0.99, 0.08, 0.0), 0.0, 0.0, 0.0)",
            &[[0.0; 4]],
        );
        assert!(stands[0][0] > 0.0, "a puddle at a level of 0.99 changing by 0.08, with nothing to fill");
    }
}
