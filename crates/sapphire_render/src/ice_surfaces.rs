//! Ice (M6 V6, spec §5.12 "As built (M6 V6)"): a frozen water body drawn as a sheet of ice.
//!
//! # What it draws
//!
//! A body whose surface is `Frozen` (`sapphire_zone::water::WaterSurface`, M6 W2; [`WaterLook::frozen`]) leaves the
//! water family's draws and draws as ice: its cooked water mesh, opaque, flat (no waves, ripples or refraction),
//! through the ice's pipelines, the environment's shader built with `ICE_SURFACES` (`environment.wgsl`'s `vs_ice`
//! and `fs_environment`, `ice.wgsl`'s functions), in the main pass after terrain, and in the scene prepass, last,
//! where something reads that pass (below). Its look is the environment's lighting over an ice material the
//! renderer makes in code from the body's water material
//! ([`ice_material`]: the water's middle band as the ice's tint, a little rougher than the water, its highlight
//! held under [`ICE_SPECULAR_CLAMP`]), so no asset names it. Over that, `ice.wgsl`:
//!
//! - **The top:** pale where the ice is cloudy and showing its depth where it's clear, in broad world-space patches;
//!   flat and glossy, mirroring its probe and the sky.
//! - **Depth under it:** parallax layers at fixed depths under the top, read along the view's ray bent into the
//!   ice: cracks in the first, bubbles in the others, generated, each fading to its mean where a pixel is wider
//!   than its features.
//! - **Glints:** the cover's flat-topped glints (M6 V5, `cover.wgsl`) on the top in the key light, at the tier's
//!   glint strength (`frame.cover.y`).
//! - **From below,** a dark underside: the pipeline culls nothing, and a sheet seen from under it shades dark,
//!   facing down.
//!
//! **In the scene prepass,** on a tier that reads it (temporal AA, GTAO, depth of field), the ice draws last
//! (`vs_ice_prepass`): its plane's depth, computed as the main pass computes it, an up normal, the camera's motion
//! over a sheet that doesn't move and an outline mask of 0. Temporal AA reprojects, depth of field focuses and GTAO
//! occludes at the ice's surface, not at the bed up to 2.5 m under it. In the main pass the ice tests `Greater` and
//! writes depth, so what draws after it and lies behind it stays hidden; on a frame whose main pass loads the
//! prepass's depth (M5 D10), which holds the ice's own, it draws through its `Equal` twin with the tie bit instead
//! (M6 F5), as terrain does, so where terrain ties it at the shore the first drawn keeps the pixel, as in the
//! prepass. **GTAO applies to the ice:** the depth it reads there is the ice's, so a bank or a rock frozen in
//! darkens the ice's ambient as it darkens the snow beside it, and an open sheet reads unoccluded, as it should. On
//! the tiers that list lights by instance it takes no local light.
//!
//! **A freezing state freezes no lake** (V6's open item, its default): only an authored `Frozen` body is ice, since
//! the simulation's swim reads the surface's kind; the weather's ice share frosts surfaces through the cover.
//!
//! # Pipelines
//!
//! Up to three (`IcePipelines`), built together and only for a shown frozen body: the main pass's, its `Equal`
//! twin where the main pass may take the prepass's depth (no shipped tier), and the prepass's where the renderer
//! reads that pass, so two on the desktops and Mobile-High and one on Mobile-Low. They're built at the first one
//! shown, or by a load whose inventory names `ice` ([`PipelineInventory::ice`](crate::PipelineInventory::ice)),
//! and again, all of them, when the shader sources, the ambient or fog volumes' constants or the prepass's reading
//! change (a zone with fog volumes builds them twice at its load, as terrain's); a zone without ice builds none,
//! and a tier with [`IceSurfaceSettings::ice`] off builds none and draws frozen bodies not at all.
//!
//! # Tiers
//!
//! [`IceSurfaceSettings`], `tiers.ron`'s `ice_surfaces`: 3, 3, 2 and 1 parallax layers (`ICE_LAYERS`); glints as
//! the tier's cover glints (full, full, half, none). `--ice off` (`dev` sandboxes) is the arm the `ice-pond` probe
//! prices the ice against.
//!
//! # Counters (R9)
//!
//! [`IceSurfaceStats`] in `RenderStats::ice_surfaces`: whether the frame drew ice, the frozen bodies it drew, their
//! triangles, the screen pixels their bounds cover (an upper bound of the ice's pixels) and the pipelines built.
//!
//! [`WaterLook::frozen`]: crate::WaterLook::frozen

