//! The terrain family (M6 W13a, its look M6 W13b): how a zone's height field looks, drawn by the renderer's
//! terrain patches (`sapphire_render::terrain`, `shaders/terrain_draw.wgsl`).
//!
//! A terrain's layers are its layer table's (`sapphire_zone::terrain::TerrainLayersDocument`), by the index a
//! tile's control map names: their textures and tiling are the table's, which the renderer holds in one array a
//! slot, fixed in size per cook and never streamed, so the family binds no texture slot of its own. The family
//! holds the rest of the look, one material a terrain (the terrain document's `material`): each layer's colour
//! (what its albedo is multiplied by) and height bias, how sharply and how unevenly two layers meet, the slope
//! rule that lays one layer (rock) over steep ground, the normal maps' strength, and the light's wrap,
//! terminator and distance stylization as the environment family's ground has them. A terrain naming no material
//! draws with [`TerrainMaterial::default`].

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use sapphire_reflect::{Decoder, VersionError, Versioned};
use sapphire_serialize::ReflectDocument;
use serde::{Deserialize, Serialize};

use super::common::{DistanceStylization, GpuBlock, color, invalid, non_negative, rgb_w, unit};
use super::{MaterialDocument, MaterialError, MaterialFamily, MaterialFlags, TextureSlot};
use crate::AssetId;
use crate::texture::Swizzle;

/// The most layers a terrain material describes: a layer table's own most, three bits of a control map's.
pub const TERRAIN_LAYERS: usize = 8;

/// A terrain material, as a document (`sapphire::render::TerrainMaterial`, version 2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[reflect(Document)]
#[serde(default)]
pub struct TerrainMaterial {
    /// Each layer's look, by the index its layer table gives it: 1 to [`TERRAIN_LAYERS`]. A layer past them
    /// looks as the first does.
    pub layers: Vec<TerrainLayerLook>,
    /// How two layers meet ([`TerrainBlend`]).
    pub blend: TerrainBlend,
    /// The layer steep ground takes, if any ([`TerrainSlope`]).
    pub slope: Option<TerrainSlope>,
    /// How much the layers' normal maps tilt the ground's normal: 0 flat, 1 as authored, up to 2. The phones
    /// read no normal maps.
    pub normal_strength: f32,
    /// How far the key light wraps past the terminator, 0 to 1, as the environment family's `wrap`.
    pub wrap: f32,
    /// The terminator's half-width up close, as the environment family's `terminator.width`.
    pub terminator_width: f32,
    /// What a metre of view distance adds to it, as the environment family's `terminator.growth`.
    pub terminator_growth: f32,
    /// Colour lost with distance, as the environment family's.
    pub distance: DistanceStylization,
}

/// One layer's look ([`TerrainMaterial::layers`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default)]
pub struct TerrainLayerLook {
    /// Linear RGB its albedo texture is multiplied by: white keeps the texture's own colour.
    pub color: [f32; 3],
    /// Added to its texture's height (its albedo's luminance, 0 to 1) where it meets another layer, −1 to 1:
    /// a higher layer shows through a lower one's gaps first (grass over soil, gravel between stones).
    pub height: f32,
}

impl Default for TerrainLayerLook {
    fn default() -> Self {
        Self { color: [1.0; 3], height: 0.0 }
    }
}

/// How two layers meet where the control map changes from one sample to the next ([`TerrainMaterial::blend`]):
/// each sample's layers weigh in by their distance (bilinear), the weights shifted by noise, and the layer whose
/// weight and height stand highest wins within `sharpness`, so an edge reads painted, not smeared.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default)]
pub struct TerrainBlend {
    /// The height threshold's width, 0.01 to 1: small is a hard painted edge, 1 a soft crossfade.
    pub sharpness: f32,
    /// How far noise moves an edge, 0 to 1: the point the samples are weighed at wanders up to half this many
    /// metres along each axis, the same on every cook's spacing (M6 Z3). Mobile-Low draws none.
    pub noise: f32,
    /// The noise's lattice, in metres: above 0, at most 64.
    pub noise_scale: f32,
}

