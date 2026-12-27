//! Adapter selection and device creation.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use wgpu::{Adapter, Backend, Device, DeviceType, Queue, TextureFormat};

use crate::caps::{FormatSupport, GpuCaps, REQUIRED_DOWNLEVEL};
use crate::pipeline_cache::{KeyLock, PersistentPipelineCache, PipelineCacheDesc};
use crate::{GpuInstance, LOG_TARGET, RenderSurface, RhiError};

/// Device-level GPU options.
#[derive(Clone, Debug, Default)]
pub struct GpuContextDesc {
    /// Where to persist the pipeline cache. `None` disables persistence. Only Vulkan devices
    /// use it (wgpu 30).
    pub pipeline_cache: Option<PipelineCacheDesc>,
    /// Holds the device's 2D textures to this many texels a side, where its adapter offers more.
    /// wgpu validates against what a device asked for, so this tries a smaller device's limit on a
    /// larger one, as tests do. `None` takes what the adapter offers.
    pub max_texture_side: Option<u32>,
    /// Holds the first uncaptured error on a live device for [`GpuContext::first_error`], in every
    /// build, instead of stopping a development build. For a run with no one watching (a capture, a
    /// bench): it fails with the error's text once it asks, rather than hand on what it drew. Off,
    /// which is what an app in a window wants, an error is logged and a shipping build keeps running.
    pub hold_errors: bool,
    /// Reports no cube arrays ([`GpuCaps::cube_array_textures`]) where the adapter has them, so a test tries
    /// the read of devices without them (the iOS Simulator's) on any device.
    pub without_cube_arrays: bool,
    /// Reports no 32-bit depth with a stencil ([`GpuCaps::depth32float_stencil8`]) where the adapter has it, so
    /// a test tries a renderer that asks for the depth-equal main pass on a device without its tie bit, which
    /// keeps its own depth (M6 F5).
    pub without_depth_stencil: bool,
    /// Creates the device without `shader_f16` ([`GpuCaps::shader_f16`]) where the adapter has it, so a test tries
    /// what a device without 16-bit floats in shaders builds (M6 P7; a software rasterizer never takes them) on any
    /// device.
    pub without_shader_f16: bool,
}

/// The GPU device the engine renders with: adapter, device, queue and probed capabilities.
///
/// wgpu handles are internally reference-counted, so the accessors hand out references and
/// subsystems clone what they need to keep.
///
/// # Device loss
///
/// A device can be lost at any time (driver reset, GPU removed, `Device::destroy`). Once
/// [`Self::is_lost`] returns `true`, everything created from this context is dead and every
/// [`RenderSurface`] reports [`crate::SkipReason::DeviceLost`]. To recover, the app drops its
/// renderer, surfaces and this context, in that order, creates a new [`GpuInstance`] and
/// context, rebuilds its surfaces from fresh native handles and re-uploads every asset.
///
/// GPU work issued meanwhile does nothing. wgpu drops the loss's own errors, but objects created
/// after the loss are invalid, and it reports using them as validation errors. Those follow from
/// the loss, so the error handler logs the first of them as a warning and lets the rest go,
/// where on a live device every uncaptured error is logged and stops a development build, or is
/// held for [`Self::first_error`] with [`GpuContextDesc::hold_errors`]. Code
/// that builds a stack checks [`Self::is_lost`] when it is done, rather than hand on objects made
/// on a dead device.
#[derive(Debug)]
pub struct GpuContext {
    instance: GpuInstance,
    adapter: Adapter,
    device: Device,
    queue: Queue,
    caps: GpuCaps,
    pipeline_cache: Option<Arc<PersistentPipelineCache>>,
    lost: Arc<AtomicBool>,
    first_error: Arc<OnceLock<String>>,
    /// Uncaptured errors on the live device so far ([`Self::errors`]).
    errors: Arc<AtomicU32>,
}

