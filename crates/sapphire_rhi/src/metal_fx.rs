//! MetalFX, the Metal backend's own upscalers (M6 W17a and W17b; spec §5.12 "Anti-aliasing and upscaling").
//!
//! [`TemporalScaler`] wraps MetalFX's temporal scaler, which the renderer can run in temporal AA's resolve's
//! place on Apple's desktops; [`SpatialScaler`] its spatial scaler, which the renderer can run in the phones'
//! edge upscale's place (W17b's spike). Both are dev arms the timed sitting prices.
//! The types exist on every target: off Apple's devices, on another backend and on the iOS Simulator
//! (which has no MetalFX framework) `new` answers [`MetalFxError::Unsupported`], and
//! [`GpuCaps::metal_fx`](crate::GpuCaps::metal_fx) says so before anything asks.
//!
//! # Below wgpu
//!
//! MetalFX encodes into a raw `MTLCommandBuffer` and reads raw `MTLTexture`s, which wgpu 30 hands out only
//! through its `as_hal` escapes. Three facts of wgpu 30 shape [`TemporalScaler::encode`]:
//!
//! - **An encoder is wgpu's or raw, never both.** Once `CommandEncoder::as_hal_mut` has run on it,
//!   wgpu-core marks it raw (`command/mod.rs`, `EncodingApi::Raw`), and a later wgpu call on it panics
//!   ("Mixing the wgpu encoding API with the raw encoding API is not permitted"). So the scaler takes an
//!   encoder of its own, with no debug group and no timestamp on it: the frame graph's raw-encoder pass.
//! - **A texture's `as_hal` holds the device's snatch lock until its guard drops** (`as_hal.rs`), and a
//!   second guard on the same thread panics in debug builds ("attempted to acquire a snatch lock
//!   recursively"). So each raw texture is retained and its guard dropped before the next is taken, and
//!   the encoder is opened only after.
//! - **wgpu-core's initialization tracking can't see a raw write.** A texture it thinks unwritten is
//!   zero-filled before a wgpu pass reads it, so the scaler's output must be one wgpu has already
//!   written (a persistent texture cleared once), never a frame graph transient made for the frame.
//!
//! wgpu-hal's Metal textures are Private unless made `TRANSIENT_ATTACHMENT` (memoryless), so none of the
//! scaler's textures may be memoryless; its command buffers retain what they use
//! (`retain_command_buffer_references` is on by default), and Metal's tracked hazards order the raw
//! command buffer against the ones submitted around it, with no fence. `TextureView` has no raw accessor,
//! so the scaler takes whole textures.
//!
//! # The licence
//!
//! `objc2-metal-fx` is taken under Zlib (it offers Zlib, Apache-2.0 or MIT), which owes no notice in a
//! binary. MetalFX itself is Apple's system framework, linked from the OS: it ships nothing of ours.

use std::time::Duration;

use wgpu::{TextureFormat, TextureUsages};

/// Which of MetalFX's scalers the device runs ([`GpuCaps::metal_fx`](crate::GpuCaps::metal_fx)), probed
/// from the adapter's own `MTLDevice`, never from the OS's version. Both false off Apple, on Vulkan on a Mac
/// and on the iOS Simulator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MetalFxSupport {
    /// The temporal scaler, with the reactive mask the renderer needs (macOS 14.4 and iOS 17.4, above the
    /// engine's floors of 14.0 and 17.0; asked of the descriptor with `respondsToSelector:`).
    pub temporal: bool,
    /// The spatial scaler (M6 W17b's spike).
    pub spatial: bool,
}

/// Why a MetalFX scaler couldn't be made or run.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MetalFxError {
    /// No MetalFX here: not Apple's device, not Metal, the iOS Simulator, or a GPU or OS without the scaler.
    #[error("MetalFX isn't available on this device")]
    Unsupported,
    /// A texture in a format MetalFX doesn't take, or the scaler refused the formats together.
    #[error("MetalFX takes no {format:?} {texture} texture")]
    Format { texture: &'static str, format: TextureFormat },
    /// A texture made without a usage the scaler needs: refused at creation, never a GPU fault.
    #[error("the {texture} texture lacks the usage MetalFX needs ({needs:?}, made with {has:?})")]
    Usage { texture: &'static str, needs: u64, has: TextureUsages },
    /// MetalFX returned no scaler for this descriptor.
    #[error("MetalFX made no scaler for {input:?} to {output:?}")]
    Creation { input: (u32, u32), output: (u32, u32) },
    /// A frame's texture isn't the one the scaler was made for: its size, format or usage differs.
    #[error("the {texture} texture differs from the scaler's descriptor")]
    Mismatch { texture: &'static str },
}

/// One texture a scaler reads or writes: its format and the usages it is made with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScalerTexture {
    pub format: TextureFormat,
    pub usage: TextureUsages,
}

/// What a [`TemporalScaler`] is made for. Every texture is at the input's size but the output, at the
/// output's; MetalFX's textures are fixed-size, so a new size is a new scaler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TemporalScalerDesc {
    pub input_size: (u32, u32),
    pub output_size: (u32, u32),
    /// HDR color, linear.
    pub color: ScalerTexture,
    /// Depth; reverse-Z.
    pub depth: ScalerTexture,
    /// Motion, two channels: where each pixel was last frame ([`TemporalScalerFrame::motion_scale`]).
    pub motion: ScalerTexture,
    /// The reactive mask, one channel: 1 takes the pixel from this frame alone.
    pub reactive: ScalerTexture,
    pub output: ScalerTexture,
}

