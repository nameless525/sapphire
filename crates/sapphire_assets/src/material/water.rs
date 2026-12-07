//! The water family (M6 W3b): the painted look of a lake's or a river's surface, drawn by the renderer's water
//! shader (`sapphire_render`'s `water` module, `shaders/water.wgsl`) over each body's cooked mesh and info texture
//! (`sapphire_zone::water::drawn`).
//!
//! The look is painted, not simulated: **depth bands** (the bed's colour through the shallows, a middle and a
//! deep colour, or a row of a ramp across depth), **alpha by depth** (clear at the shore, whole past
//! `clear_depth`), a **foam line** along the shore by the cooked shore distance, **two scrolling normal maps** (one
//! on Mobile-Low), **sparkles** (footprint-sized glints of the sun where a cell's hash passes a threshold) and the
//! body's **reflection probe, or the sky**. Its depth is the scene's where the frame has a readable depth, and the
//! info texture's cooked bed depth everywhere.
//!
//! The renderer reads the block on the CPU, one body at a time, and folds it into the body's own uniforms, as
//! the sky does its family's: the family's GPU buffer is never bound. A body naming no material draws with the
//! renderer's own, [`WaterMaterial::default`].

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use sapphire_reflect::Versioned;
use sapphire_serialize::ReflectDocument;
use serde::{Deserialize, Serialize};

use super::common::{bound_bits, color, gpu_block, invalid, non_negative, pack_swizzles, unit, whole_cycles};
use super::{MaterialDocument, MaterialError, MaterialFamily, MaterialFlags, TextureSlot, TextureUsage};
use crate::AssetId;
use crate::texture::Swizzle;

/// The most rows a ramp holds (`AnimeCharacterMaterial`'s ramps: 16), so the most a band row may be.
pub const MAX_BAND_ROW: u32 = 15;

/// A water material, as a document (`sapphire::render::WaterMaterial`, version 1). Colours are linear.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[reflect(Document)]
#[serde(default)]
pub struct WaterMaterial {
    /// The depth bands, from the shore down: the bed's colour through the shallows (the band the phones leave
    /// out), the middle and the deep.
    pub bands: DepthBands,
    /// The bands as a ramp's row in place of the three colours: `bands.row` of this ramp, its `u` running from
    /// the shore (0) to `bands.ramp_depth` metres down (1). Unbound, the three colours.
    pub band_map: Option<AssetId>,
    /// How deep the water is before nothing shows through it, metres: its alpha rises from 0 at the shore to 1
    /// here, as `t(2 − t)` of the share `t` of it, so the edge fades in softly and the shallows tint at once.
    pub clear_depth: f32,
    /// The foam line along the shore.
    pub foam: Foam,
    /// The ripples: a tangent-space normal map, read twice at two sizes scrolling two ways (once on Mobile-Low).
    /// Unbound, the renderer's own ripples, a sum of gradient noise, stand in.
    pub normal_map: Option<AssetId>,
    pub ripples: [Ripples; 2],
    /// How far the ripples bend the normal, 0 (a mirror) to 1.
    pub ripple_strength: f32,
    /// The surface's perceptual roughness, which blurs what it reflects: 0 to 1.
    pub roughness: f32,
    /// How much of the probe's or the sky's light it reflects at its strongest, 0 to 1: Fresnel's share of it
    /// reaches this at a grazing view.
    pub reflection: f32,
    pub sparkles: Sparkles,
    /// The sun's glint on the surface, painted: its colour, strength and size, and the bands it steps in.
    pub highlight: Highlight,
}

impl Versioned for WaterMaterial {
    const VERSION: u32 = 1;
}

impl Default for WaterMaterial {
    /// The renderer's own look: a clear green-blue lake over a sandy bed, a thin white foam line, slow ripples and
    /// small sparkles.
    fn default() -> Self {
        Self {
            bands: DepthBands::default(),
            band_map: None,
            clear_depth: 2.5,
            foam: Foam::default(),
            normal_map: None,
            ripples: [
                Ripples { size: 3.0, scroll: [0.05, 0.03] },
                Ripples { size: 1.3, scroll: [-0.04, 0.06] },
            ],
            ripple_strength: 0.35,
            roughness: 0.08,
            reflection: 1.0,
            sparkles: Sparkles::default(),
            highlight: Highlight::default(),
        }
    }
}

