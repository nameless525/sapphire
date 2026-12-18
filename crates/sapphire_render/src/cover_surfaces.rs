//! Weather cover (M6 V5, spec §5.12 "As built (M6 V5)"): snow, sand and frost on the world's surfaces, and glints in
//! snow and frost.
//!
//! # What it draws
//!
//! All of it is in the environment's and terrain's cover pipelines (`COVER_SURFACES`, in `environment.wgsl` and
//! `terrain_draw.wgsl`), which the renderer swaps in while the frame has a cover ([`Weather::snow`](crate::Weather),
//! [`Weather::sand`](crate::Weather) or [`FramePacket::frost`](crate::FramePacket) above 0) and its tier draws
//! cover ([`CoverSurfaceSettings::cover`]). A frame without one draws through pipelines built without it, so
//! nothing here moves a bare frame's pixels, dry or wet. The maths is one include, `cover.wgsl`, which both call
//! and foliage (G4) will:
//!
//! - **Where it lies.** Snow on what faces up past [`SNOW_FACING`], sand past [`SAND_FACING`] and frost past
//!   [`FROST_FACING`] (every face but the undersides), each coming in over [`COVER_SOFT`] of facing below its
//!   threshold, read halfway between the geometric normal and the normal map's, so a bump shows through.
//! - **How much.** Snow and sand fill the ground in world-space patches as their shares rise, all of it at 1;
//!   frost rimes the whole face as thick as its share. All stop under the shelter (M6 W6's map, read as W7's
//!   wet surfaces read it): no snow under a roof.
//! - **The look.** Flat cover colors over the albedo; snow flattens the normal map and takes a cool shade in
//!   shadow; sparse flat-topped glints light in snow and frost where a facet turns the key light toward the
//!   camera, hashed in world space so they hold still under temporal antialiasing.
//!
//! # Tiers
//!
//! [`CoverSurfaceSettings`], `tiers.ron`'s `cover_surfaces`: cover on every tier; glints at full strength on the
//! desktops, half on Mobile-High (half the cells hold one) and none on Mobile-Low, where the pipelines are built
//! without them (`COVER_GLINTS`). Cover is a setting so that the row's kill line is one too: the sandbox's
//! `--cover off` (any build, so a golden can pin it) is the arm a bench prices it against. The patches' lattice is read
//! from a window about the camera on Mobile-High (M6 V5e, [`CoverSurfaceSettings::lattice`], the [`lattice`] module),
//! the same pixels as hashing it, which the other tiers do since its kill line (line 78); `--cover-lattice hash|window`
//! is the arm that prices it.
//!
//! # Counters (R9)
//!
//! [`CoverSurfaceStats`] in `RenderStats::cover_surfaces`: whether the frame drew through the cover pipelines,
//! whether they glint, and the frame's snow, sand and frost in thousandths.

use bevy_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::Weather;

pub mod lattice;

pub use lattice::CoverLattice;

/// The up-facing past which snow lies (`cover.wgsl`'s `COVER_SNOW_FACING`).
pub const SNOW_FACING: f32 = 0.55;
/// The up-facing past which sand lies (`cover.wgsl`'s `COVER_SAND_FACING`).
pub const SAND_FACING: f32 = 0.75;
/// The up-facing past which frost lies (`cover.wgsl`'s `COVER_FROST_FACING`): every face but the undersides.
pub const FROST_FACING: f32 = 0.0;
/// The facing below a threshold over which a cover comes in (`cover.wgsl`'s `COVER_SOFT`).
pub const COVER_SOFT: f32 = 0.05;

/// The environment shader's cover constant (`environment.wgsl`): on in the pipelines a frame with a cover draws
/// through, and left out of a bare frame's, which are the shader as it was before cover.
pub(crate) const COVER_CONSTANT: &str = "COVER_SURFACES";
/// The environment shader's glints constant: on in the cover pipelines of a tier whose glints have a strength.
pub(crate) const GLINTS_CONSTANT: &str = "COVER_GLINTS";

/// How strongly snow and frost glint on a tier (M6 V5): the share of their cells that may hold a glint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum Glints {
    /// None: the cover pipelines are built without them.
    Off,
    /// Half the cells: Mobile-High's.
    Half,
    /// Every cell may: the desktops'.
    #[default]
    Full,
}

