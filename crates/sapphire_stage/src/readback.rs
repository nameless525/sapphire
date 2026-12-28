//! Reading a frame's pixels back from the GPU, for a caller that drew into a texture.

use std::sync::mpsc;

use sapphire_render::graph::{FrameGraph, TextureId};
use sapphire_rhi::{GpuContext, wgpu};

/// A frame read back from the GPU: a buffer the frame's target is copied into, after the
/// frame's passes, then mapped and stripped of its row padding.
pub struct Readback {
    buffer: wgpu::Buffer,
    width: u32,
    height: u32,
    padded_row_bytes: u32,
}

impl Readback {
    /// A row of 4 byte pixels, as a copy into a buffer lays it out.
    pub fn padded_row_bytes(width: u32) -> u64 {
        (u64::from(width) * 4).next_multiple_of(u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT))
    }

    /// For a known-valid four-byte colour target. Use [`Self::try_new`] for caller-supplied sizes.
    pub fn new(gpu: &GpuContext, width: u32, height: u32) -> Self {
        Self::try_new(gpu, width, height).expect("a supported capture size")
    }

    /// Reject empty and oversize captures before creating the GPU buffer.
    pub fn try_new(gpu: &GpuContext, width: u32, height: u32) -> Result<Self, String> {
        let limits = gpu.device().limits();
        if width == 0 || height == 0 || width.max(height) > limits.max_texture_dimension_2d {
            return Err(format!(
                "a {width}x{height} frame can't be read back: this device's largest target is {} a side",
                limits.max_texture_dimension_2d
            ));
        }
        let row_bytes = Self::padded_row_bytes(width);
        let padded_row_bytes = u32::try_from(row_bytes).map_err(|_| "readback row too wide")?;
        let size = row_bytes * u64::from(height);
        if size > limits.max_buffer_size || size > isize::MAX as u64 {
            return Err(format!("readback buffer too large ({size} bytes)"));
        }
        let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: gpu.label("capture readback"),
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self { buffer, width, height, padded_row_bytes })
    }

    /// Adds the pass that copies `target` here, after every pass before it that writes it.
    /// For a known matching target. Use [`Self::try_record`] to check external targets.
    pub fn record<'f>(&'f self, graph: &mut FrameGraph<'f>, target: TextureId) {
        self.try_record(graph, target).expect("a matching capture target");
    }

    /// Validate the complete target before adding a pass. A failed request leaves the graph untouched.
    pub fn try_record<'f>(&'f self, graph: &mut FrameGraph<'f>, target: TextureId) -> Result<(), String> {
        let desc = graph.texture_2d_desc(target).ok_or("expected a single 2D readback target")?;
        if (desc.width, desc.height) != (self.width, self.height) {
            return Err("readback target dimensions do not match the buffer".into());
        }
        if desc.sample_count != 1 || !desc.usage.contains(wgpu::TextureUsages::COPY_SRC) {
            return Err("readback requires a single-sampled copy source".into());
        }
        if desc.format.is_depth_stencil_format()
            || desc.format.block_dimensions() != (1, 1)
            || desc.format.block_copy_size(None) != Some(4)
        {
            return Err(format!("unsupported readback format {:?}", desc.format));
        }
        let (buffer, padded_row_bytes, height) = (&self.buffer, self.padded_row_bytes, self.height);
        graph.add_pass("readback").read(target).side_effect().record(move |ctx| {
            let texture = ctx.texture(target);
            ctx.encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded_row_bytes),
                        rows_per_image: Some(height),
                    },
                },
                texture.size(),
            );
        });
        Ok(())
    }

    /// Waits for the GPU to finish the frame and returns its pixels, as tightly packed rows of
    /// the target's format.
    pub fn read(&self, gpu: &GpuContext) -> Result<Vec<u8>, String> {
        let (sender, receiver) = mpsc::channel();
        self.buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            // The receiver outlives the poll below, so the send can't fail.
            let _ = sender.send(result);
        });
        let pixels = (|| {
            gpu.device().poll(wgpu::PollType::wait_indefinitely()).map_err(|error| error.to_string())?;
            receiver.recv().map_err(|error| error.to_string())?.map_err(|error| error.to_string())?;
            let mapped = self.buffer.get_mapped_range(..).map_err(|error| error.to_string())?;
            let row_bytes = self.width as usize * 4;
            let mut pixels = Vec::with_capacity(row_bytes * self.height as usize);
            for row in mapped.chunks_exact(self.padded_row_bytes as usize) {
                pixels.extend_from_slice(&row[..row_bytes]);
            }
            Ok(pixels)
        })();
        // Views must be gone before unmapping. Also cancel a pending map if polling failed.
        self.buffer.unmap();
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sapphire_rhi::{GpuContextDesc, GpuInstance, GpuInstanceDesc};

    #[test]
    #[ignore = "needs a GPU; runs headlessly"]
    fn repeated_maps_and_copies_release_the_buffer_and_strip_padding() {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu =
            GpuContext::new(&instance, &GpuContextDesc { hold_errors: true, ..Default::default() }, None)
                .expect("device");
        let (width, height) = (3, 2);
        assert!(Readback::try_new(&gpu, 0, height).is_err());
        assert!(Readback::try_new(&gpu, width, 0).is_err());
        assert!(Readback::try_new(&gpu, u32::MAX, u32::MAX).is_err());
        let readback = Readback::try_new(&gpu, width, height).unwrap();
        let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let mismatch = Readback::new(&gpu, width + 1, height);
        let mut graph = FrameGraph::new();
        let id = graph.import_texture("capture", &view);
        assert!(mismatch.try_record(&mut graph, id).is_err());
        let mut desc = graph.texture_2d_desc(id).unwrap();
        desc.format = wgpu::TextureFormat::Rgba16Float;
        let wrong = graph.create_texture("unsupported", desc);
        assert!(readback.try_record(&mut graph, wrong).is_err());
        assert_eq!(graph.passes(), 0);
        readback.try_record(&mut graph, id).unwrap();
        assert_eq!(graph.passes(), 1);
        for value in [17, 203] {
            let pixels = vec![value; (width * height * 4) as usize];
            gpu.queue().write_texture(
                texture.as_image_copy(),
                &pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                texture.size(),
            );
            let mut encoder = gpu.device().create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback.buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(readback.padded_row_bytes),
                        rows_per_image: Some(height),
                    },
                },
                texture.size(),
            );
            gpu.queue().submit([encoder.finish()]);
            assert_eq!(readback.read(&gpu).expect("read"), pixels);
            assert_eq!(readback.read(&gpu).expect("read again"), pixels);
        }
        assert_eq!(gpu.first_error(), None);
    }
}
