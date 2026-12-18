//! The control fold (M6 K4): a control map whose R, G and B each hold one value a region (every generated
//! figure's, by construction) is a texture the anime character shader reads three times a pixel for what one
//! vector a region of the material can hold. Where a map allows it and its document doesn't keep it
//! ([`AnimeCharacterMaterial::control_fold`]), the material cook writes each region's values into its
//! [`CharacterRegion`](sapphire_assets::material::CharacterRegion) (`specular_mask`, `shadow_bias`,
//! `specular_threshold`) and leaves the control slot unbound. The shader then takes each pixel's region from
//! its vertex's material ID, so a mesh that binds a folded material must carry the IDs the map paints: the
//! cook audit refuses one whose triangles disagree with the map ([`crate::audit`]).
//!
//! - **The test** is the audit's: each channel's values within a region spread by at most [`SAME_VALUE`]. A
//!   region is the shader's, the map's material ID clamped below the document's region count.
//! - **The values** are each channel's minimum within the region, snapped to an 8-bit step, `byte / 255`.
//!   A higher precision source can straddle a rounding boundary within the tolerance. In that case
//!   the fold uses the lower byte for both sides. Set `control_fold: false` to keep that detail.
//!   A region the map draws nowhere keeps the document's own.
//! - **A merge group** (M5 L15) folds when every member's map folds, to the same values for each region two
//!   members draw, since the merged material has one set of regions ([`together`]).
//!
//! Maps are read as their sources make them, at full size, before a cook's size cap or block compression, as
//! the audit reads them. The fold reads the map's source, long after the map has cooked from it, while the
//! material's cache key holds the map's own key, which covers that source and its inputs as they were then: the cook
//! holds both reads to one version of each file ([`crate::sources`]).

use sapphire_assets::character_maps::ilm;
use sapphire_assets::material::AnimeCharacterMaterial;
use serde::{Deserialize, Serialize};

use crate::character_maps;
use crate::import::image::SourceImage;
use crate::meta::ImportSettings;
use crate::procedural::ProceduralTexture;
use crate::sources::HeldSource;
use crate::texture;

/// How far a channel's values may spread and still count as one value: half an 8-bit step, finer than any
/// cooked map holds.
pub const SAME_VALUE: f32 = 0.5 / 255.0;

/// Whether values from `min` to `max` are one value ([`SAME_VALUE`]).
pub fn one_value(min: f32, max: f32) -> bool {
    max - min <= SAME_VALUE
}

/// What a control map folds to: each region's highlight mask, shadow bias and highlight threshold (R, G and
/// B), `None` for a region the map draws nowhere.
pub type Values = Vec<Option<[f32; 3]>>;

/// Why a material's control map stays bound, as the cook decides it and the audit reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kept {
    /// Its document keeps it (`control_fold: false`).
    Asked,
    /// These channels (`r`, `g`, `b`) vary within a region: a gradient or painted detail.
    Varies(Vec<String>),
    /// A merge group's member, by slot, whose own map stays bound.
    Member(String),
    /// A merge group's members fold to different values for this region.
    Differs(u8),
}

/// How `control`, a material's control map as its source makes it, folds into a material of `regions`
/// regions.
pub fn fold(control: &SourceImage, regions: usize) -> Result<Values, Kept> {
    let last = regions.max(1) - 1;
    let mut ranges: Vec<Option<[(f32, f32); 3]>> = vec![None; last + 1];
    for pixel in &control.pixels {
        let region = usize::from(ilm::decode_material_id(pixel[3]).get()).min(last);
        let range = ranges[region].get_or_insert([0, 1, 2].map(|channel| (pixel[channel], pixel[channel])));
        for (channel, (min, max)) in range.iter_mut().enumerate() {
            (*min, *max) = (min.min(pixel[channel]), max.max(pixel[channel]));
        }
    }
    let varies: Vec<String> = (0..3)
        .filter(|&channel| {
            ranges.iter().flatten().any(|range| !one_value(range[channel].0, range[channel].1))
        })
        .map(|channel| ["r", "g", "b"][channel].to_owned())
        .collect();
    if !varies.is_empty() {
        return Err(Kept::Varies(varies));
    }
    Ok(ranges.into_iter().map(|range| range.map(|range| range.map(|(min, _)| snapped(min)))).collect())
}