impl Glints {
    /// The strength the frame's `cover` uniform carries, 0 to 1.
    #[must_use]
    pub fn strength(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Half => 0.5,
            Self::Full => 1.0,
        }
    }
}

/// What the weather's cover draws on a tier (M6 V5, `tiers.ron`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default, deny_unknown_fields)]
pub struct CoverSurfaceSettings {
    /// Whether snow, sand and frost lie on the environment's surfaces: off, no frame draws through the cover
    /// pipelines and none is built.
    pub cover: bool,
    /// How strongly snow and frost glint: [`Glints::Off`] builds the cover pipelines without them.
    pub glints: Glints,
    /// Where the snow and sand patches take their lattice's values (M6 V5e, the [`lattice`] module): from a window
    /// about the camera, hashed past it, on Mobile-High; [`CoverLattice::Hash`] hashes every pixel, the same pixels,
    /// on the other tiers since the window's kill line (line 78).
    pub lattice: CoverLattice,
}

impl Default for CoverSurfaceSettings {
    /// The desktop tiers'.
    fn default() -> Self {
        Self { cover: true, glints: Glints::Full, lattice: CoverLattice::Hash }
    }
}

impl CoverSurfaceSettings {
    /// Checks every knob is in its range, returning the field and what is wrong: every value is.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        Ok(())
    }

    /// Whether the cover pipelines are built with glints (`COVER_GLINTS`).
    #[must_use]
    pub fn glints(&self) -> bool {
        self.glints != Glints::Off
    }

    /// Whether a frame under `weather` with `frost` draws through the cover pipelines: the tier draws cover and
    /// one of snow, sand or frost is above 0.
    #[must_use]
    pub fn covers(&self, weather: &Weather, frost: f32) -> bool {
        self.cover && (weather.is_covered() || frost > 0.0)
    }

    /// The frame's `cover` uniform (frame.wgsl's `FrameUniforms::cover`) for `frost`: x frost held to 0 to 1, y
    /// the glints' strength, zw 0.
    #[must_use]
    pub fn uniform(&self, frost: f32) -> [f32; 4] {
        let frost = if frost > 0.0 { frost.min(1.0) } else { 0.0 };
        [frost, self.glints.strength(), 0.0, 0.0]
    }
}

/// The weather's cover on the frame's surfaces (rule R9), in
/// [`RenderStats::cover_surfaces`](crate::RenderStats).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoverSurfaceStats {
    /// 1 on a frame drawn through the cover pipelines, 0 otherwise.
    pub covered: u32,
    /// 1 on a covered frame whose pipelines glint, 0 otherwise.
    pub glints: u32,
    /// The covered frame's snow, sand and frost, in thousandths: 0 on a bare frame.
    pub snow: u32,
    pub sand: u32,
    pub frost: u32,
}

