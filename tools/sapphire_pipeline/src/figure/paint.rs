//! A material's maps, painted in code on its cells: one column of each map a region, in the order
//! its regions are listed, and V running down a gradient within it. Without the figure's `maps`,
//! every triangle's U sits in its cell's middle, so a mip has to shrink a cell to a texel before
//! neighbours bleed into it, and each map is as small as its cells; with them, a map is square at
//! their size, a cell is its share of the width, and shapes are unwrapped across it.
//!
//! Colours are picked in 8-bit sRGB, as an artist would, and blended in linear light. A grain
//! (`maps.grain`) moves each albedo texel off its gradient by a hash of its place, as paint is, so a
//! map compresses as a painted one does rather than as flat colour.

use sapphire_assets::character_maps::{MaterialId, ilm};

use super::{FigureError, Maps, Region};
use crate::color::unorm8;
use crate::color::{linear_to_srgb, srgb_to_linear};
use crate::combat::png;
use crate::samples::noise;

/// The palette's texels across a cell, and down it, without `maps`.
const PALETTE_CELL: (u32, u32) = (64, 256);
/// The control map's and the layer mask's texels across a cell, and down it, without `maps`.
const MASK_CELL: (u32, u32) = (16, 128);

/// A `#rrggbb` colour in linear light.
fn color(region: &Region, text: &str) -> Result<[f32; 3], FigureError> {
    let bad = || FigureError::Region { region: region.name.clone(), why: format!("{text:?} isn't #rrggbb") };
    let hex = text.strip_prefix('#').filter(|hex| hex.len() == 6).ok_or_else(bad)?;
    let value = u32::from_str_radix(hex, 16).map_err(|_| bad())?;
    Ok([16, 8, 0].map(|shift| srgb_to_linear(((value >> shift) & 0xff) as f32 / 255.0)))
}

/// Piecewise-linear stops, ascending by their first value, held past the ends.
fn stops<T: Copy>(points: &[(f32, T)], at: f32, mix: impl Fn(T, T, f32) -> T) -> T {
    let (mut before, mut after) = (points[0], points[points.len() - 1]);
    if at <= before.0 {
        return before.1;
    }
    for pair in points.windows(2) {
        if (pair[0].0..=pair[1].0).contains(&at) {
            (before, after) = (pair[0], pair[1]);
        }
    }
    let span = (after.0 - before.0).max(1e-5);
    mix(before.1, after.1, ((at - before.0) / span).clamp(0.0, 1.0))
}

/// A region's colour stops: where along it, and the colour there.
type Stops = Vec<(f32, [f32; 3])>;

fn ascending<T>(stops: &[(f32, T)]) -> bool {
    stops.windows(2).all(|pair| pair[0].0 <= pair[1].0)
}

fn check(regions: &[&Region]) -> Result<Vec<Stops>, FigureError> {
    if regions.is_empty() {
        return Err(FigureError::Spec("a map needs at least one region".to_owned()));
    }
    regions
        .iter()
        .map(|region| {
            if region.albedo.is_empty() || !ascending(&region.albedo) {
                return Err(FigureError::Region {
                    region: region.name.clone(),
                    why: "its albedo needs stops, by ascending v".to_owned(),
                });
            }
            if !ascending(&region.emission) {
                return Err(FigureError::Region {
                    region: region.name.clone(),
                    why: "its emission's stops go by ascending v".to_owned(),
                });
            }
            region.albedo.iter().map(|(at, text)| Ok((*at, color(region, text)?))).collect()
        })
        .collect()
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|channel| a[channel] + (b[channel] - a[channel]) * t)
}

/// A map's size and the number of regions across it.
struct Layout {
    width: u32,
    height: u32,
    cells: u32,
}

impl Layout {
    fn new(cells: usize, maps: Option<Maps>, cell: (u32, u32)) -> Self {
        let cells = cells as u32;
        match maps {
            None => Self { width: cell.0 * cells, height: cell.1, cells },
            Some(maps) => Self { width: maps.size, height: maps.size, cells },
        }
    }