impl GpuContext {
    /// Picks an adapter and creates the device. Blocks until done.
    ///
    /// Backends are tried in [`GpuInstance::backends`] order; within a backend, discrete GPUs
    /// before integrated, virtual and software ones. An adapter is skipped if it can't present
    /// to `compatible_surface`, lacks a required capability or limit, or fails device creation,
    /// which is how Windows falls back from Vulkan to DX12 (spec §2 note 2).
    pub fn new(
        instance: &GpuInstance,
        desc: &GpuContextDesc,
        compatible_surface: Option<&RenderSurface>,
    ) -> Result<Self, RhiError> {
        let surface = compatible_surface.map(RenderSurface::raw);
        for (i, &backend) in instance.backends().iter().enumerate() {
            let Some((adapter, device, queue, caps)) = open_device(instance, backend, desc, surface) else {
                let next = instance.backends().get(i + 1);
                tracing::warn!(target: LOG_TARGET, %backend, fallback = ?next, "no usable adapter on backend");
                continue;
            };
            caps.log();
            let lost = Arc::new(AtomicBool::new(false));
            let first_error = Arc::new(OnceLock::new());
            let held = desc.hold_errors.then(|| Arc::clone(&first_error));
            let errors = Arc::new(AtomicU32::new(0));
            let cache_key = Arc::new(KeyLock::default());
            install_error_handlers(
                &device,
                Arc::clone(&lost),
                held,
                Arc::clone(&errors),
                Arc::clone(&cache_key),
            );
            let pipeline_cache = match (&desc.pipeline_cache, caps.pipeline_cache) {
                (Some(cache), true) => {
                    PersistentPipelineCache::open(&device, &caps, cache, Arc::clone(&cache_key)).map(Arc::new)
                }
                _ => None,
            };
            // Lost before the cache took its key, so the handler had none to release.
            if lost.load(Ordering::Acquire) {
                cache_key.release();
            }
            return Ok(Self {
                instance: instance.clone(),
                adapter,
                device,
                queue,
                caps,
                pipeline_cache,
                lost,
                first_error,
                errors,
            });
        }
        Err(RhiError::NoUsableAdapter { tried: instance.backends().to_vec() })
    }

    /// The instance this context was created from. New surfaces (for example after an
    /// Android resume) must come from it.
    pub fn instance(&self) -> &GpuInstance {
        &self.instance
    }

    pub fn adapter(&self) -> &Adapter {
        &self.adapter
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    pub fn queue(&self) -> &Queue {
        &self.queue
    }

    pub fn caps(&self) -> &GpuCaps {
        &self.caps
    }

    /// What this device may do with `format`: render, blend, filter, and which sample counts.
    /// Use this, not the adapter's report, before creating attachments.
    pub fn format_support(&self, format: TextureFormat) -> FormatSupport {
        self.caps.format_support(format, self.adapter.get_texture_format_features(format))
    }

    /// `Some(label)` when object labels are on ([`crate::GpuDebug::object_labels`]), else
    /// `None`. Use it for objects created every frame: wgpu copies each label into a `String`
    /// even when it later discards it.
    pub fn label(&self, label: &'static str) -> Option<&'static str> {
        self.instance.debug().object_labels.then_some(label)
    }

    /// Whether the device has been lost. See the type docs for how to recover.
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// The flag behind [`Self::is_lost`], for what outlives a borrow of this context: a frame
    /// graph pass, say, that must not touch a device lost since the pass was added.
    pub fn lost_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.lost)
    }

    /// The text of the first uncaptured error on the live device, with
    /// [`GpuContextDesc::hold_errors`]; `None` without it, or until one comes. wgpu reports validation
    /// errors as the call that made them runs, so after a frame's submit its errors are here.
    pub fn first_error(&self) -> Option<&str> {
        self.first_error.get().map(String::as_str)
    }

    /// How many uncaptured errors the live device has reported, in every build: a pipeline the driver refused to
    /// link, or memory it couldn't give a texture or a buffer, which wgpu reports this way rather than as a lost
    /// device (M4 H9). A load counts them before and after, to know whether what it made can be trusted. Errors
    /// after a loss, which follow from it, aren't counted.
    pub fn errors(&self) -> u32 {
        self.errors.load(Ordering::Acquire)
    }

    /// The cache to pass as `cache` in pipeline descriptors, when persistence is enabled.
    pub fn pipeline_cache(&self) -> Option<&wgpu::PipelineCache> {
        self.pipeline_cache.as_deref().map(PersistentPipelineCache::cache)
    }