impl CoverSurfaceStats {
    /// A frame's: `covered` whether it draws through the cover pipelines, `weather` its clamped weather and
    /// `uniform` its `cover` uniform.
    pub(crate) fn of(covered: bool, weather: &Weather, uniform: [f32; 4]) -> Self {
        if !covered {
            return Self::default();
        }
        let thousandths = |share: f32| (share * 1000.0).round() as u32;
        Self {
            covered: 1,
            glints: u32::from(uniform[1] > 0.0),
            snow: thousandths(weather.snow),
            sand: thousandths(weather.sand),
            frost: thousandths(uniform[0]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cover.wgsl`'s facing and its layering of the covers on the CPU, for the GPU's to be held to.
    mod model {
        use super::super::{COVER_SOFT, FROST_FACING, SAND_FACING, SNOW_FACING};

        fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
            let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        }

        fn facing(up: f32, threshold: f32) -> f32 {
            smoothstep(threshold - COVER_SOFT, threshold, up)
        }

        /// `surface_cover` out in the open with each share 0 or 1 (`shares`: snow, sand, frost), where the patch
        /// mask is no cover or all of it: what lies on a face whose facing is `up` (snow, sand, frost).
        pub fn cover(up: f32, shares: [f32; 3]) -> [f32; 3] {
            let snow = shares[0] * facing(up, SNOW_FACING);
            let sand = shares[1] * facing(up, SAND_FACING) * (1.0 - snow);
            [snow, sand, shares[2] * facing(up, FROST_FACING)]
        }
    }

    #[test]
    fn the_model_keeps_the_include_s_thresholds() {
        let include = crate::shaders::ShaderFile::Cover.compiled_in();
        for line in [
            format!("const COVER_SNOW_FACING: f32 = {SNOW_FACING:?};"),
            format!("const COVER_SAND_FACING: f32 = {SAND_FACING:?};"),
            format!("const COVER_FROST_FACING: f32 = {FROST_FACING:?};"),
            format!("const COVER_SOFT: f32 = {COVER_SOFT:?};"),
        ] {
            assert!(include.contains(&line), "cover.wgsl has {line}");
        }
        // The cover reads the shelter as far off a face as the wet surfaces do, so a roof's edge is one line.
        let reach = |file: crate::shaders::ShaderFile, name: &str| {
            let text = file.compiled_in();
            let at = text.find(&format!("const {name}: f32 = ")).unwrap_or_else(|| panic!("{name}"));
            text[at..].lines().next().and_then(|line| line.split(" = ").nth(1)).map(str::to_owned)
        };
        assert_eq!(
            reach(crate::shaders::ShaderFile::Cover, "COVER_SHELTER_REACH"),
            reach(crate::shaders::ShaderFile::Environment, "SHELTER_REACH"),
        );
    }

    /// A `const NAME: f32 = value;` of `file`, as the shader declares it.
    fn constant(file: crate::shaders::ShaderFile, name: &str) -> f32 {
        let text = file.compiled_in();
        let at = text.find(&format!("const {name}: f32 = ")).unwrap_or_else(|| panic!("{name}"));
        let line = text[at..].lines().next().expect("a line");
        line.split(" = ").nth(1).and_then(|value| value.trim_end_matches(';').parse().ok()).expect(name)
    }

    #[test]
    fn the_glint_bound_lies_under_the_nearest_a_facet_can_glint() {
        // A facet leans from a unit normal by at most asin of its lean's longest reach (each of three lanes half
        // off), and lights only within acos(GLINT_ALIGN) of the half vector: under the cosine of the two together
        // no cell glints. The bound keeps a margin for rounding.
        let cover = crate::shaders::ShaderFile::Cover;
        let lean = 2.0 * f64::from(constant(cover, "GLINT_LEAN")) * 3f64.sqrt() / 2.0;
        assert!(lean < 1.0, "a facet never leans past the surface");
        let nearest = (lean.asin() + f64::from(constant(cover, "GLINT_ALIGN")).acos()).cos();
        let bound = f64::from(constant(cover, "GLINT_BOUND"));
        assert!(bound < nearest - 0.005, "the bound {bound} against the nearest glint's cosine {nearest}");
        assert!(bound > nearest - 0.05, "the bound {bound} skips most of what can't glint, under {nearest}");
    }

    #[test]
    fn a_frame_covers_by_its_shares_and_the_tier() {
        let settings = CoverSurfaceSettings::default();
        assert!(!settings.covers(&Weather::DRY, 0.0), "bare");
        assert!(
            !settings.covers(&Weather { wetness: 1.0, puddles: 1.0, ice: 1.0, ..Weather::DRY }, 0.0),
            "wet"
        );
        assert!(settings.covers(&Weather { snow: 0.01, ..Weather::DRY }, 0.0));
        assert!(settings.covers(&Weather { sand: 0.01, ..Weather::DRY }, 0.0));
        assert!(settings.covers(&Weather::DRY, 0.01), "frost alone");
        let off = CoverSurfaceSettings { cover: false, ..settings };
        assert!(!off.covers(&Weather { snow: 1.0, ..Weather::DRY }, 1.0), "the tier draws none");
        assert_eq!(settings.uniform(0.4), [0.4, 1.0, 0.0, 0.0]);
        assert_eq!(settings.uniform(f32::NAN), [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(
            CoverSurfaceSettings { glints: Glints::Half, ..settings }.uniform(3.0),
            [1.0, 0.5, 0.0, 0.0]
        );
        assert!(!CoverSurfaceSettings { glints: Glints::Off, ..settings }.glints());
    }

    #[test]
    fn stats_count_a_covered_frame_alone() {
        let weather = Weather { snow: 0.8, sand: 0.25, ..Weather::DRY };
        assert_eq!(
            CoverSurfaceStats::of(true, &weather, [0.4, 0.5, 0.0, 0.0]),
            CoverSurfaceStats { covered: 1, glints: 1, snow: 800, sand: 250, frost: 400 }
        );
        assert_eq!(CoverSurfaceStats::of(true, &weather, [0.0; 4]).glints, 0);
        assert_eq!(
            CoverSurfaceStats::of(false, &weather, [0.4, 1.0, 0.0, 0.0]),
            CoverSurfaceStats::default()
        );
    }

    #[test]
    fn the_model_s_thresholds_are_the_row_s() {
        // Snow on a face at 0.6 and none at 0.5, sand at 0.8 and none at 0.7, frost on a wall and none below.
        let (snow, sand, frost) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!((model::cover(0.5, snow)[0], model::cover(0.6, snow)[0]), (0.0, 1.0));
        assert_eq!((model::cover(0.7, sand)[1], model::cover(0.8, sand)[1]), (0.0, 1.0));
        assert_eq!(model::cover(0.8, [1.0; 3]), [1.0, 0.0, 1.0], "snow lies over sand");
        assert_eq!(
            (model::cover(0.0, frost)[2], model::cover(-0.1, frost)[2]),
            (1.0, 0.0),
            "a wall, an underside"
        );
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn the_include_s_cover_matches_the_cpu_model() {
        // Faces at the row's facings and between, each cover alone and all three at once, at full shares, at
        // patch levels across the mask: at a full share the mask is all cover, whatever its level.
        let ups = [-1.0, -0.1, -0.05, 0.0, 0.3, 0.5, 0.52, 0.55, 0.6, 0.7, 0.72, 0.75, 0.8, 1.0];
        let kinds = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0; 3]];
        let mut inputs = Vec::new();
        for (index, &up) in ups.iter().enumerate() {
            for kind in 0..kinds.len() {
                inputs.push([up, (index as f32 * 0.37 + kind as f32 * 0.21).fract(), kind as f32, 0.0]);
            }
        }
        // The include follows frame.wgsl in its programs, whose shelter read this one never reaches (no map).
        let wgsl = format!(
            "fn shelter_open(map: texture_2d<u32>, shelter: vec4<f32>, probe: vec3<f32>) -> f32 {{ return 1.0; }}\n\
             fn cover_window_level(ground: vec2<f32>) -> f32 {{ return cover_level(ground); }}\n\
             {}\n{}",
            crate::shaders::ShaderFile::Cover.compiled_in(),
            "fn shares(kind: f32) -> vec3<f32> {
                 let alone = vec3<f32>(f32(kind == 0.0), f32(kind == 1.0), f32(kind == 2.0));
                 return select(alone, vec3<f32>(1.0), kind == 3.0);
             }
             fn lanes(c: Cover) -> vec3<f32> {
                 return vec3<f32>(c.snow, c.sand, c.frost);
             }"
        );
        let stamps = crate::shaders::evaluate_on_gpu(
            &wgsl,
            None,
            "vec4<f32>(stamp_snow(0.0, 1.0, input.x, 0.5, 0.0, 1.0),
                       stamp_snow(1.0, 1.0, input.x, 0.5, 0.0, 1.0),
                       stamp_snow(2.0, 1.0, input.x, 0.5, 0.0, 1.0),
                       stamp_snow(2.0, 1.0, input.x, 0.5, 0.0, 0.0))",
            &[[0.48, 0.0, 0.0, 0.0], [0.8, 0.0, 0.0, 0.0]],
        );
        assert_eq!(stamps[0][..2], [0.0; 2]);
        assert!((stamps[0][2] - 0.54993).abs() < 1e-4);
        assert_eq!(stamps[1], [0.0, 1.0, 1.0, 0.0]);
        let results = crate::shaders::evaluate_on_gpu(
            &wgsl,
            None,
            "vec4<f32>(lanes(surface_cover(shares(input.z), input.x, input.y, 0.0, 1.0)), \
             dot(lanes(surface_cover(shares(input.z), input.x, input.y, 0.0, 0.0)), vec3<f32>(1.0)))",
            &inputs,
        );
        for (input, result) in inputs.iter().zip(&results) {
            let expected = model::cover(input[0], kinds[input[2] as usize]);
            for (lane, name) in ["snow", "sand", "frost"].into_iter().enumerate() {
                let error = (result[lane] - expected[lane]).abs();
                let at = (input[0], input[2]);
                assert!(
                    error < 1e-4,
                    "{name} at facing, kind {at:?}: {} against {}",
                    result[lane],
                    expected[lane]
                );
            }
            assert_eq!(result[3], 0.0, "nothing under a roof, at facing {}", input[0]);
        }
        // The row's points, exactly.
        let at = |up: f32, kind: usize| {
            let index = ups.iter().position(|&u| u == up).expect("listed") * kinds.len() + kind;
            results[index]
        };
        assert_eq!((at(0.5, 0)[0], at(0.6, 0)[0]), (0.0, 1.0), "snow");
        assert_eq!((at(0.7, 1)[1], at(0.8, 1)[1]), (0.0, 1.0), "sand");
        assert_eq!((at(0.0, 2)[2], at(-0.1, 2)[2]), (1.0, 0.0), "frost on a wall, none beneath");
    }
    #[test]
    #[ignore = "needs a GPU"]
    fn the_glint_bound_skips_only_what_never_glints() {
        // `cover_glint` against its body without the bound (M6 V5c), on unit normals with half vectors 30° to 50°
        // off them, across the bound's 46°, each in 64 cells over 40 m: every result the same to the bit, and
        // glints past 40°, so the comparison reaches the bound.
        let wgsl = format!(
            "fn shelter_open(map: texture_2d<u32>, shelter: vec4<f32>, probe: vec3<f32>) -> f32 {{ return 1.0; }}\n\
             fn cover_window_level(ground: vec2<f32>) -> f32 {{ return cover_level(ground); }}\n\
             {}\n{}",
            crate::shaders::ShaderFile::Cover.compiled_in(),
            "fn unbounded_glint(position: vec3<f32>, normal: vec3<f32>, view_dir: vec3<f32>, light_dir: vec3<f32>) -> f32 {
                 let cell = vec3<i32>(floor(position / GLINT_CELL));
                 if cover_hash(cell, 2u) >= GLINT_CHANCE {
                     return 0.0;
                 }
                 let lean = vec3<f32>(cover_hash(cell, 3u), cover_hash(cell, 4u), cover_hash(cell, 5u)) - 0.5;
                 let facet = normalize(normal + 2.0 * GLINT_LEAN * lean);
                 let half_vector = normalize(view_dir + light_dir);
                 return smoothstep(GLINT_ALIGN, GLINT_ALIGN + GLINT_EDGE, dot(facet, half_vector));
             }
             fn random(index: f32, salt: u32) -> f32 {
                 return cover_hash(vec3<i32>(i32(index), 7, 11), salt);
             }
             fn sphere(a: f32, b: f32) -> vec3<f32> {
                 let y = 2.0 * a - 1.0;
                 let r = sqrt(max(1.0 - y * y, 0.0));
                 return vec3<f32>(r * cos(6.2831853 * b), y, r * sin(6.2831853 * b));
             }
             // Over 64 cells: the results that differ, the glints, and the least cosine between the normal and
             // the half vector of a glint.
             fn glints(input: vec4<f32>) -> vec4<f32> {
                 let i = input.x;
                 let normal = sphere(random(i, 10u), random(i, 11u));
                 let side = normalize(cross(normal, sphere(random(i, 12u), random(i, 13u))));
                 let half_vector = cos(input.y) * normal + sin(input.y) * side;
                 let light = normalize(half_vector + 0.7 * sphere(random(i, 14u), random(i, 15u)));
                 let view = 2.0 * dot(light, half_vector) * half_vector - light;
                 let corner = 40.0 * vec3<f32>(random(i, 16u), random(i, 17u), random(i, 18u));
                 var differ = 0.0;
                 var lit = 0.0;
                 var least = 1.0;
                 for (var k = 0; k < 64; k++) {
                     let position = corner + GLINT_CELL * vec3<f32>(f32(k % 4), f32((k / 4) % 4), f32(k / 16));
                     let bounded = cover_glint(position, normal, view, light, 0.0, 1.0);
                     let reference = unbounded_glint(position, normal, view, light);
                     differ += select(0.0, 1.0, bitcast<u32>(bounded) != bitcast<u32>(reference));
                     if reference > 0.0 {
                         lit += 1.0;
                         least = min(least, dot(normal, normalize(view + light)));
                     }
                 }
                 return vec4<f32>(differ, lit, least, 0.0);
             }"
        );
        let count = 60_000;
        let inputs: Vec<[f32; 4]> = (0..count)
            .map(|index| {
                let degrees = 30.0 + 20.0 * index as f32 / count as f32;
                [index as f32, degrees.to_radians(), 0.0, 0.0]
            })
            .collect();
        let results = crate::shaders::evaluate_on_gpu(&wgsl, None, "glints(input)", &inputs);
        let mut far = 0.0;
        let mut least = 1.0f32;
        for (input, result) in inputs.iter().zip(&results) {
            assert_eq!(
                result[0],
                0.0,
                "{} cells differ at {}° off the normal",
                result[0],
                input[1].to_degrees()
            );
            if input[1].to_degrees() > 40.0 {
                far += result[1];
            }
            least = least.min(result[2]);
        }
        assert!(far > 0.0, "glints past 40°, so the comparison reaches the bound");
        // A bound at 0.76, about 6° tighter, would cut some of them: the comparison above would catch it.
        assert!(least < 0.76, "a glint lit at a cosine of {least}, under a wrong bound of 0.76");
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn below_the_patches_gate_no_patch_lies() {
        // `open_cover` (the surfaces', COVER_SOFT) and terrain's `terrain_cover` (TERRAIN_COVER_SOFT) on faces at and
        // under `cover_patch_floor`, at levels and widths across the mask: snow and sand 0 to the bit, so skipping the
        // level there changes nothing (M6 V5c). Just past the facing where a patch starts (the floor plus its margin
        // and 0.005), a full patch lies: a floor that much higher would skip covered pixels, and this would fail.
        let wgsl = format!(
            "fn shelter_open(map: texture_2d<u32>, shelter: vec4<f32>, probe: vec3<f32>) -> f32 {{ return 1.0; }}\n\
             fn cover_window_level(ground: vec2<f32>) -> f32 {{ return cover_level(ground); }}\n\
             {}\n{}",
            crate::shaders::ShaderFile::Cover.compiled_in(),
            "fn patches(shares: vec3<f32>, ground: bool, up: f32, level: f32, width: f32) -> f32 {
                 var c = open_cover(shares, up, level, width);
                 if ground {
                     c = terrain_cover(shares, up, level, width);
                 }
                 return c.snow + c.sand;
             }
             fn gated(input: vec4<f32>) -> vec4<f32> {
                 let shares = select(vec3<f32>(0.0, input.w, 0.0), vec3<f32>(input.w, input.w, 0.0), input.z >= 1.0);
                 let ground = fract(input.z) > 0.25;
                 let soft = select(COVER_SOFT, TERRAIN_COVER_SOFT, ground);
                 let lowest = cover_patch_floor(shares, soft);
                 let below = patches(shares, ground, lowest - input.x, input.y, fract(input.y * 7.0));
                 let past = patches(shares, ground, lowest + COVER_GATE_MARGIN + 0.005, 0.0, 0.0);
                 return vec4<f32>(below, past, lowest, 0.0);
             }"
        );
        let mut inputs = Vec::new();
        for step in 0..840 {
            let below = [0.0, 1e-6, 1e-3, 0.01, 0.1, 0.5, 1.0][step % 7];
            let level = (step as f32 * 0.618).fract();
            // z: snow and sand (1) or sand alone (0), on the surfaces (+0) or the ground (+0.5).
            let kind = (step % 2) as f32 + [0.0, 0.5][(step / 2) % 2];
            inputs.push([below, level, kind, [0.1, 0.5, 1.0][(step / 4) % 3]]);
        }
        let results = crate::shaders::evaluate_on_gpu(&wgsl, None, "gated(input)", &inputs);
        for (input, result) in inputs.iter().zip(&results) {
            assert_eq!(result[0].to_bits(), 0, "a patch under the floor {} (kind {})", result[2], input[2]);
            if input[3] >= 1.0 {
                assert!(
                    result[1] > 0.0,
                    "a full patch just past the floor {} (kind {})",
                    result[2],
                    input[2]
                );
            }
        }
    }
}
