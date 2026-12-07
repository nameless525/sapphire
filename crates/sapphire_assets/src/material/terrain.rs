//! The terrain family (M6 W13a): how a zone's height field looks, a layer at a time, drawn by the renderer's
//! terrain patches (`sapphire_render::terrain`, `shaders/terrain.wgsl`).
//!
//! A terrain's layers are its layer table's (`sapphire_zone::terrain::TerrainLayersDocument`), by the index a
//! tile's control map names: their textures are the table's, which the renderer holds in one array a slot,
//! fixed in size per cook and never streamed, so the family binds no texture slot of its own. Its block holds a
//! plain colour a layer, but nothing reads it yet: the family is placed now for W13b's look, and until then the
//! dominant-layer shading (W13a's second part) draws each layer's colour from the layer table
//! (`sapphire_zone::terrain::TerrainLayer::color`), so editing this block changes nothing drawn. W13b keeps one
//! home for the colour, this block or the table.

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use sapphire_reflect::Versioned;
use sapphire_serialize::ReflectDocument;
use serde::{Deserialize, Serialize};

use super::common::{GpuBlock, color, invalid, rgb_w};
use super::{MaterialDocument, MaterialError, MaterialFamily, MaterialFlags, TextureSlot};
use crate::AssetId;
use crate::texture::Swizzle;

/// The most layers a terrain material describes: a layer table's own most, three bits of a control map's.
pub const TERRAIN_LAYERS: usize = 8;

/// A terrain material, as a document (`sapphire::render::TerrainMaterial`, version 1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[reflect(Document)]
#[serde(default)]
pub struct TerrainMaterial {
    /// Each layer's look, by the index its layer table gives it: 1 to [`TERRAIN_LAYERS`].
    pub layers: Vec<TerrainLayerLook>,
}

/// One layer's look ([`TerrainMaterial::layers`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default)]
pub struct TerrainLayerLook {
    /// Linear RGB: the colour its ground draws in where it's the control map's dominant layer, until its
    /// albedo texture is sampled (W13b); then what that texture is multiplied by.
    pub color: [f32; 3],
}

impl Default for TerrainLayerLook {
    fn default() -> Self {
        Self { color: [1.0; 3] }
    }
}

impl Versioned for TerrainMaterial {
    const VERSION: u32 = 1;
}

impl Default for TerrainMaterial {
    /// One white layer.
    fn default() -> Self {
        Self { layers: vec![TerrainLayerLook::default()] }
    }
}

/// The terrain family's GPU block (WGSL `TerrainParams`). 160 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct TerrainParams {
    /// Each layer's linear RGB colour, A 1; past the material's layers, its first layer's.
    pub layers: [[f32; 4]; TERRAIN_LAYERS],
    /// x: flags (no texture slots, so 0); y: how many layers the material describes.
    pub modes: [u32; 4],
    /// No texture slots: 0.
    pub swizzles: [u32; 4],
}

impl GpuBlock for TerrainParams {
    fn is_finite(&self) -> bool {
        self.layers.iter().flatten().all(|value| value.is_finite())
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
    /// layer past the material's draws as its first, so a short material never draws black.
    pub fn gpu_params(&self) -> TerrainParams {
        let first = self.layers.first().copied().unwrap_or_default();
        TerrainParams {
            layers: std::array::from_fn(|index| {
                rgb_w(self.layers.get(index).copied().unwrap_or(first).color, 1.0)
            }),
            modes: [0, self.layers.len() as u32, 0, 0],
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
        }
        Ok(())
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
    fn a_terrain_material_cooks_its_layers_and_fills_the_rest_with_its_first() {
        let material = TerrainMaterial {
            layers: vec![TerrainLayerLook { color: [0.2, 0.3, 0.1] }, TerrainLayerLook { color: [0.5; 3] }],
        };
        let cooked = Material::from_document(&material, &[]).unwrap();
        assert_eq!(cooked.family, MaterialFamily::Terrain);
        assert!(cooked.textures.is_empty());
        let bytes = cooked.to_cooked().unwrap();
        let read = Material::read(&bytes).unwrap();
        let params: TerrainParams = bytemuck::pod_read_unaligned(read.params());
        assert_eq!(params.layers[0], [0.2, 0.3, 0.1, 1.0]);
        assert_eq!(params.layers[1], [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(params.layers[7], [0.2, 0.3, 0.1, 1.0], "past its layers, the first's");
        assert_eq!(params.modes[1], 2);
        assert_eq!(size_of::<TerrainParams>(), 160);
        let text = sapphire_serialize::to_ron(&material).unwrap();
        let any = AnyMaterialDocument::from_ron(&text).unwrap();
        assert_eq!(any.family(), MaterialFamily::Terrain);
        assert_eq!(any, AnyMaterialDocument::Terrain(material));
    }

    #[test]
    fn a_terrain_material_refuses_no_layers_too_many_or_a_negative_colour_by_field() {
        let refused = |material: TerrainMaterial| match material.validate() {
            Err(MaterialError::Invalid { field, .. }) => field,
            other => panic!("{other:?}"),
        };
        assert_eq!(refused(TerrainMaterial { layers: Vec::new() }), "layers");
        assert_eq!(refused(TerrainMaterial { layers: vec![TerrainLayerLook::default(); 9] }), "layers");
        let mut dark = TerrainMaterial::default();
        dark.layers.push(TerrainLayerLook { color: [0.1, -0.1, 0.0] });
        assert_eq!(refused(dark), "layers[1].color");
    }
}