    /// Persists the pipeline cache. Call at shutdown and after load screens (spec §5.11).
    /// Does nothing when persistence is off or unsupported.
    pub fn save_pipeline_cache(&self) -> Result<(), RhiError> {
        self.pipeline_cache.as_deref().map_or(Ok(()), PersistentPipelineCache::save)
    }

    /// After confirming a presentation, schedule the returned job off the frame thread. Only a
    /// changed count of prewarmed pipelines needs a save. A queued job never keeps the device alive.
    pub fn save_warm_up(&self, prewarmed: u32) -> Option<impl FnOnce() + Send + use<>> {
        let cache = self.pipeline_cache.as_ref()?;
        if !cache.request_save(prewarmed) {
            return None;
        }
        let cache = Arc::downgrade(cache);
        let lost = self.lost_flag();
        Some(move || {
            if let Some(cache) = cache.upgrade()
                && !lost.load(Ordering::Acquire)
            {
                cache.save_warmed(prewarmed);
            }
        })
    }

    /// Marks the pipeline cache as good. Call after the first frame has been presented: until
    /// then a crash, possibly inside the driver while it reads the cache, makes the next boot
    /// discard the cache instead of trying it again. Cheap to call more than once.
    pub fn confirm_pipeline_cache(&self) {
        if let Some(cache) = &self.pipeline_cache {
            cache.confirm();
        }
    }
}

type OpenDevice = (Adapter, Device, Queue, GpuCaps);

fn open_device(
    instance: &GpuInstance,
    backend: Backend,
    context: &GpuContextDesc,
    surface: Option<&wgpu::Surface<'static>>,
) -> Option<OpenDevice> {
    let mut adapters = pollster::block_on(instance.raw().enumerate_adapters(backend.into()));
    adapters.sort_by_key(|adapter| performance_rank(adapter.get_info().device_type));
    for adapter in adapters {
        let mut caps = GpuCaps::probe(&adapter);
        if let Some(side) = context.max_texture_side {
            caps.limits.max_texture_dimension_2d = caps.limits.max_texture_dimension_2d.min(side);
        }
        caps.cube_array_textures &= !context.without_cube_arrays;
        caps.depth32float_stencil8 &= !context.without_depth_stencil;
        if context.without_shader_f16 || !takes_half_precision(caps.adapter.device_type) {
            caps.features.remove(wgpu::Features::SHADER_F16);
            caps.shader_f16 = false;
        }
        if let Some(reason) = rejection_reason(&adapter, &caps, surface) {
            tracing::info!(target: LOG_TARGET, adapter = %caps.adapter.name, %backend, reason, "skipping adapter");
            continue;
        }
        let desc = wgpu::DeviceDescriptor {
            label: Some("sapphire"),
            required_features: caps.features,
            required_limits: caps.limits.clone(),
            ..Default::default()
        };
        // wgpu creates pipelines of its own as it makes a device.
        let turn = caps.pipeline_turn();
        let device = pollster::block_on(adapter.request_device(&desc));
        drop(turn);
        match device {
            Ok((device, queue)) => return Some((adapter, device, queue, caps)),
            Err(err) => {
                tracing::warn!(target: LOG_TARGET, adapter = %caps.adapter.name, %backend, %err, "device creation failed");
            }
        }
    }
    None
}

/// Why an adapter can't be used, checked before `request_device` (which panics on
/// unsupported features or limits rather than returning an error).
fn rejection_reason(
    adapter: &Adapter,
    caps: &GpuCaps,
    surface: Option<&wgpu::Surface<'_>>,
) -> Option<String> {
    if surface.is_some_and(|surface| !adapter.is_surface_supported(surface)) {
        return Some("cannot present to the window surface".to_owned());
    }
    let missing = REQUIRED_DOWNLEVEL - adapter.get_downlevel_capabilities().flags;
    if !missing.is_empty() {
        return Some(format!("missing downlevel capabilities {missing:?}"));
    }
    let mut reason = None;
    caps.limits.check_limits_with_fail_fn(&caps.adapter_limits, true, |name, needed, available| {
        reason = Some(format!("limit {name}: engine needs {needed}, adapter has {available}"));
    });
    reason
}

