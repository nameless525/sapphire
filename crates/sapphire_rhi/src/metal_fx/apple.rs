//! MetalFX on Apple's devices: the Objective-C behind [`super`]'s types. Backend code in the one crate rule
//! R7 lets pick and extend backends (ADR 0001).

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{Message, sel};
use objc2_metal::{MTLDevice, MTLPixelFormat, MTLTexture};
use objc2_metal_fx::{
    MTLFXSpatialScaler, MTLFXSpatialScalerBase, MTLFXSpatialScalerColorProcessingMode,
    MTLFXSpatialScalerDescriptor, MTLFXTemporalScaler, MTLFXTemporalScalerBase,
    MTLFXTemporalScalerDescriptor,
};
use sapphire_time::Stopwatch;
use wgpu::TextureFormat;
use wgpu::hal::api::Metal;

use super::{
    MetalFxError, MetalFxSupport, ScalerCost, ScalerTexture, SpatialScalerDesc, TemporalScalerDesc,
    TemporalScalerFrame, check_usage,
};

/// What the adapter's `MTLDevice` runs of MetalFX: nothing for an adapter of another backend.
pub(super) fn support(adapter: &wgpu::Adapter) -> MetalFxSupport {
    // SAFETY: the guard is read and dropped here; nothing is destroyed through it.
    let Some(hal) = (unsafe { adapter.as_hal::<Metal>() }) else {
        return MetalFxSupport::default();
    };
    let device = hal.raw_device();
    // SAFETY: class methods asked of a live device; the descriptor is a fresh object, asked whether it answers
    // the reactive mask's setter (macOS 14.4 and iOS 17.4), which is never called here.
    unsafe {
        let temporal = MTLFXTemporalScalerDescriptor::supportsDevice(device)
            && MTLFXTemporalScalerDescriptor::new().respondsToSelector(sel!(setReactiveMaskTextureEnabled:));
        MetalFxSupport { temporal, spatial: MTLFXSpatialScalerDescriptor::supportsDevice(device) }
    }
}

/// The scaler's Objective-C object.
#[derive(Debug)]
pub(super) struct RawTemporalScaler(Retained<ProtocolObject<dyn MTLFXTemporalScaler>>);

// SAFETY: MetalFX's scalers are plain Objective-C objects with no thread affinity; the wrapper reaches its
// object only through `&mut self` (`encode`), so one thread at a time uses it, and `&self` touches nothing of
// it. That is what lets the renderer record the scaler's pass on a frame graph worker.
unsafe impl Send for RawTemporalScaler {}
// SAFETY: as above: no `&self` method touches the object.
unsafe impl Sync for RawTemporalScaler {}

impl RawTemporalScaler {
    /// Makes the scaler in an autorelease pool of its own: it is made on the frame thread, which has none (an
    /// offscreen run has no run loop to drain one), as wgpu-hal makes its own objects in pools.
    pub(super) fn new(
        device: &wgpu::Device,
        desc: &TemporalScalerDesc,
    ) -> Result<(Self, ScalerCost), MetalFxError> {
        autoreleasepool(|_| Self::make(device, desc))
    }