impl Default for TerrainBlend {
    fn default() -> Self {
        Self { sharpness: 0.15, noise: 0.5, noise_scale: 3.0 }
    }
}

/// The slope rule ([`TerrainMaterial::slope`]): ground tilted past `start` degrees from level starts to take
/// layer `layer`, and past `end` is that layer alone, whatever the control map paints. On the desktops the layer
/// is also seen side-on on steep ground (a second sample), so its texture doesn't stretch down a cliff.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default)]
pub struct TerrainSlope {
    /// The layer table's index of the layer steep ground takes: below [`TERRAIN_LAYERS`], and a layer the
    /// terrain's table has, which the renderer checks.
    pub layer: u8,
    /// Degrees from level where it starts, from 0, below `end`.
    pub start: f32,
    /// Degrees from level where it's the layer alone, at most 90.
    pub end: f32,
}

impl Default for TerrainSlope {
    fn default() -> Self {
        Self { layer: 0, start: 32.0, end: 42.0 }
    }
}

impl Versioned for TerrainMaterial {
    /// 1: M6 W13a, each layer's colour. 2: the look (M6 W13b): each layer's height, the blend, the slope rule,
    /// the normals' strength and the light's wrap, terminator and distance, each defaulted.
    const VERSION: u32 = 2;

    fn upgrade<D: Decoder>(version: u32, data: D) -> Result<Self, VersionError<D::Error>> {
        match version {
            1 => data.decode::<Self>().map_err(VersionError::Decode),
            found => Err(VersionError::TooOld { found, oldest: 1 }),
        }
    }
}

impl Default for TerrainMaterial {
    /// One white layer, a painted edge with noise, no slope rule, the normal maps as authored, and the light of
    /// the benchmark's ground (its environment materials').
    fn default() -> Self {
        Self {
            layers: vec![TerrainLayerLook::default()],
            blend: TerrainBlend::default(),
            slope: None,
            normal_strength: 1.0,
            wrap: 0.4,
            terminator_width: 0.06,
            terminator_growth: 0.008,
            distance: DistanceStylization { start: 30.0, end: 400.0, desaturation: 0.4 },
        }
    }
}

/// The terrain family's GPU block (WGSL `TerrainParams` in `shaders/terrain_fetch.wgsl`). 224 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct TerrainParams {
    /// Each layer's linear RGB colour, and its height bias in A; past the material's layers, its first layer's.
    pub layers: [[f32; 4]; TERRAIN_LAYERS],
    /// x: the blend's sharpness; y: its noise; z: one over the noise's lattice in metres; w: the normal maps'
    /// strength.
    pub blend: [f32; 4],
    /// x, y: the cosines of the slope rule's start and end angles (the ground normal's Y there); z, w: 0.
    pub slope: [f32; 4],
    /// x: the key light's wrap; y, z: the terminator's width and growth a metre; w: 0.
    pub light: [f32; 4],
    /// The distance stylization: start, end, desaturation, 0.
    pub distance: [f32; 4],
    /// x: flags (no texture slots, so 0); y: how many layers the material describes; z: the slope rule's layer
    /// plus one, 0 for none; w: 0.
    pub modes: [u32; 4],
    /// No texture slots: 0.
    pub swizzles: [u32; 4],
}

impl GpuBlock for TerrainParams {
    fn is_finite(&self) -> bool {
        let vectors = [self.blend, self.slope, self.light, self.distance];
        self.layers.iter().chain(&vectors).flatten().all(|value| value.is_finite())
    }

    fn modes(&self) -> [u32; 4] {
        self.modes
    }

    fn swizzles(&self) -> [u32; 4] {
        self.swizzles
    }
}

impl TerrainMaterial {
    /// The family's texture slots: none, since terrain's patches read their layers' textures by table.
    pub const TEXTURE_SLOTS: &[TextureSlot] = &[];