/// One frame's textures and state for [`TemporalScaler::encode`], each texture as its descriptor said.
#[derive(Clone, Copy, Debug)]
pub struct TemporalScalerFrame<'a> {
    pub color: &'a wgpu::Texture,
    pub depth: &'a wgpu::Texture,
    pub motion: &'a wgpu::Texture,
    pub reactive: &'a wgpu::Texture,
    /// 1 × 1, `R16Float`: its red multiplies the input color for MetalFX's own tone mapping.
    pub exposure: &'a wgpu::Texture,
    pub output: &'a wgpu::Texture,
    /// The projection's jitter in input pixels, as MetalFX takes it (`jitterOffsetX/Y`).
    pub jitter: [f32; 2],
    /// What MetalFX multiplies the motion texture's two channels by to get input pixels toward where the
    /// pixel was last frame (`motionVectorScaleX/Y`).
    pub motion_scale: [f32; 2],
    /// Drops the scaler's history this frame.
    pub reset: bool,
}

/// What making a scaler cost (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScalerCost {
    /// The CPU time `new` took. MetalFX returns at once and compiles its fastest scaler in the background
    /// (`requiresSynchronousInitialization` is off), so this is the call, not the compile.
    pub creation: Duration,
    /// How much the device's allocated bytes (`MTLDevice.currentAllocatedSize`) grew across `new`: the
    /// scaler's history and working textures, as far as MetalFX allocates them at once.
    pub bytes: u64,
}

/// MetalFX's temporal scaler (see the module docs). On every target; made only where
/// [`MetalFxSupport::temporal`] is.
#[derive(Debug)]
pub struct TemporalScaler {
    desc: TemporalScalerDesc,
    cost: ScalerCost,
    #[cfg(all(target_vendor = "apple", not(target_abi = "sim")))]
    raw: apple::RawTemporalScaler,
}

impl TemporalScaler {
    /// A scaler for `desc` on `device`, with `depthReversed` on, auto exposure off and the reactive mask on.
    ///
    /// # Errors
    ///
    /// [`MetalFxError::Unsupported`] where MetalFX doesn't run; a format, usage or creation error where
    /// MetalFX refuses `desc`.
    pub fn new(device: &wgpu::Device, desc: &TemporalScalerDesc) -> Result<Self, MetalFxError> {
        check_output(desc)?;
        #[cfg(all(target_vendor = "apple", not(target_abi = "sim")))]
        {
            let (raw, cost) = apple::RawTemporalScaler::new(device, desc)?;
            Ok(Self { desc: *desc, cost, raw })
        }
        #[cfg(not(all(target_vendor = "apple", not(target_abi = "sim"))))]
        {
            let _ = (device, desc);
            Err(MetalFxError::Unsupported)
        }
    }

    /// What it was made for.
    pub fn desc(&self) -> &TemporalScalerDesc {
        &self.desc
    }

    /// What making it cost.
    pub fn cost(&self) -> ScalerCost {
        self.cost
    }