    fn make(device: &wgpu::Device, desc: &TemporalScalerDesc) -> Result<(Self, ScalerCost), MetalFxError> {
        // SAFETY: the guard is dropped at the end of this function; nothing is destroyed through it.
        let hal = unsafe { device.as_hal::<Metal>() }.ok_or(MetalFxError::Unsupported)?;
        let device = hal.raw_device();
        // SAFETY: a class method asked of a live device.
        if !unsafe { MTLFXTemporalScalerDescriptor::supportsDevice(device) } {
            return Err(MetalFxError::Unsupported);
        }
        // SAFETY: a fresh descriptor, owned here.
        let descriptor = unsafe { MTLFXTemporalScalerDescriptor::new() };
        if !descriptor.respondsToSelector(sel!(setReactiveMaskTextureEnabled:)) {
            return Err(MetalFxError::Unsupported);
        }
        let format = |texture, given: ScalerTexture| {
            pixel_format(given.format).ok_or(MetalFxError::Format { texture, format: given.format })
        };
        let (input, output) = (desc.input_size, desc.output_size);
        // SAFETY: setters of a fresh descriptor, each given a value of its own type; the reactive mask's two
        // exist, as `respondsToSelector:` said above.
        unsafe {
            descriptor.setColorTextureFormat(format("color", desc.color)?);
            descriptor.setDepthTextureFormat(format("depth", desc.depth)?);
            descriptor.setMotionTextureFormat(format("motion", desc.motion)?);
            descriptor.setOutputTextureFormat(format("output", desc.output)?);
            descriptor.setReactiveMaskTextureEnabled(true);
            descriptor.setReactiveMaskTextureFormat(format("reactive", desc.reactive)?);
            descriptor.setInputWidth(input.0 as usize);
            descriptor.setInputHeight(input.1 as usize);
            descriptor.setOutputWidth(output.0 as usize);
            descriptor.setOutputHeight(output.1 as usize);
            descriptor.setAutoExposureEnabled(false);
            // Returns at once and compiles a faster scaler in the background, at the same image quality.
            descriptor.setRequiresSynchronousInitialization(false);
            descriptor.setInputContentPropertiesEnabled(false);
        }
        let before = device.currentAllocatedSize();
        let stopwatch = Stopwatch::start();
        // SAFETY: a configured descriptor and a live device; MetalFX answers nil for what it can't make.
        let scaler = unsafe { descriptor.newTemporalScalerWithDevice(device) }
            .ok_or(MetalFxError::Creation { input, output })?;
        let creation = stopwatch.elapsed();
        let bytes = device.currentAllocatedSize().saturating_sub(before) as u64;
        // SAFETY: getters of the scaler just made.
        let needs = unsafe {
            [
                ("color", desc.color, scaler.colorTextureUsage()),
                ("depth", desc.depth, scaler.depthTextureUsage()),
                ("motion", desc.motion, scaler.motionTextureUsage()),
                ("reactive", desc.reactive, scaler.reactiveTextureUsage()),
                ("output", desc.output, scaler.outputTextureUsage()),
            ]
        };
        for (texture, given, usage) in needs {
            check_usage(texture, given, usage.0 as u64)?;
        }
        // SAFETY: a setter of the scaler just made: the engine's depth is reverse-Z.
        unsafe { scaler.setDepthReversed(true) };
        Ok((Self(scaler), ScalerCost { creation, bytes }))
    }

    pub(super) fn encode(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &TemporalScalerFrame<'_>,
    ) -> Result<(), MetalFxError> {
        // One texture's guard at a time: each holds the device's snatch lock, which a second guard on this
        // thread would take recursively (a panic in debug builds). The raw texture is retained past its guard.
        let raw = |texture: &wgpu::Texture| {
            // SAFETY: the guard drops at the end of this closure, before the next is taken; the retained
            // texture is never destroyed by us, and the command buffer retains it for the GPU's use.
            let hal = unsafe { texture.as_hal::<Metal>() }.ok_or(MetalFxError::Unsupported)?;
            Ok::<_, MetalFxError>(hal.raw_handle().retain())
        };
        let color = raw(frame.color)?;
        let depth = raw(frame.depth)?;
        let motion = raw(frame.motion)?;
        let reactive = raw(frame.reactive)?;
        let exposure = raw(frame.exposure)?;
        let output = raw(frame.output)?;
        let scaler = &self.0;
        // SAFETY: setters of the scaler with textures of the formats and sizes its descriptor gave (the caller
        // checked them), each retained for the call.
        unsafe {
            scaler.setColorTexture(Some(&color));
            scaler.setDepthTexture(Some(&depth));
            scaler.setMotionTexture(Some(&motion));
            scaler.setReactiveMaskTexture(Some(&reactive));
            scaler.setExposureTexture(Some(&exposure));
            scaler.setOutputTexture(Some(&output));
            scaler.setInputContentWidth(frame.color.width() as usize);
            scaler.setInputContentHeight(frame.color.height() as usize);
            scaler.setPreExposure(1.0);
            scaler.setJitterOffsetX(frame.jitter[0]);
            scaler.setJitterOffsetY(frame.jitter[1]);
            scaler.setMotionVectorScaleX(frame.motion_scale[0]);
            scaler.setMotionVectorScaleY(frame.motion_scale[1]);
            scaler.setReset(frame.reset);
        }
        // SAFETY: the encoder is the scaler's own (the caller's contract): nothing records through wgpu while the
        // closure runs, the command buffer isn't ended here, and nothing is destroyed. wgpu-core opens the
        // encoder's command buffer before the closure sees it.
        // MetalFX's encoders are opened on the frame graph's worker, which has no pool of its own: one around the
        // call, as wgpu-hal puts one around each encoder it opens, so nothing it autoreleases outlives the frame.
        let encoded = unsafe {
            encoder.as_hal_mut::<Metal, _, _>(|hal| {
                let buffer = hal?.raw_command_buffer()?;
                autoreleasepool(|_| scaler.encodeToCommandBuffer(buffer));
                Some(())
            })
        };
        encoded.ok_or(MetalFxError::Unsupported)
    }
}