    /// The nonempty column spans of the regions. Texel x belongs to floor(x × cells / width),
    /// so cell i starts at ceil(i × width / cells), even when the cells are uneven.
    fn spans(&self) -> impl Iterator<Item = (usize, std::ops::Range<usize>)> {
        let start = |i: u32| (u64::from(i) * u64::from(self.width)).div_ceil(u64::from(self.cells)) as usize;
        (0..self.cells).filter_map(move |i| {
            let span = start(i)..start(i + 1);
            (!span.is_empty()).then_some((i as usize, span))
        })
    }
}

/// The albedo of `regions`, one material's.
pub fn palette_png(regions: &[&Region], maps: Option<Maps>) -> Result<Vec<u8>, FigureError> {
    let albedo = check(regions)?;
    let layout = Layout::new(regions.len(), maps, PALETTE_CELL);
    let grain = maps.map_or(0.0, |maps| maps.grain);
    let mut image = image::RgbImage::new(layout.width, layout.height);
    for (cell, span) in layout.spans() {
        let rows = image.as_chunks_mut::<3>().0.chunks_exact_mut(layout.width as usize);
        for (y, row) in (0u32..).zip(rows) {
            let v = (y as f32 + 0.5) / layout.height as f32;
            let srgb = stops(&albedo[cell], v, lerp3).map(linear_to_srgb);
            let texels = &mut row[span.clone()];
            if grain > 0.0 {
                // Only the grain varies across the span. Keep its x coordinate in the whole map.
                let seeds = [1, 2, 3].map(|channel| noise::hash(y.wrapping_add(channel << 28)));
                for (x, texel) in (span.start as u32..).zip(texels) {
                    let column = x.wrapping_mul(0x9e37_79b9);
                    *texel = [0, 1, 2].map(|i| {
                        let hash = noise::hash(column ^ seeds[i]);
                        unorm8(srgb[i] + (hash as f32 / u32::MAX as f32 - 0.5) * grain)
                    });
                }
            } else {
                texels.fill(srgb.map(unorm8));
            }
        }
    }
    Ok(png(image)?)
}

/// What an `.ilm.ron` packs: R highlight, G shadow bias, B highlight size, and A the region's
/// material ID, as gray levels the document snaps to.
pub fn control_png(regions: &[&Region], maps: Option<Maps>) -> Result<Vec<u8>, FigureError> {
    check(regions)?;
    let layout = Layout::new(regions.len(), maps, MASK_CELL);
    let mut image = image::RgbaImage::new(layout.width, layout.height);
    for (index, span) in layout.spans() {
        let region = regions[index];
        let id = MaterialId::ALL.get(index).ok_or_else(|| FigureError::Region {
            region: region.name.clone(),
            why: "no material ID left for this region".to_owned(),
        })?;
        let id = ilm::encode_material_id(*id);
        let pixel = [region.specular, region.shadow_bias, region.specular_size, id].map(unorm8);
        for row in image.as_chunks_mut::<4>().0.chunks_exact_mut(layout.width as usize) {
            row[span.clone()].fill(pixel);
        }
    }
    Ok(png(image)?)
}

/// The layer mask: R the matcap, G nothing (nothing reflects), B emission down the cell, A nothing.
pub fn layers_png(regions: &[&Region], maps: Option<Maps>) -> Result<Vec<u8>, FigureError> {
    check(regions)?;
    let layout = Layout::new(regions.len(), maps, MASK_CELL);
    let mut image = image::RgbaImage::new(layout.width, layout.height);
    for (cell, span) in layout.spans() {
        let region = regions[cell];
        let rows = image.as_chunks_mut::<4>().0.chunks_exact_mut(layout.width as usize);
        for (y, row) in rows.enumerate() {
            let v = (y as f32 + 0.5) / layout.height as f32;
            let emission = if region.emission.is_empty() {
                0.0
            } else {
                stops(&region.emission, v, |a, b, t| a + (b - a) * t)
            };
            row[span.clone()].fill([region.matcap, 0.0, emission, 0.0].map(unorm8));
        }
    }
    Ok(png(image)?)
}