/// Whether a device of this kind is given `shader_f16`, so the renderer may build programs in half (M6 P7). A
/// software rasterizer (lavapipe, WARP) isn't: it has no half-rate arithmetic for half precision to win, and
/// lavapipe's LLVM back end crashed building the edge upscale's half program (line 33's CI, 2026-12-07), so half
/// precision is a GPU's and CI's backends build every program in full.
fn takes_half_precision(device_type: DeviceType) -> bool {
    device_type != DeviceType::Cpu
}

/// High-performance preference: lower ranks are tried first.
fn performance_rank(device_type: DeviceType) -> u8 {
    match device_type {
        DeviceType::DiscreteGpu => 0,
        DeviceType::IntegratedGpu => 1,
        DeviceType::VirtualGpu => 2,
        DeviceType::Other => 3,
        // Software rasterizers (lavapipe, WARP) stay usable for CI golden images.
        DeviceType::Cpu => 4,
    }
}

/// `held`: where the first error on a live device goes, rather than stopping a development build. `errors` counts
/// every error on a live device.
fn install_error_handlers(
    device: &Device,
    lost: Arc<AtomicBool>,
    held: Option<Arc<OnceLock<String>>>,
    errors: Arc<AtomicU32>,
    cache_key: Arc<KeyLock>,
) {
    let is_lost = Arc::clone(&lost);
    let warned = AtomicBool::new(false);
    device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
        // After a loss, objects made since are invalid and using them is a validation error:
        // consequences of the loss, which was reported (QA-001). The first is a warning, the rest
        // debug lines, and none stops a development build.
        if is_lost.load(Ordering::Acquire) {
            if warned.swap(true, Ordering::Relaxed) {
                tracing::debug!(target: LOG_TARGET, %error, "GPU error after device loss");
            } else {
                tracing::warn!(target: LOG_TARGET, %error, "GPU error after device loss; later ones are logged at debug");
            }
            return;
        }
        errors.fetch_add(1, Ordering::AcqRel);
        tracing::error!(target: LOG_TARGET, %error, "uncaptured GPU error");
        // A run with no one watching fails by it when it asks. Otherwise development builds stop at
        // the first error, like wgpu's default handler; shipping builds log and keep running.
        if let Some(held) = &held {
            let _ = held.set(error.to_string());
        } else if cfg!(debug_assertions) {
            panic!("uncaptured GPU error: {error}");
        }
    }));
    device.set_device_lost_callback(move |reason, message| {
        lost.store(true, Ordering::Release);
        cache_key.release();
        match reason {
            wgpu::DeviceLostReason::Destroyed => {
                tracing::debug!(target: LOG_TARGET, message, "GPU device destroyed");
            }
            wgpu::DeviceLostReason::Unknown => {
                tracing::error!(target: LOG_TARGET, message, "GPU device lost");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_high_performance_adapters() {
        let mut types =
            [DeviceType::Cpu, DeviceType::IntegratedGpu, DeviceType::Other, DeviceType::DiscreteGpu];
        types.sort_by_key(|&t| performance_rank(t));
        assert_eq!(
            types,
            [DeviceType::DiscreteGpu, DeviceType::IntegratedGpu, DeviceType::Other, DeviceType::Cpu]
        );
    }

    #[test]
    fn only_a_gpu_takes_half_precision() {
        for device_type in
            [DeviceType::DiscreteGpu, DeviceType::IntegratedGpu, DeviceType::VirtualGpu, DeviceType::Other]
        {
            assert!(takes_half_precision(device_type), "{device_type:?}");
        }
        assert!(!takes_half_precision(DeviceType::Cpu), "a software rasterizer builds in full");
    }

    /// Needs a GPU. Run with `cargo test -p sapphire_rhi -- --ignored`.
    #[test]
    #[ignore = "needs a GPU"]
    fn creates_a_headless_device() {
        let instance = GpuInstance::new(&crate::GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        assert!(instance.backends().contains(&gpu.caps().backend()));
        assert!(gpu.device().limits().max_storage_buffers_per_shader_stage >= 4);
        let rgba = gpu.format_support(TextureFormat::Rgba8UnormSrgb);
        assert!(rgba.renderable && rgba.supports_samples(4));
    }

    /// An error the device reports and nobody's scope caught is counted, whoever holds it (M4 H9). Needs a GPU.
    #[test]
    #[ignore = "needs a GPU"]
    fn counts_uncaptured_errors() {
        let instance = GpuInstance::new(&crate::GpuInstanceDesc::default()).expect("instance");
        let desc = GpuContextDesc { hold_errors: true, ..GpuContextDesc::default() };
        let gpu = GpuContext::new(&instance, &desc, None).expect("device");
        assert_eq!(gpu.errors(), 0);
        // Mapped for reading and writing at once: a validation error.
        let _ = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::MAP_WRITE,
            mapped_at_creation: false,
        });
        assert_eq!(gpu.errors(), 1);
        assert!(gpu.first_error().is_some(), "and held, as before");
    }

    /// An app keeps the context it lost until another one works. Needs a GPU. Run with
    /// `cargo test -p sapphire_rhi -- --ignored`.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_lost_device_leaves_its_pipeline_cache_to_the_next() {
        let dir = std::env::temp_dir().join(format!("sapphire_rhi_lost_cache_{}", std::process::id()));
        let path = dir.join("cache.bin");
        let instance = GpuInstance::new(&crate::GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let first = Arc::new(KeyLock::default());
        install_error_handlers(gpu.device(), gpu.lost_flag(), None, Arc::default(), Arc::clone(&first));
        first.take(&path).expect("the first device's key");
        let next = KeyLock::default();
        assert!(next.take(&path).is_err(), "a live device keeps its key");
        gpu.device().destroy();
        let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
        assert!(gpu.is_lost());
        next.take(&path).expect("the lost device's key");
        drop((first, next));
        std::fs::remove_dir_all(&dir).expect("clean up");
    }

    /// Needs a GPU. Run with `cargo test -p sapphire_rhi -- --ignored`.
    #[test]
    #[ignore = "needs a GPU"]
    fn reports_device_loss() {
        let instance = GpuInstance::new(&crate::GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        assert!(!gpu.is_lost());
        gpu.device().destroy();
        // wgpu reports a destroyed device once its queue drains, during a poll.
        let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
        assert!(gpu.is_lost());
    }

    /// A buffer made on a lost device is invalid, and wgpu reports writing to it as a validation
    /// error: what the Android emulator's renderer creation hit after its device was lost
    /// (QA-001). It must not stop a debug build, since the loss was reported already. Needs a
    /// GPU. Run with `cargo test -p sapphire_rhi -- --ignored`.
    #[test]
    #[ignore = "needs a GPU"]
    fn errors_after_device_loss_are_not_fatal() {
        let instance = GpuInstance::new(&crate::GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        gpu.device().destroy();
        let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
        assert!(gpu.is_lost());
        for _ in 0..3 {
            let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
                label: Some("made after the loss"),
                size: 16,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.queue().write_buffer(&buffer, 0, &[0; 16]);
            let mut encoder = gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            encoder.clear_buffer(&buffer, 0, None);
            gpu.queue().submit([encoder.finish()]);
        }
        assert!(gpu.is_lost());
    }

    /// The same error on a live device is a bug, and stops a debug build at once. Needs a GPU.
    /// Run with `cargo test -p sapphire_rhi -- --ignored`.
    #[test]
    #[ignore = "needs a GPU"]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "uncaptured GPU error")]
    fn errors_on_a_live_device_stop_debug_builds() {
        let instance = GpuInstance::new(&crate::GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("too small"),
            size: 4,
            usage: wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Past the buffer's end.
        gpu.queue().write_buffer(&buffer, 0, &[0; 8]);
    }

    /// Held, the same error stops no build and waits for whoever asks, the first of them whole. Needs
    /// a GPU. Run with `cargo test -p sapphire_rhi -- --ignored`.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_held_error_waits_for_whoever_asks() {
        let instance = GpuInstance::new(&crate::GpuInstanceDesc::default()).expect("instance");
        let desc = GpuContextDesc { hold_errors: true, ..GpuContextDesc::default() };
        let gpu = GpuContext::new(&instance, &desc, None).expect("device");
        assert_eq!(gpu.first_error(), None);
        let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("too small"),
            size: 4,
            usage: wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue().write_buffer(&buffer, 0, &[0; 8]);
        let first = gpu.first_error().expect("held").to_owned();
        gpu.queue().write_buffer(&buffer, 4, &[0; 16]);
        assert_eq!(gpu.first_error(), Some(first.as_str()), "the first stays");
    }
}