    /// Encodes the scaler's work for `frame` into `encoder`, which must be a fresh encoder of its own: after
    /// this call it is raw, and any wgpu call on it panics (see the module docs). Push no debug group and
    /// write no timestamp on it.
    ///
    /// # Errors
    ///
    /// [`MetalFxError::Mismatch`] if a texture isn't the size, format or usage the scaler was made for;
    /// nothing is encoded then.
    pub fn encode(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &TemporalScalerFrame<'_>,
    ) -> Result<(), MetalFxError> {
        let desc = &self.desc;
        let inputs = [
            ("color", frame.color, desc.color, desc.input_size),
            ("depth", frame.depth, desc.depth, desc.input_size),
            ("motion", frame.motion, desc.motion, desc.input_size),
            ("reactive", frame.reactive, desc.reactive, desc.input_size),
            ("output", frame.output, desc.output, desc.output_size),
        ];
        for (texture, given, expected, size) in inputs {
            check_frame(texture, given, expected, size)?;
        }
        if frame.exposure.format() != EXPOSURE_FORMAT
            || (frame.exposure.width(), frame.exposure.height()) != (1, 1)
            || !frame.exposure.usage().contains(TextureUsages::TEXTURE_BINDING)
            || frame.exposure.sample_count() != 1
        {
            return Err(MetalFxError::Mismatch { texture: "exposure" });
        }
        #[cfg(all(target_vendor = "apple", not(target_abi = "sim")))]
        {
            self.raw.encode(encoder, frame)
        }
        #[cfg(not(all(target_vendor = "apple", not(target_abi = "sim"))))]
        {
            let _ = encoder;
            Err(MetalFxError::Unsupported)
        }
    }
}

/// The exposure texture's format, 1 × 1 ([`TemporalScalerFrame::exposure`]).
pub const EXPOSURE_FORMAT: TextureFormat = TextureFormat::R16Float;

/// What a [`SpatialScaler`] is made for: the input at its size, the output at its; a new size is a new scaler.
///
/// The scaler works in MetalFX's Perceptual mode, on values encoded for display ("a perceptual color space
/// (sRGB)", says its header), which is what the engine's post writes. An sRGB format is told to MetalFX as its
/// plain twin, and its texture handed over through a plain view of the same bytes, so the scaler works on the
/// encoded values the mode asks for, never on the linear light an sRGB read decodes them to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpatialScalerDesc {
    pub input_size: (u32, u32),
    pub output_size: (u32, u32),
    /// The display-encoded frame to upscale.
    pub color: ScalerTexture,
    pub output: ScalerTexture,
}

/// MetalFX's spatial scaler (M6 W17b's spike; see the module docs). On every target; made only where
/// [`MetalFxSupport::spatial`] is.
#[derive(Debug)]
pub struct SpatialScaler {
    desc: SpatialScalerDesc,
    cost: ScalerCost,
    #[cfg(all(target_vendor = "apple", not(target_abi = "sim")))]
    raw: apple::RawSpatialScaler,
}

impl SpatialScaler {
    /// A scaler for `desc` on `device`, in Perceptual mode ([`SpatialScalerDesc`]).
    ///
    /// # Errors
    ///
    /// [`MetalFxError::Unsupported`] where MetalFX doesn't run; a format, usage or creation error where
    /// MetalFX refuses `desc`.
    pub fn new(device: &wgpu::Device, desc: &SpatialScalerDesc) -> Result<Self, MetalFxError> {
        #[cfg(all(target_vendor = "apple", not(target_abi = "sim")))]
        {
            let (raw, cost) = apple::RawSpatialScaler::new(device, desc)?;
            Ok(Self { desc: *desc, cost, raw })
        }
        #[cfg(not(all(target_vendor = "apple", not(target_abi = "sim"))))]
        {
            let _ = (device, desc);
            Err(MetalFxError::Unsupported)
        }
    }

    /// What it was made for.
    pub fn desc(&self) -> &SpatialScalerDesc {
        &self.desc
    }

    /// What making it cost.
    pub fn cost(&self) -> ScalerCost {
        self.cost
    }

    /// Encodes the upscale of `color` into `output` into `encoder`, which must be a fresh encoder of its own, as
    /// [`TemporalScaler::encode`]'s is: after this call it is raw.
    ///
    /// # Errors
    ///
    /// [`MetalFxError::Mismatch`] if a texture isn't the size, format or usage the scaler was made for;
    /// nothing is encoded then.
    pub fn encode(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::Texture,
        output: &wgpu::Texture,
    ) -> Result<(), MetalFxError> {
        let desc = &self.desc;
        check_frame("color", color, desc.color, desc.input_size)?;
        check_frame("output", output, desc.output, desc.output_size)?;
        #[cfg(all(target_vendor = "apple", not(target_abi = "sim")))]
        {
            self.raw.encode(encoder, color, output)
        }
        #[cfg(not(all(target_vendor = "apple", not(target_abi = "sim"))))]
        {
            let _ = encoder;
            Err(MetalFxError::Unsupported)
        }
    }
}

/// Checks that a frame's texture is the one its scaler was made for: its size, format and usages, single-sampled.
fn check_frame(
    texture: &'static str,
    given: &wgpu::Texture,
    expected: ScalerTexture,
    size: (u32, u32),
) -> Result<(), MetalFxError> {
    let matches = (given.width(), given.height()) == size
        && given.format() == expected.format
        && given.usage().contains(expected.usage)
        && given.sample_count() == 1;
    if matches { Ok(()) } else { Err(MetalFxError::Mismatch { texture }) }
}