/// `value` at the 8-bit step a cooked map holds it at: what the map draws.
fn snapped(value: f32) -> f32 {
    (value.clamp(0.0, 1.0) * 255.0).round() / 255.0
}

/// How `material` folds its control map, whose source makes `control`: [`fold`], unless the document keeps
/// it.
pub fn verdict(material: &AnimeCharacterMaterial, control: &SourceImage) -> Result<Values, Kept> {
    if !material.control_fold {
        return Err(Kept::Asked);
    }
    fold(control, material.regions.len())
}

/// How a merge group's members fold together, from each member's slot and own verdict: every member must
/// fold, and two that draw a region must agree on its values.
pub fn together<'a>(
    members: impl IntoIterator<Item = (&'a str, Result<Values, Kept>)>,
) -> Result<Values, Kept> {
    let mut merged: Values = Vec::new();
    for (slot, verdict) in members {
        let values = verdict.map_err(|kept| match kept {
            Kept::Asked => Kept::Asked,
            _ => Kept::Member(slot.to_owned()),
        })?;
        if merged.len() < values.len() {
            merged.resize(values.len(), None);
        }
        for (region, (known, own)) in merged.iter_mut().zip(values).enumerate() {
            match (*known, own) {
                (Some(a), Some(b)) if a != b => return Err(Kept::Differs(region as u8)),
                (None, own) => *known = own,
                _ => {}
            }
        }
    }
    Ok(merged)
}

/// `material` with `values` written into its regions and its control map unbound.
pub fn folded(material: &AnimeCharacterMaterial, values: &Values) -> AnimeCharacterMaterial {
    let mut folded = material.clone();
    for (region, values) in folded.regions.iter_mut().zip(values) {
        if let Some([mask, bias, threshold]) = *values {
            (region.specular_mask, region.shadow_bias, region.specular_threshold) = (mask, bias, threshold);
        }
    }
    folded.control_map = None;
    folded
}

/// The image the map `source` cooks from, as its source makes it at full size: a texture's decoded source, a
/// map document's generated image or a procedural texture's raster; `None` for an asset that isn't a map. An
/// error says why the source doesn't make one.
pub fn source_image(source: HeldSource<'_>) -> Result<Option<SourceImage>, String> {
    let path = &source.path;
    let read = || source.bytes().map_err(|error| format!("failed to read it: {error}"));
    Ok(match &source.meta.importer {
        ImportSettings::Texture(settings) => {
            Some(texture::import(path, &read()?, settings).map_err(|error| error.to_string())?)
        }
        ImportSettings::CharacterMap(settings, _) => Some(
            character_maps::generate(path, &read()?, settings, source.files)
                .map_err(|error| error.to_string())?
                .image,
        ),
        ImportSettings::ProceduralTexture(settings) => Some(
            ProceduralTexture::read(&read()?).map_err(|error| error.to_string())?.rasterize(settings.map),
        ),
        _ => None,
    })
}

/// The material ID of each texel of a control map, from its alpha.
pub struct RegionIds {
    pub width: u32,
    pub height: u32,
    pub ids: Vec<u8>,
}

impl RegionIds {
    pub fn of(control: &SourceImage) -> Self {
        let ids = control.pixels.iter().map(|pixel| ilm::decode_material_id(pixel[3]).get()).collect();
        Self { width: control.width, height: control.height, ids }
    }

    /// The ID at texel `(x, y)` of a map `width` × `height` laid over the control map, by nearest texel.
    pub fn at(&self, x: u32, y: u32, width: u32, height: u32) -> u8 {
        // Compute floor((i + 0.5) * control / layer) without doubling a u64 product.
        let nearest = |i: u32, layer: u32, control: u32| {
            let control = u64::from(control);
            ((u64::from(i) * control + control / 2) / u64::from(layer)) as usize
        };
        let x = nearest(x, width, self.width);
        let y = nearest(y, height, self.height);
        self.ids[y * self.width as usize + x]
    }
}

#[cfg(test)]
mod tests;