use bevy_reflect::Reflect;
use sapphire_assets::material::{AlignedVec, EnvironmentMaterial, Material, WaterParams};
use sapphire_assets::texture::Swizzle;
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::RenderError;

/// The environment shader's ice constant (`environment.wgsl`): on in the ice's pipelines alone.
pub(crate) const ICE_CONSTANT: &str = "ICE_SURFACES";
/// The environment shader's count of parallax layers under the ice's top (`environment.wgsl`'s `ICE_LAYERS`).
pub(crate) const LAYERS_CONSTANT: &str = "ICE_LAYERS";

/// The crack cells' hash's constants (`ice.wgsl`'s `ICE_PCG_MULTIPLIER`, `ICE_PCG_INCREMENT`, `ICE_PCG_OUTPUT`):
/// PCG's step and output permutation (M6 Z3).
#[cfg(test)]
pub(crate) const CRACK_PCG: [u32; 3] = [747_796_405, 2_891_336_453, 277_803_737];

/// `ice.wgsl`'s `ice_pcg`: u32 arithmetic alone, so every backend agrees on it.
#[cfg(test)]
fn crack_pcg(value: u32) -> u32 {
    let [multiplier, increment, output] = CRACK_PCG;
    let state = value.wrapping_mul(multiplier).wrapping_add(increment);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(output);
    (word >> 22) ^ word
}

/// A crack cell's hash from its integer coordinates on the sheet (`ice.wgsl`'s `ice_crack_cell`, M6 Z3): its point's
/// jitter is the low and high 16 bits, and an edge's value the two cells' hashes' XOR hashed again
/// ([`crack_pair`]). Line 47's WARP drew one regular net of equally faint lines before it; this hash is the fix
/// under test there.
#[cfg(test)]
pub(crate) fn crack_cell([x, z]: [i32; 2]) -> u32 {
    crack_pcg(x.cast_unsigned() ^ crack_pcg(z.cast_unsigned()))
}