/// MetalFX's spatial scaler's Objective-C object, and the plain view of the last sRGB output it wrote, kept with
/// the texture it views, since the output is persistent.
#[derive(Debug)]
pub(super) struct RawSpatialScaler {
    scaler: Retained<ProtocolObject<dyn MTLFXSpatialScaler>>,
    output_view: Option<(RawTexture, RawTexture)>,
}

/// A Metal texture, retained.
type RawTexture = Retained<ProtocolObject<dyn MTLTexture>>;

// SAFETY: as `RawTemporalScaler`'s: one thread at a time, through `&mut self`.
unsafe impl Send for RawSpatialScaler {}
// SAFETY: as above: no `&self` method touches the object.
unsafe impl Sync for RawSpatialScaler {}

impl RawSpatialScaler {
    /// Makes the scaler in an autorelease pool of its own: it is made on the frame thread, which has none (an
    /// offscreen run has no run loop to drain one), as wgpu-hal makes its own objects in pools.
    pub(super) fn new(
        device: &wgpu::Device,
        desc: &SpatialScalerDesc,
    ) -> Result<(Self, ScalerCost), MetalFxError> {
        autoreleasepool(|_| Self::make(device, desc))
    }

    fn make(device: &wgpu::Device, desc: &SpatialScalerDesc) -> Result<(Self, ScalerCost), MetalFxError> {
        // SAFETY: the guard is dropped at the end of this function; nothing is destroyed through it.
        let hal = unsafe { device.as_hal::<Metal>() }.ok_or(MetalFxError::Unsupported)?;
        let device = hal.raw_device();
        // SAFETY: a class method asked of a live device.
        if !unsafe { MTLFXSpatialScalerDescriptor::supportsDevice(device) } {
            return Err(MetalFxError::Unsupported);
        }
        // An sRGB texture is handed over through a plain view (`SpatialScalerDesc`), so MetalFX is told the plain
        // format.
        let format = |texture, given: ScalerTexture| {
            pixel_format(given.format.remove_srgb_suffix())
                .ok_or(MetalFxError::Format { texture, format: given.format })
        };
        let (input, output) = (desc.input_size, desc.output_size);
        // SAFETY: a fresh descriptor, owned here, and its setters, each given a value of its own type.
        let descriptor = unsafe {
            let descriptor = MTLFXSpatialScalerDescriptor::new();
            descriptor.setColorTextureFormat(format("color", desc.color)?);
            descriptor.setOutputTextureFormat(format("output", desc.output)?);
            descriptor.setInputWidth(input.0 as usize);
            descriptor.setInputHeight(input.1 as usize);
            descriptor.setOutputWidth(output.0 as usize);
            descriptor.setOutputHeight(output.1 as usize);
            descriptor.setColorProcessingMode(MTLFXSpatialScalerColorProcessingMode::Perceptual);
            descriptor
        };
        let before = device.currentAllocatedSize();
        let stopwatch = Stopwatch::start();
        // SAFETY: a configured descriptor and a live device; MetalFX answers nil for what it can't make.
        let scaler = unsafe { descriptor.newSpatialScalerWithDevice(device) }
            .ok_or(MetalFxError::Creation { input, output })?;
        let creation = stopwatch.elapsed();
        let bytes = device.currentAllocatedSize().saturating_sub(before) as u64;
        // SAFETY: getters of the scaler just made.
        let needs = unsafe {
            [
                ("color", desc.color, scaler.colorTextureUsage()),
                ("output", desc.output, scaler.outputTextureUsage()),
            ]
        };
        for (texture, given, usage) in needs {
            check_usage(texture, given, usage.0 as u64)?;
        }
        Ok((Self { scaler, output_view: None }, ScalerCost { creation, bytes }))
    }