/// The sun's glint on the water ([`WaterMaterial::highlight`]), as the reference games paint it rather than as a
/// plain specular lobe: a colour and strength over the sun's light, a size against the surface's roughness, and
/// optionally hard steps. The default is the renderer's own look: white, at full strength, the roughness's size,
/// smooth.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default)]
pub struct Highlight {
    /// Its tint, linear RGB 0 to 1.
    pub color: [f32; 3],
    /// How bright it is, a multiple of the renderer's own glint, 0 or more (0 draws none).
    pub intensity: f32,
    /// How wide it spreads, a multiple of the roughness, 0.25 to 8.
    pub size: f32,
    /// The bands it steps in, 0 (smooth) to [`MAX_HIGHLIGHT_STEPS`]: a stepped glint reads as painted.
    pub steps: u32,
}

/// The most bands a stepped highlight has.
pub const MAX_HIGHLIGHT_STEPS: u32 = 8;

impl Default for Highlight {
    fn default() -> Self {
        Self { color: [1.0, 1.0, 1.0], intensity: 1.0, size: 1.0, steps: 0 }
    }
}

/// The depth bands ([`WaterMaterial::bands`]): each band's colour holds from its depth to the next's, their
/// edges `softness` metres wide, as a painted pool reads.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default)]
pub struct DepthBands {
    /// The bed's colour through the shallows, from the shore down to `middle_depth`.
    pub bed: [f32; 3],
    pub middle: [f32; 3],
    /// Where the middle band begins, metres under the surface.
    pub middle_depth: f32,
    pub deep: [f32; 3],
    /// Where the deep band begins: at least `middle_depth`.
    pub deep_depth: f32,
    /// How wide each band's edge is, metres.
    pub softness: f32,
    /// With a band map: its row, 0 to [`MAX_BAND_ROW`].
    pub row: u32,
    /// With a band map: the depth its last texel stands for, metres, above 0.
    pub ramp_depth: f32,
}

impl Default for DepthBands {
    fn default() -> Self {
        Self {
            bed: [0.42, 0.52, 0.40],
            middle: [0.07, 0.36, 0.38],
            middle_depth: 0.6,
            deep: [0.015, 0.11, 0.20],
            deep_depth: 2.2,
            softness: 0.25,
            row: 0,
            ramp_depth: 4.0,
        }
    }
}

/// The foam line ([`WaterMaterial::foam`]): `color` from the shore out to `width` metres, fading over its last
/// `softness` metres; a width of 0 draws none.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default)]
pub struct Foam {
    pub color: [f32; 3],
    pub width: f32,
    pub softness: f32,
}

impl Default for Foam {
    fn default() -> Self {
        Self { color: [0.9, 0.95, 0.95], width: 0.35, softness: 0.2 }
    }
}

/// One layer of ripples ([`WaterMaterial::ripples`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default)]
pub struct Ripples {
    /// How wide one repeat of the normal map is, metres, above 0.
    pub size: f32,
    /// How far it drifts, metres a second, along the surface's UV (a river's runs with its flow). The renderer
    /// rounds it to whole repeats an hour, so it never jumps when the shaders' clock wraps.
    pub scroll: [f32; 2],
}

impl Default for Ripples {
    fn default() -> Self {
        Self { size: 2.0, scroll: [0.05, 0.0] }
    }
}

/// The sparkles ([`WaterMaterial::sparkles`]): the sun's glints, one in a cell of `size` metres where the cell's
/// hash passes `threshold` and its ripple faces the sun; `intensity` 0 draws none.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default)]
pub struct Sparkles {
    /// A glint's footprint, metres, above 0.
    pub size: f32,
    /// The share of cells that never glint, 0 to 1.
    pub threshold: f32,
    /// How bright a glint is, a multiple of the sun's light.
    pub intensity: f32,
}

impl Default for Sparkles {
    fn default() -> Self {
        Self { size: 0.12, threshold: 0.82, intensity: 6.0 }
    }
}