/// What `adapter` runs of MetalFX.
pub(crate) fn support(adapter: &wgpu::Adapter) -> MetalFxSupport {
    #[cfg(all(target_vendor = "apple", not(target_abi = "sim")))]
    {
        apple::support(adapter)
    }
    #[cfg(not(all(target_vendor = "apple", not(target_abi = "sim"))))]
    {
        let _ = adapter;
        MetalFxSupport::default()
    }
}

/// The Metal usages wgpu-hal 30 gives a texture made with `usage` (its `conv::map_texture_usage`): what a
/// scaler's `*TextureUsage` must be within.
fn metal_usage(format: TextureFormat, usage: TextureUsages) -> u64 {
    // MTLTextureUsage's bits.
    const SHADER_READ: u64 = 0x1;
    const SHADER_WRITE: u64 = 0x2;
    const RENDER_TARGET: u64 = 0x4;
    const PIXEL_FORMAT_VIEW: u64 = 0x10;
    let mut bits = 0;
    if usage.contains(TextureUsages::RENDER_ATTACHMENT) {
        bits |= RENDER_TARGET;
    }
    if usage.intersects(TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING) {
        bits |= SHADER_READ;
    }
    if usage.contains(TextureUsages::STORAGE_BINDING) {
        bits |= SHADER_WRITE;
    }
    if format.is_combined_depth_stencil_format() {
        bits |= PIXEL_FORMAT_VIEW;
    }
    bits
}

/// The shortest side MetalFX's temporal scaler writes. Asked for a shorter one it answers no error: it makes a
/// texture of no width or height for itself, and Metal ends the process.
const SHORTEST_OUTPUT: u32 = 4;

fn check_output(desc: &TemporalScalerDesc) -> Result<(), MetalFxError> {
    let (input, output) = (desc.input_size, desc.output_size);
    if output.0.min(output.1) < SHORTEST_OUTPUT {
        return Err(MetalFxError::Creation { input, output });
    }
    Ok(())
}

/// Checks that a texture made with `given` has every Metal usage bit in `needs`.
#[cfg_attr(
    not(any(test, all(target_vendor = "apple", not(target_abi = "sim")))),
    expect(dead_code, reason = "Apple's devices and the tests only")
)]
fn check_usage(texture: &'static str, given: ScalerTexture, needs: u64) -> Result<(), MetalFxError> {
    if needs & !metal_usage(given.format, given.usage) == 0 {
        Ok(())
    } else {
        Err(MetalFxError::Usage { texture, needs, has: given.usage })
    }
}

#[cfg(all(target_vendor = "apple", not(target_abi = "sim")))]
mod apple;

#[cfg(test)]
mod tests {
    use super::*;

    /// A side under four pixels aborts inside Metal, so the scaler refuses it before asking.
    #[test]
    fn an_output_too_small_for_metalfx_is_refused() {
        let texture =
            ScalerTexture { format: TextureFormat::Rgba16Float, usage: TextureUsages::TEXTURE_BINDING };
        let desc = |output_size| TemporalScalerDesc {
            input_size: (2, 2),
            output_size,
            color: texture,
            depth: texture,
            motion: texture,
            reactive: texture,
            output: texture,
        };
        for output in [(1, 1), (3, 64), (64, 3)] {
            let refused = MetalFxError::Creation { input: (2, 2), output };
            assert_eq!(check_output(&desc(output)), Err(refused));
        }
        assert_eq!(check_output(&desc((4, 4))), Ok(()));
    }

    #[test]
    fn usages_map_as_wgpu_hal_makes_them() {
        let color = TextureFormat::Rgba16Float;
        assert_eq!(metal_usage(color, TextureUsages::TEXTURE_BINDING), 0x1);
        assert_eq!(
            metal_usage(color, TextureUsages::STORAGE_BINDING | TextureUsages::RENDER_ATTACHMENT),
            0x7
        );
        assert_eq!(metal_usage(TextureFormat::Depth32FloatStencil8, TextureUsages::TEXTURE_BINDING), 0x11);
        let sampled = ScalerTexture { format: color, usage: TextureUsages::TEXTURE_BINDING };
        assert_eq!(check_usage("color", sampled, 0x1), Ok(()));
        assert!(matches!(
            check_usage("output", sampled, 0x2),
            Err(MetalFxError::Usage { texture: "output", .. })
        ));
    }
}
