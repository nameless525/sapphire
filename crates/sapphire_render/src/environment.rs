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
}