/// The water family's GPU block (WGSL `WaterParams`). 176 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct WaterParams {
    /// RGB: the bed band; A: where the middle band begins.
    pub bed: [f32; 4],
    /// RGB: the middle band; A: where the deep band begins.
    pub middle: [f32; 4],
    /// RGB: the deep band; A: the bands' edge width.
    pub deep: [f32; 4],
    /// x: the clear depth; y: the band map's depth; z: the band map's row as a float; w: the highlight's size.
    pub depths: [f32; 4],
    /// RGB: the foam; A: its width.
    pub foam: [f32; 4],
    /// x: the foam's softness; y: the ripples' strength; z: the roughness; w: the reflection.
    pub surface: [f32; 4],
    /// x, y: the two ripple layers' sizes, metres; z: the highlight's intensity; w: its steps, as a float.
    pub ripple_sizes: [f32; 4],
    /// xy: the first layer's drift, zw: the second's, in repeats a second, whole cycles an hour.
    pub ripple_scroll: [f32; 4],
    /// x: the sparkles' size; y: their threshold; z: their intensity; w: 0.
    pub sparkles: [f32; 4],
    /// x: flags (bit `i` for texture slot `i`); y: the highlight's colour, RGBA8 unorm (`unpack4x8unorm`).
    pub modes: [u32; 4],
    /// Each texture slot's swizzle code, two to a word.
    pub swizzles: [u32; 4],
}

gpu_block!(WaterParams { bed, middle, deep, depths, foam, surface, ripple_sizes, ripple_scroll, sparkles });

impl WaterMaterial {
    pub const BAND_MAP: usize = 0;
    pub const NORMAL_MAP: usize = 1;

    /// The family's texture slots, in binding order.
    pub const TEXTURE_SLOTS: &[TextureSlot] = &[
        TextureSlot { name: "band_map", usage: TextureUsage::Ramp },
        TextureSlot { name: "normal_map", usage: TextureUsage::Normal },
    ];

    /// The GPU block, given the swizzle of each slot's texture.
    pub fn gpu_params(&self, swizzles: &[Swizzle]) -> WaterParams {
        let bands = &self.bands;
        let [near, far] = self.ripples;
        // A drift in metres a second is `scroll / size` repeats a second, held to whole cycles an hour.
        let rate =
            |ripples: Ripples, axis: usize| whole_cycles(f64::from(ripples.scroll[axis] / ripples.size), 1);
        WaterParams {
            bed: rgb_w(bands.bed, bands.middle_depth),
            middle: rgb_w(bands.middle, bands.deep_depth),
            deep: rgb_w(bands.deep, bands.softness),
            depths: [self.clear_depth, bands.ramp_depth, bands.row as f32, self.highlight.size],
            foam: rgb_w(self.foam.color, self.foam.width),
            surface: [self.foam.softness, self.ripple_strength, self.roughness, self.reflection],
            ripple_sizes: [near.size, far.size, self.highlight.intensity, self.highlight.steps as f32],
            ripple_scroll: [rate(near, 0), rate(near, 1), rate(far, 0), rate(far, 1)],
            sparkles: [self.sparkles.size, self.sparkles.threshold, self.sparkles.intensity, 0.0],
            modes: [bound_bits(&self.textures()), unorm8(self.highlight.color), 0, 0],
            swizzles: pack_swizzles(swizzles),
        }
    }
}

/// `rgb` as RGBA8 unorm in a word, red lowest, alpha 1, as WGSL's `unpack4x8unorm` reads it.
fn unorm8(rgb: [f32; 3]) -> u32 {
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
    byte(rgb[0]) | byte(rgb[1]) << 8 | byte(rgb[2]) << 16 | 255 << 24
}

fn rgb_w(rgb: [f32; 3], w: f32) -> [f32; 4] {
    [rgb[0], rgb[1], rgb[2], w]
}

/// `value` above 0 and finite.
fn positive(field: &str, value: f32) -> Result<(), MaterialError> {
    if value.is_finite() && value > 0.0 { Ok(()) } else { Err(invalid(field, "must be finite and above 0")) }
}

impl MaterialDocument for WaterMaterial {
    const FAMILY: MaterialFamily = MaterialFamily::Water;

