//! The effects atlases (M6 N4b, spec §5.16): each effects library's painted sheets as one texture array, every
//! frame a layer of 256² (N4a's cook, `sapphire_assets::effect_sheet`), uploaded whole when a library with sheets
//! loads ([`Renderer::load_effect_atlas`](crate::Renderer::load_effect_atlas)) and let go with it
//! ([`Renderer::release_effect_atlas`](crate::Renderer::release_effect_atlas)). Never streamed: an atlas resident
//! whole never meets the texture streamer's replacements, and one array keeps a draw of its sprites to one bind
//! (m6-plan §3, "Effects as an asset kind, and their atlas").
//!
//! - **Its layers** are its sheets' frames in the order the caller lists the sheets, each sheet from a first layer
//!   of its own ([`layer_table`]), so the cooked bytes go up as they are, layer by layer.
//! - **Its levels** are the cook's from the top the caller asks ([`AtlasTop`]): Mobile-Low's from 128², the rest
//!   from 256².
//! - **Its format** is the cook's: BC5 on the desktops, value in R and coverage in G; ASTC 4×4 on the phones, value
//!   in R and coverage in A (luminance and alpha), which a sprite's flags tell the shader
//!   (`GpuVfxSprite`'s coverage-in-alpha bit), as wgpu's views have no swizzle.
//! - **Its cost** is counted in [`VfxRenderStats::atlas_bytes`](super::VfxRenderStats::atlas_bytes) and
//!   `atlas_layers`, and in the memory ledger's `effects_atlas_mib`, against the tier's row (32 MiB a library on
//!   the desktops, 8 on the phones, which `check`'s `atlas-budget` holds every library to as it cooks).

use sapphire_assets::effect_sheet::{ArchivedEffectSheet, LAYER_LEVELS, LAYER_SIZE, SheetTiming};
use sapphire_assets::texture::AtlasTop;
use sapphire_assets::texture::TextureFormat;
use sapphire_look::{VfxAtlasId, VfxSheet, VfxSheetTiming};
use sapphire_rhi::{GpuContext, wgpu};

use crate::texture::{TextureError, check_format, wgpu_format};

/// An effects atlas that couldn't be made: nothing is uploaded, and its library's quads show their shapes.
#[derive(Debug, thiserror::Error)]
pub enum EffectAtlasError {
    #[error("an effects atlas of no sheets")]
    Empty,
    #[error("its sheets are cooked in {first:?} and {other:?}: one cook's sheets share a format")]
    Formats { first: TextureFormat, other: TextureFormat },
    #[error("{layers} layers: the device holds at most {limit} a texture array")]
    Layers { layers: u32, limit: u32 },
    #[error(transparent)]
    Texture(#[from] TextureError),
}

/// What [`Renderer::load_effect_atlas`](crate::Renderer::load_effect_atlas) made: the atlas's name, and each sheet
/// as the simulation plays it, in the order they were given.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectAtlas {
    pub id: VfxAtlasId,
    pub sheets: Vec<VfxSheet>,
    /// Its layers, every sheet's frames.
    pub layers: u32,
    /// What it holds on the GPU, the levels it took.
    pub bytes: u64,
}

/// Each sheet's first layer, given each one's frames in order: the atlas's layer table.
pub fn layer_table(frames: &[u32]) -> Vec<u32> {
    frames
        .iter()
        .scan(0, |next, &frames| {
            let first = *next;
            *next += frames;
            Some(first)
        })
        .collect()
}

/// `timing` as plain data.
fn timing(timing: SheetTiming) -> VfxSheetTiming {
    match timing {
        SheetTiming::Life => VfxSheetTiming::Life,
        SheetTiming::PerSecond { rate, looped } => VfxSheetTiming::PerSecond { rate, looped },
    }
}

/// One atlas on the GPU.
#[derive(Debug)]
pub(crate) struct AtlasGpu {
    pub id: VfxAtlasId,
    pub view: wgpu::TextureView,
    pub layers: u32,
    pub bytes: u64,
    /// ASTC's: coverage in A, not G.
    pub coverage_in_alpha: bool,
}

impl AtlasGpu {
    /// Whether it has `layer`, within what a sprite's flags can carry: a frame past it shows its shape.
    pub fn holds(&self, layer: u32) -> bool {
        layer < self.layers.min(1 << 16)
    }
}