    /// The GPU block. A control map never names a layer past its table's, which the zone's cook holds to; a
    /// layer past the material's looks as its first, so a short material never draws black.
    pub fn gpu_params(&self) -> TerrainParams {
        let first = self.layers.first().copied().unwrap_or_default();
        let cosine = |degrees: f32| sapphire_math::det::cos(degrees.to_radians());
        let slope = self.slope.map_or([0.0; 4], |slope| [cosine(slope.start), cosine(slope.end), 0.0, 0.0]);
        TerrainParams {
            layers: std::array::from_fn(|index| {
                let look = self.layers.get(index).copied().unwrap_or(first);
                rgb_w(look.color, look.height)
            }),
            blend: [
                self.blend.sharpness,
                self.blend.noise,
                1.0 / self.blend.noise_scale,
                self.normal_strength,
            ],
            slope,
            light: [self.wrap, self.terminator_width, self.terminator_growth, 0.0],
            distance: self.distance.gpu(),
            modes: [0, self.layers.len() as u32, self.slope.map_or(0, |slope| u32::from(slope.layer) + 1), 0],
            swizzles: [0; 4],
        }
    }
}

impl MaterialDocument for TerrainMaterial {
    const FAMILY: MaterialFamily = MaterialFamily::Terrain;

    fn validate(&self) -> Result<(), MaterialError> {
        if !(1..=TERRAIN_LAYERS).contains(&self.layers.len()) {
            return Err(invalid("layers", "must hold 1 to 8 layers"));
        }
        for (index, layer) in self.layers.iter().enumerate() {
            color(&format!("layers[{index}].color"), &layer.color)?;
            if !(-1.0..=1.0).contains(&layer.height) {
                return Err(invalid(&format!("layers[{index}].height"), "must be between -1 and 1"));
            }
        }
        let blend = &self.blend;
        if !(0.01..=1.0).contains(&blend.sharpness) {
            return Err(invalid("blend.sharpness", "must be between 0.01 and 1"));
        }
        unit("blend.noise", blend.noise)?;
        if !(blend.noise_scale > 0.0 && blend.noise_scale <= 64.0) {
            return Err(invalid("blend.noise_scale", "must be above 0 and at most 64 m"));
        }
        if let Some(slope) = &self.slope {
            if usize::from(slope.layer) >= TERRAIN_LAYERS {
                return Err(invalid("slope.layer", "must be below 8"));
            }
            if !(slope.start >= 0.0 && slope.start < slope.end && slope.end <= 90.0) {
                return Err(invalid("slope", "must start from 0 degrees and end after its start, by 90"));
            }
        }
        if !(0.0..=2.0).contains(&self.normal_strength) {
            return Err(invalid("normal_strength", "must be between 0 and 2"));
        }
        unit("wrap", self.wrap)?;
        non_negative("terminator_width", self.terminator_width)?;
        non_negative("terminator_growth", self.terminator_growth)?;
        self.distance.validate("distance")
    }

    fn textures(&self) -> Vec<Option<AssetId>> {
        Vec::new()
    }