    fn validate(&self) -> Result<(), MaterialError> {
        let bands = &self.bands;
        color("bands.bed", &bands.bed)?;
        color("bands.middle", &bands.middle)?;
        color("bands.deep", &bands.deep)?;
        non_negative("bands.middle_depth", bands.middle_depth)?;
        non_negative("bands.deep_depth", bands.deep_depth)?;
        if bands.deep_depth < bands.middle_depth {
            return Err(invalid("bands.deep_depth", "must be at least `middle_depth`"));
        }
        non_negative("bands.softness", bands.softness)?;
        if bands.row > MAX_BAND_ROW {
            return Err(invalid("bands.row", "must be a ramp's row, 0 to 15"));
        }
        positive("bands.ramp_depth", bands.ramp_depth)?;
        positive("clear_depth", self.clear_depth)?;
        color("foam.color", &self.foam.color)?;
        non_negative("foam.width", self.foam.width)?;
        non_negative("foam.softness", self.foam.softness)?;
        for (layer, ripples) in self.ripples.iter().enumerate() {
            positive(["ripples[0].size", "ripples[1].size"][layer], ripples.size)?;
            for axis in 0..2 {
                if !ripples.scroll[axis].is_finite() {
                    let field = ["ripples[0].scroll", "ripples[1].scroll"][layer];
                    return Err(invalid(field, "must be finite"));
                }
            }
        }
        unit("ripple_strength", self.ripple_strength)?;
        unit("roughness", self.roughness)?;
        unit("reflection", self.reflection)?;
        positive("sparkles.size", self.sparkles.size)?;
        unit("sparkles.threshold", self.sparkles.threshold)?;
        non_negative("sparkles.intensity", self.sparkles.intensity)?;
        color("highlight.color", &self.highlight.color)?;
        non_negative("highlight.intensity", self.highlight.intensity)?;
        let size = self.highlight.size;
        if !(0.25..=8.0).contains(&size) {
            return Err(invalid("highlight.size", "must be 0.25 to 8"));
        }
        if self.highlight.steps > MAX_HIGHLIGHT_STEPS {
            return Err(invalid("highlight.steps", "must be 0 to 8"));
        }
        Ok(())
    }

    fn textures(&self) -> Vec<Option<AssetId>> {
        vec![self.band_map, self.normal_map]
    }

    fn texture_fields(&self) -> Vec<&'static str> {
        vec!["band_map", "normal_map"]
    }

    fn flags(&self) -> MaterialFlags {
        MaterialFlags::TRANSPARENT
    }

    fn params(&self, swizzles: &[Swizzle]) -> Vec<u8> {
        bytemuck::bytes_of(&self.gpu_params(swizzles)).to_vec()
    }
}

/// What a band colour is at `depth` metres, without a band map: the CPU model of `water.wgsl`'s
/// `water_band`, which the renderer's GPU tests hold the shader to (`bed` left out where `bed_band` is off, the
/// phones' look, the middle band then reaching the shore).
pub fn band_color(params: &WaterParams, depth: f32, bed_band: bool) -> [f32; 3] {
    let soft = params.deep[3].max(1e-4);
    let step = |edge: f32| smoothstep(edge - 0.5 * soft, edge + 0.5 * soft, depth);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
    let rgb = |v: [f32; 4]| [v[0], v[1], v[2]];
    let shallow = if bed_band {
        mix(rgb(params.bed), rgb(params.middle), step(params.bed[3]))
    } else {
        rgb(params.middle)
    };
    mix(shallow, rgb(params.deep), step(params.middle[3]))
}

/// How opaque the water is at `depth` metres: `t(2 − t)` of `t = depth / clear_depth` held to 0..1
/// (`water.wgsl`'s `water_alpha`).
pub fn depth_alpha(params: &WaterParams, depth: f32) -> f32 {
    let t = (depth / params.depths[0].max(1e-4)).clamp(0.0, 1.0);
    t * (2.0 - t)
}

/// How far onto the bank the foam fades out, in metres (`water.wgsl`'s `WATER_FOAM_BANK`).
pub const FOAM_BANK: f32 = 0.1;

/// How much foam covers a point `shore` metres from the shore (`water.wgsl`'s `water_foam`), negative on the
/// bank: whole to the line's width less its softness, none past its width or with no width, and none past
/// [`FOAM_BANK`] onto the bank.
pub fn foam_cover(params: &WaterParams, shore: f32) -> f32 {
    let width = params.foam[3];
    if width <= 0.0 {
        return 0.0;
    }
    let soft = params.surface[0].clamp(1e-4, width);
    // None on the bank past the waterline's tenth of a metre, which the shader's wet film draws.
    let bank = smoothstep(-FOAM_BANK, 0.0, shore);
    (1.0 - smoothstep(width - soft, width, shore.max(0.0))) * bank
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