/// The renderer's atlases, by name.
#[derive(Debug, Default)]
pub(crate) struct Atlases {
    list: Vec<AtlasGpu>,
    /// The last name given: names never come round again, so a sprite naming an atlas let go shows its shape.
    last: u32,
}

impl Atlases {
    /// Uploads `sheets`' frames from `top` down as one atlas, see the [module docs](self).
    pub(crate) fn load(
        &mut self,
        gpu: &GpuContext,
        sheets: &[&ArchivedEffectSheet],
        top: AtlasTop,
    ) -> Result<EffectAtlas, EffectAtlasError> {
        let first = sheets.first().ok_or(EffectAtlasError::Empty)?.format();
        if let Some(other) = sheets.iter().map(|sheet| sheet.format()).find(|&format| format != first) {
            return Err(EffectAtlasError::Formats { first, other });
        }
        check_format(gpu, first)?;
        let frames: Vec<u32> = sheets.iter().map(|sheet| sheet.frames()).collect();
        let layers: u32 = frames.iter().sum();
        let limit = gpu.device().limits().max_texture_array_layers;
        if layers > limit {
            return Err(EffectAtlasError::Layers { layers, limit });
        }
        let format = wgpu_format(first);
        let skip = top.first_level();
        let side = LAYER_SIZE >> skip;
        let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("vfx atlas"),
            size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: layers },
            mip_level_count: LAYER_LEVELS - skip,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let (block_width, block_height) = first.block_dimensions();
        let mut layer = 0;
        for sheet in sheets {
            for frame in 0..sheet.frames() {
                for level in skip..LAYER_LEVELS {
                    let data = sheet.level(frame, level).expect("validated when read");
                    let size = LAYER_SIZE >> level;
                    let extent = wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 };
                    gpu.queue().write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &texture,
                            mip_level: level - skip,
                            origin: wgpu::Origin3d { x: 0, y: 0, z: layer },
                            aspect: wgpu::TextureAspect::All,
                        },
                        data,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(size.div_ceil(block_width) * first.block_bytes()),
                            rows_per_image: Some(size.div_ceil(block_height)),
                        },
                        extent.physical_size(format),
                    );
                }
                layer += 1;
            }
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("vfx atlas"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        self.last += 1;
        let id = VfxAtlasId(self.last);
        let bytes = top.bytes(u64::from(layers));
        let sheets = sheets
            .iter()
            .zip(layer_table(&frames))
            .map(|(sheet, first_layer)| VfxSheet {
                atlas: id,
                first_layer,
                frames: sheet.frames(),
                timing: timing(sheet.timing()),
            })
            .collect();
        let coverage_in_alpha = matches!(first, TextureFormat::Astc { .. });
        self.list.push(AtlasGpu { id, view, layers, bytes, coverage_in_alpha });
        Ok(EffectAtlas { id, sheets, layers, bytes })
    }

    /// Lets `id` go, saying whether it was held.
    pub(crate) fn release(&mut self, id: VfxAtlasId) -> bool {
        let before = self.list.len();
        self.list.retain(|atlas| atlas.id != id);
        self.list.len() != before
    }

    pub(crate) fn get(&self, id: VfxAtlasId) -> Option<&AtlasGpu> {
        self.list.iter().find(|atlas| atlas.id == id)
    }

    /// What every atlas holds: bytes and layers.
    pub(crate) fn resident(&self) -> (u64, u32) {
        self.list.iter().fold((0, 0), |(bytes, layers), atlas| (bytes + atlas.bytes, layers + atlas.layers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each sheet starts where the one before it ends, the first at 0: the cooked layers go up as they are.
    #[test]
    fn each_sheet_starts_where_the_last_ended() {
        assert_eq!(layer_table(&[16, 4, 1, 9]), [0, 16, 20, 21]);
        assert_eq!(layer_table(&[]), [] as [u32; 0]);
    }

    #[test]
    fn a_sheets_timing_reads_as_it_was_cooked() {
        assert_eq!(timing(SheetTiming::Life), VfxSheetTiming::Life);
        let rate = SheetTiming::PerSecond { rate: 12.0, looped: true };
        assert_eq!(timing(rate), VfxSheetTiming::PerSecond { rate: 12.0, looped: true });
    }
}