    pub(super) fn encode(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::Texture,
        output: &wgpu::Texture,
    ) -> Result<(), MetalFxError> {
        // One guard at a time, as the temporal scaler's (its `encode`); an sRGB texture through a plain view of
        // its bytes, which Metal makes of any texture without `PixelFormatView`, since only the sRGB-ness changes.
        // The texture, retained, and its plain view where it is sRGB.
        let raw = |name: &'static str, texture: &wgpu::Texture, kept: Option<&(RawTexture, RawTexture)>| {
            // SAFETY: the guard drops at the end of this closure, before the next is taken; the retained
            // texture is never destroyed by us, and the command buffer retains it for the GPU's use.
            let hal = unsafe { texture.as_hal::<Metal>() }.ok_or(MetalFxError::Unsupported)?;
            let raw = hal.raw_handle().retain();
            if !texture.format().is_srgb() {
                return Ok((raw, None));
            }
            if let Some((source, view)) = kept
                && std::ptr::eq(&**source, &*raw)
            {
                return Ok((raw, Some(view.clone())));
            }
            let plain = pixel_format(texture.format().remove_srgb_suffix())
                .ok_or(MetalFxError::Format { texture: name, format: texture.format() })?;
            let view =
                raw.newTextureViewWithPixelFormat(plain).ok_or(MetalFxError::Mismatch { texture: name })?;
            Ok((raw, Some(view)))
        };
        let (color_raw, color_view) = raw("color", color, None)?;
        let color = color_view.unwrap_or(color_raw);
        let (output_raw, output_view) = raw("output", output, self.output_view.as_ref())?;
        let output = match output_view {
            Some(view) => {
                self.output_view = Some((output_raw, view.clone()));
                view
            }
            None => output_raw,
        };
        let scaler = &self.scaler;
        // SAFETY: setters of the scaler with textures of the formats and sizes its descriptor gave (the caller
        // checked them), each retained for the call.
        unsafe {
            scaler.setColorTexture(Some(&color));
            scaler.setOutputTexture(Some(&output));
            scaler.setInputContentWidth(color.width());
            scaler.setInputContentHeight(color.height());
        }
        // SAFETY: as the temporal scaler's: the encoder is the scaler's own, nothing records through wgpu while the
        // closure runs, the command buffer isn't ended here, and nothing is destroyed. In a pool, as the temporal
        // scaler's.
        let encoded = unsafe {
            encoder.as_hal_mut::<Metal, _, _>(|hal| {
                let buffer = hal?.raw_command_buffer()?;
                autoreleasepool(|_| scaler.encodeToCommandBuffer(buffer));
                Some(())
            })
        };
        encoded.ok_or(MetalFxError::Unsupported)
    }
}

/// The Metal pixel format of a wgpu format MetalFX may take.
fn pixel_format(format: TextureFormat) -> Option<MTLPixelFormat> {
    Some(match format {
        TextureFormat::Rgba8Unorm => MTLPixelFormat::RGBA8Unorm,
        TextureFormat::Bgra8Unorm => MTLPixelFormat::BGRA8Unorm,
        TextureFormat::Rgb10a2Unorm => MTLPixelFormat::RGB10A2Unorm,
        TextureFormat::Rgba16Float => MTLPixelFormat::RGBA16Float,
        TextureFormat::Rg16Float => MTLPixelFormat::RG16Float,
        TextureFormat::R8Unorm => MTLPixelFormat::R8Unorm,
        TextureFormat::R16Float => MTLPixelFormat::R16Float,
        TextureFormat::Depth32Float => MTLPixelFormat::Depth32Float,
        TextureFormat::Depth32FloatStencil8 => MTLPixelFormat::Depth32Float_Stencil8,
        _ => return None,
    })
}