    fn texture_fields(&self) -> Vec<&'static str> {
        Vec::new()
    }

    fn flags(&self) -> MaterialFlags {
        MaterialFlags::empty()
    }

    fn params(&self, _: &[Swizzle]) -> Vec<u8> {
        bytemuck::bytes_of(&self.gpu_params()).to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material::{AnyMaterialDocument, Material};

    #[test]
    fn the_first_terrain_schema_keeps_its_colors_and_defaults_the_new_look() {
        let text = r#"(type:"sapphire::render::TerrainMaterial", version:1, data:(
            layers:[(color:(0.5,0.25,1.0)), (color:(0.75,0.25,0.0))],
        ))"#;
        let expected = TerrainMaterial {
            layers: vec![
                TerrainLayerLook { color: [0.5, 0.25, 1.0], height: 0.0 },
                TerrainLayerLook { color: [0.75, 0.25, 0.0], height: 0.0 },
            ],
            ..TerrainMaterial::default()
        };
        let any = AnyMaterialDocument::from_ron(text).unwrap();
        assert_eq!(any, AnyMaterialDocument::Terrain(expected.clone()));
        let saved = sapphire_serialize::to_ron(&expected).unwrap();
        assert_eq!(AnyMaterialDocument::from_ron(&saved).unwrap(), any);
    }

    #[test]
    fn a_terrain_material_cooks_its_look_and_fills_the_rest_with_its_first_layer() {
        let material = TerrainMaterial {
            layers: vec![
                TerrainLayerLook { color: [0.2, 0.3, 0.1], height: 0.25 },
                TerrainLayerLook { color: [0.5; 3], height: 0.0 },
            ],
            slope: Some(TerrainSlope { layer: 1, start: 30.0, end: 60.0 }),
            ..TerrainMaterial::default()
        };
        let cooked = Material::from_document(&material, &[]).unwrap();
        assert_eq!(cooked.family, MaterialFamily::Terrain);
        assert!(cooked.textures.is_empty());
        let bytes = cooked.to_cooked().unwrap();
        let read = Material::read(&bytes).unwrap();
        let params: TerrainParams = bytemuck::pod_read_unaligned(read.params());
        assert_eq!(params.layers[0], [0.2, 0.3, 0.1, 0.25]);
        assert_eq!(params.layers[1], [0.5, 0.5, 0.5, 0.0]);
        assert_eq!(params.layers[7], [0.2, 0.3, 0.1, 0.25], "past its layers, the first's");
        assert_eq!(params.modes[1], 2);
        assert_eq!(params.modes[2], 2, "the slope's layer, plus one");
        assert!((params.slope[0] - 30f32.to_radians().cos()).abs() < 1e-6);
        assert!((params.slope[1] - 0.5).abs() < 1e-6);
        assert_eq!(params.blend, [0.15, 0.5, 1.0 / 3.0, 1.0]);
        assert_eq!(params.light, [0.4, 0.06, 0.008, 0.0]);
        assert_eq!(params.distance, [30.0, 400.0, 0.4, 0.0]);
        assert_eq!(size_of::<TerrainParams>(), 224);
        // No slope rule packs no layer.
        assert_eq!(TerrainMaterial::default().gpu_params().modes[2], 0);
        let text = sapphire_serialize::to_ron(&material).unwrap();
        let any = AnyMaterialDocument::from_ron(&text).unwrap();
        assert_eq!(any.family(), MaterialFamily::Terrain);
        assert_eq!(any, AnyMaterialDocument::Terrain(material));
    }

    #[test]
    fn a_terrain_material_refuses_what_it_cant_draw_by_field() {
        let refused = |material: TerrainMaterial| match material.validate() {
            Err(MaterialError::Invalid { field, .. }) => field,
            other => panic!("{other:?}"),
        };
        let layers = |layers| TerrainMaterial { layers, ..TerrainMaterial::default() };
        assert_eq!(refused(layers(Vec::new())), "layers");
        assert_eq!(refused(layers(vec![TerrainLayerLook::default(); 9])), "layers");
        let mut dark = TerrainMaterial::default();
        dark.layers.push(TerrainLayerLook { color: [0.1, -0.1, 0.0], height: 0.0 });
        assert_eq!(refused(dark), "layers[1].color");
        let mut high = TerrainMaterial::default();
        high.layers[0].height = 1.5;
        assert_eq!(refused(high), "layers[0].height");
        let mut smeared = TerrainMaterial::default();
        smeared.blend.sharpness = 0.0;
        assert_eq!(refused(smeared), "blend.sharpness");
        let slope = |slope| TerrainMaterial { slope: Some(slope), ..TerrainMaterial::default() };
        assert_eq!(refused(slope(TerrainSlope { layer: 0, start: 50.0, end: 40.0 })), "slope");
        assert_eq!(refused(slope(TerrainSlope { layer: 8, ..TerrainSlope::default() })), "slope.layer");
    }
}