/// The value both cells on an edge give it, 0 to 1 (`ice.wgsl`'s `ice_crack_pair`): it cracks below
/// `ICE_CRACK_KEPT`.
#[cfg(test)]
pub(crate) fn crack_pair(a: u32, b: u32) -> f32 {
    (crack_pcg(a ^ b) >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// The specular clamp of every ice material (a multiple of the light's radiance): the key light's highlight on the
/// sheet is held under it, a painted glint rather than the sun's disc.
pub const ICE_SPECULAR_CLAMP: f32 = 0.6;
/// How much rougher ice is than the water it froze from, and the least and most roughness it takes.
const ROUGHENING: f32 = 0.06;
const ROUGHNESS: (f32, f32) = (0.1, 0.45);
/// The ice material's wrap: a soft falloff on the lit side, as painted snow and ice take light.
const WRAP: f32 = 0.3;
/// The least luminance of the ice's tint (M6 H8a): ice scatters, so it is never darker than the renderer's own water's
/// middle band (about 0.3) would make it; a dark preset's (a pond's) is lifted to it, hue kept.
const ICE_LEAST_LUMINANCE: f32 = 0.29;

/// What ice draws on a tier (M6 V6, `tiers.ron`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default, deny_unknown_fields)]
pub struct IceSurfaceSettings {
    /// Whether a frozen body draws as ice: off, none draws and the ice's pipelines aren't built.
    pub ice: bool,
    /// How many parallax layers lie under the top, 1 to [`Self::MAX_LAYERS`]: cracks, then bubbles, then larger
    /// bubbles deeper.
    pub layers: u8,
}

impl Default for IceSurfaceSettings {
    /// The desktop tiers'.
    fn default() -> Self {
        Self { ice: true, layers: Self::MAX_LAYERS }
    }
}

impl IceSurfaceSettings {
    /// The most parallax layers (`ice.wgsl`'s `ICE_DEPTHS`).
    pub const MAX_LAYERS: u8 = 3;

    /// Checks every knob is in its range, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if !(1..=Self::MAX_LAYERS).contains(&self.layers) {
            return Err(("ice_surfaces.layers", "must be 1 to 3"));
        }
        Ok(())
    }

    /// The ice's pipelines' own constants: ice on and its layers.
    pub(crate) fn constants(self) -> [(&'static str, f64); 2] {
        [(ICE_CONSTANT, 1.0), (LAYERS_CONSTANT, f64::from(self.layers.clamp(1, Self::MAX_LAYERS)))]
    }
}

/// The ice material a frozen body draws with, made from its water material's block (`water`): the water's middle
/// band its tint, lifted to a luminance of 0.29 if darker (`ICE_LEAST_LUMINANCE`), its roughness a little more than
/// the water's, its highlight held under [`ICE_SPECULAR_CLAMP`]. An environment material, as the ice's pipelines
/// shade the environment's way.
#[must_use]
pub fn ice_material(water: &WaterParams) -> EnvironmentMaterial {
    let [r, g, b, _] = water.middle;
    let luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let [r, g, b] = if luminance >= ICE_LEAST_LUMINANCE {
        [r, g, b]
    } else if luminance > 0.0 {
        let lift = ICE_LEAST_LUMINANCE / luminance;
        if lift.is_finite() {
            [r * lift, g * lift, b * lift]
        } else {
            // A subnormal tint can overflow the lift.
            [r, g, b].map(|channel| channel / luminance * ICE_LEAST_LUMINANCE)
        }
    } else {
        [ICE_LEAST_LUMINANCE; 3]
    };
    let roughness = (water.surface[2] + ROUGHENING).clamp(ROUGHNESS.0, ROUGHNESS.1);
    EnvironmentMaterial {
        base_color: [r, g, b, 1.0],
        roughness,
        specular_clamp: ICE_SPECULAR_CLAMP,
        wrap: WRAP,
        ..EnvironmentMaterial::default()
    }
}

/// `made`, an ice material ([`ice_material`]), cooked as the material store takes one: no texture.
pub(crate) fn cooked_ice(made: &EnvironmentMaterial) -> Result<AlignedVec, RenderError> {
    let slots = [Swizzle::IDENTITY; EnvironmentMaterial::TEXTURE_SLOTS.len()];
    Material::from_document(made, &slots)?
        .to_cooked()
        .map_err(|error| RenderError::InvalidMaterial(error.into()))
}

/// Ice on the frame (rule R9), in [`RenderStats::ice_surfaces`](crate::RenderStats).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IceSurfaceStats {
    /// 1 on a frame that drew ice, 0 otherwise.
    pub frames: u32,
    /// Frozen bodies drawn as ice: a call each.
    pub draws: u32,
    /// Their triangles.
    pub triangles: u64,
    /// The main view's pixels their bounds cover, held to the view: an upper bound of the pixels the ice shades.
    pub bound_pixels: u64,
    /// The ice's pipelines, once built: 0, or the main pass's, its `Equal` twin where the main pass may take the
    /// scene prepass's depth, and the prepass's where the renderer reads that pass.
    pub pipelines: u32,
}

/// The ice's pipelines (M6 V6), built together: the main pass's, its `Equal` twin where the main pass may take the
/// scene prepass's depth, and the scene prepass's where the renderer reads that pass.
#[derive(Debug)]
pub(crate) struct IcePipelines {
    /// The main pass's: `vs_ice` and `fs_environment` with the ice's constants, testing `Greater` and writing depth.
    pub(crate) main: wgpu::RenderPipeline,
    /// The same, testing `Equal` with the tie bit and writing no depth (M6 F5), for a frame whose main pass loads
    /// the scene prepass's depth: `None` on a renderer whose main pass never does.
    pub(crate) twin: Option<wgpu::RenderPipeline>,
    /// The scene prepass's (`vs_ice_prepass`), `None` on a renderer that doesn't read that pass.
    pub(crate) prepass: Option<wgpu::RenderPipeline>,
}

impl IcePipelines {
    /// How many there are: 1 to 3.
    pub(crate) fn count(&self) -> u32 {
        1 + u32::from(self.twin.is_some()) + u32::from(self.prepass.is_some())
    }

    /// What the main pass draws the ice through: the twin on a frame whose main pass loads the scene prepass's
    /// depth (`equal`), as terrain's, else the main one.
    pub(crate) fn drawn(&self, equal: bool) -> &wgpu::RenderPipeline {
        self.twin.as_ref().filter(|_| equal).unwrap_or(&self.main)
    }
}

#[cfg(test)]
mod tests {
    use sapphire_assets::material::{MaterialDocument, WaterMaterial};

    use super::*;

    /// [`crack_cell`] at three cells: a change to the hash moves every crack golden.
    const PINNED: [u32; 3] = [817_759_070, 3_487_209_284, 909_439_357];

    /// Every shipped tier's layers (M6 V6's row: 3, 3, 2 and 1), each in range, and their constant.
    #[test]
    fn the_tiers_take_three_three_two_and_one_layers() {
        let layers: Vec<u8> = crate::quality::TierTable::shipped()
            .tiers()
            .iter()
            .map(|tier| {
                let ice = tier.render_settings().ice_surfaces;
                assert!(ice.ice && ice.validate().is_ok(), "{:?}", tier.id);
                ice.layers
            })
            .collect();
        assert_eq!(layers, [3, 3, 2, 1]);
        assert_eq!(IceSurfaceSettings::default().constants(), [(ICE_CONSTANT, 1.0), (LAYERS_CONSTANT, 3.0)]);
        for layers in [0, 4] {
            let settings = IceSurfaceSettings { layers, ..IceSurfaceSettings::default() };
            assert_eq!(settings.validate().unwrap_err().0, "ice_surfaces.layers");
        }
    }

    /// The cracks' cells hash by integers alone (M6 Z3): a block of cells' points spread over their cells rather than
    /// standing on a lattice, an edge's value is the same from either side, the edges that crack come to
    /// `ICE_CRACK_KEPT` (0.55) of them, so they end where they meet rather than close into a net, and the hash is
    /// pinned, so `ice.wgsl`'s (held to [`CRACK_PCG`] by `shaders`' tests) draws the same net.
    #[test]
    fn the_cracks_hash_their_cells_by_integers_alone() {
        let (mut jitter, mut kept, mut edges) = (Vec::new(), 0, 0);
        for z in -40..40 {
            for x in -40..40 {
                let hash = crack_cell([x, z]);
                jitter.push([(hash & 0xffff) as f32 / 65536.0, (hash >> 16) as f32 / 65536.0]);
                for next in [[x + 1, z], [x, z + 1]] {
                    let other = crack_cell(next);
                    assert_eq!(crack_pair(hash, other), crack_pair(other, hash));
                    kept += u32::from(crack_pair(hash, other) < 0.55);
                    edges += 1;
                }
            }
        }
        for axis in 0..2 {
            let mean = jitter.iter().map(|point| point[axis]).sum::<f32>() / jitter.len() as f32;
            let spread = (jitter.iter().map(|point| (point[axis] - mean).powi(2)).sum::<f32>()
                / jitter.len() as f32)
                .sqrt();
            // A uniform jitter's mean is 0.5 and its spread 0.289.
            assert!(
                (mean - 0.5).abs() < 0.02 && (spread - 0.289).abs() < 0.02,
                "axis {axis}: {mean}, {spread}"
            );
        }
        let share = kept as f32 / edges as f32;
        assert!((share - 0.55).abs() < 0.02, "{kept} of {edges} edges crack");
        assert_eq!([crack_cell([0, 0]), crack_cell([-1, 3]), crack_cell([7, -2])], PINNED);
    }

    /// The ice takes its tint from its water's middle band and its gloss from the water's roughness, held in its
    /// range, and is a valid environment material.
    #[test]
    fn the_ice_material_is_made_from_its_waters() {
        let water = WaterMaterial::default();
        let params = water.gpu_params(&[Swizzle::IDENTITY; WaterMaterial::TEXTURE_SLOTS.len()]);
        let ice = ice_material(&params);
        let [r, g, b] = water.bands.middle;
        assert_eq!(ice.base_color, [r, g, b, 1.0]);
        assert!((ice.roughness - (water.roughness + ROUGHENING)).abs() < 1e-6);
        assert_eq!(ice.specular_clamp, ICE_SPECULAR_CLAMP);
        assert!(ice.validate().is_ok());
        // A dark middle band, a pond's, is lifted to the least luminance, its hue kept.
        let dark = WaterParams { middle: [0.02, 0.26, 0.27, 1.0], ..params };
        let [r, g, b, _] = ice_material(&dark).base_color;
        assert!((0.2126 * r + 0.7152 * g + 0.0722 * b - ICE_LEAST_LUMINANCE).abs() < 1e-5);
        assert!((g / b - 0.26 / 0.27).abs() < 1e-5);
        let black = WaterParams { middle: [0.0; 4], ..params };
        assert_eq!(ice_material(&black).base_color[..3], [ICE_LEAST_LUMINANCE; 3]);
        let mirror = WaterParams { surface: [0.0; 4], ..params };
        assert_eq!(ice_material(&mirror).roughness, ROUGHNESS.0);
    }
}
