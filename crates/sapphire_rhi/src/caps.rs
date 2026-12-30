//! Capability probing (spec §5.11): what the device can do, filled from the adapter, never
//! from the OS. The renderer selects passes by these plus the tier table.

use wgpu::{
    AdapterInfo, Backend, DownlevelFlags, Features, Limits, TextureFormat, TextureFormatFeatureFlags,
    TextureFormatFeatures, TextureUsages,
};

use crate::LOG_TARGET;
use crate::metal_fx::{self, MetalFxSupport};

/// Downlevel capabilities every Sapphire renderer path relies on: storage buffers in vertex
/// and fragment shaders. Vulkan, Metal and DX12 always have them, including the iOS
/// Simulator; an adapter without them is rejected instead of failing mid-frame.
///
/// `BASE_VERTEX` is optional ([`GpuCaps::base_vertex_first_instance`]). The CPU-driven renderer's
/// mesh draws keep both `base_vertex` and `first_instance` at zero where it's missing (the iOS
/// Simulator) or draws meshes wrong ([`BASE_VERTEX_MISDRAWN`]).
pub(crate) const REQUIRED_DOWNLEVEL: DownlevelFlags =
    DownlevelFlags::VERTEX_STORAGE.union(DownlevelFlags::FRAGMENT_STORAGE);

/// The bindless group is only useful together, so it is enabled all-or-nothing.
fn binding_array_features() -> Features {
    Features::TEXTURE_BINDING_ARRAY
        | Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
        | Features::PARTIALLY_BOUND_BINDING_ARRAY
}

/// Optional features enabled whenever the adapter has them.
fn optional_features() -> Features {
    // Lets the device use everything the adapter reports per format (2× / 8× MSAA, more
    // renderable and filterable formats) instead of only the WebGPU-guaranteed subset.
    Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
        // HDR scene color without an alpha channel (M1 post-processing).
        | Features::RG11B10UFLOAT_RENDERABLE
        | Features::TEXTURE_COMPRESSION_BC
        | Features::TEXTURE_COMPRESSION_ASTC
        // R16 / RG16 unorm: the desktop cook's 16-bit SDF face maps (M1 A2).
        | Features::TEXTURE_FORMAT_16BIT_NORM
        | Features::TIMESTAMP_QUERY
        | Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
        | Features::TIMESTAMP_QUERY_INSIDE_PASSES
        | Features::INDIRECT_FIRST_INSTANCE
        | Features::MULTI_DRAW_INDIRECT_COUNT
        | Features::SHADER_F16
        | Features::PIPELINE_CACHE
        // 32-bit float depth with a stencil: the renderer's debug views' replays (M1 F5) keep the
        // main pass's depth precision, and the depth-equal main pass's tie bit (M6 F5) needs it, the
        // scene's depth taking the format on a renderer that may test `Equal`.
        | Features::DEPTH32FLOAT_STENCIL8
}

/// What the device can do. Every flag describes the *created device*, so a `true` here means
/// the feature is enabled and usable, not merely present on the adapter.
#[derive(Clone, Debug)]
pub struct GpuCaps {
    pub adapter: AdapterInfo,
    /// Every feature the device was created with.
    pub features: Features,
    /// The adapter's downlevel capabilities.
    pub downlevel: DownlevelFlags,
    /// BC1–7 textures: the `desktop` cook (spec §2).
    pub texture_compression_bc: bool,
    /// ASTC LDR textures: the `mobile` cook.
    pub texture_compression_astc: bool,
    pub timestamp_query: bool,
    /// Timestamps inside render and compute passes. Tile-based GPUs, Apple's included, usually
    /// lack this and can only time whole passes.
    pub timestamp_query_inside_passes: bool,
    /// Non-zero `base_vertex` and `first_instance` in direct indexed draws. The CPU-driven
    /// renderer uses them to select static meshes and draw records where available, and
    /// falls back to buffer offsets on the iOS Simulator and on [`BASE_VERTEX_MISDRAWN`]'s adapters.
    pub base_vertex_first_instance: bool,
    /// Indirect draws whose `first_instance` selects the draw record: the GPU-driven
    /// multi-draw-indirect path (later, desktop first). Implies
    /// [`Self::base_vertex_first_instance`].
    pub multi_draw_indirect: bool,
    /// `multi_draw_*_indirect_count`; also means multi-draw indirect is native, not emulated.
    pub multi_draw_indirect_count: bool,
    /// Non-uniformly indexed, partially bound texture arrays (bindless materials).
    pub binding_arrays: bool,
    /// 16-bit floats in shaders (`SHADER_F16`), so the renderer may build programs in half (M6 P7). A software
    /// rasterizer (lavapipe, WARP) reports none, whatever its adapter has: half precision is a GPU's.
    pub shader_f16: bool,
    /// [`wgpu::PipelineCache`] is supported (Vulkan only in wgpu 30).
    pub pipeline_cache: bool,
    /// `Depth32FloatStencil8` is supported: the renderer's debug views' replays use it, and the depth-equal
    /// main pass's tie bit needs it (M6 F5: without it a renderer keeps its own depth).
    pub depth32float_stencil8: bool,
    /// The frame graph submits each pass alone and waits for it before the next (`sapphire_render`'s
    /// `GraphExecutor::set_serial`), on an adapter whose driver is known not to keep a frame's passes in the order
    /// Metal's hazard tracking promises ([`PASSES_UNORDERED`], M6 line 76).
    pub waits_between_passes: bool,
    /// Pipelines are created one at a time, whichever threads ask ([`GpuCaps::pipeline_turn`]), on an
    /// adapter whose driver makes broken ones when several threads create them at once ([`PIPELINES_RACED`]).
    pub one_pipeline_at_a_time: bool,
    /// Cube array textures (`TextureViewDimension::CubeArray`, WGSL `texture_cube_array`): the
    /// reflection probes' runtime array (M5 L0). Every desktop backend has them, and so does
    /// Vulkan with `imageCubeArray`; Metal needs iOS GPU family 4, which the iOS Simulator
    /// doesn't report. Without them wgpu 30 refuses any shader module that declares a
    /// `texture_cube_array`, used or not (naga's `CUBE_ARRAY_TEXTURES` capability), though not a
    /// cube array view: a program that declares one is assembled only where this is set.
    pub cube_array_textures: bool,
    /// Which of MetalFX's scalers the device runs (M6 W17a), from the adapter's own `MTLDevice`: none off
    /// Apple's devices, on Vulkan on a Mac and on the iOS Simulator.
    pub metal_fx: MetalFxSupport,
    /// Limits the device was created with: a fixed floor rather than everything the adapter
    /// offers, so code that quietly depends on a desktop-only limit fails on the developer's
    /// machine instead of on a phone. The floor is wgpu's `downlevel_defaults` (the Vulkan 1.1
    /// core minimums) with compute workgroups lowered to Vulkan's minimum; texture sizes and
    /// buffer offset alignments come from the adapter, and binding-array sizes too where the
    /// bindless features are on.
    pub limits: Limits,
    /// Everything the adapter could offer. Higher tiers may request more in later milestones.
    pub adapter_limits: Limits,
}

impl GpuCaps {
    /// The backend the device runs on.
    pub fn backend(&self) -> Backend {
        self.adapter.backend
    }

    pub(crate) fn probe(adapter: &wgpu::Adapter) -> Self {
        Self {
            metal_fx: metal_fx::support(adapter),
            ..Self::from_parts(
                adapter.get_info(),
                adapter.features(),
                adapter.get_downlevel_capabilities().flags,
                adapter.limits(),
            )
        }
    }

    fn from_parts(
        adapter: AdapterInfo,
        adapter_features: Features,
        downlevel: DownlevelFlags,
        adapter_limits: Limits,
    ) -> Self {
        let mut features = adapter_features & optional_features();
        // Opaque Metal draws use fragment barycentrics to keep derivatives triangle-local.
        if adapter.backend == Backend::Metal {
            features |= adapter_features & Features::SHADER_BARYCENTRICS;
        }
        if adapter_features.contains(binding_array_features()) {
            features |= binding_array_features();
        }
        let limits = required_limits(&adapter_limits, features);
        let base_vertex = downlevel.contains(DownlevelFlags::BASE_VERTEX) && !misdraws_base_vertex(&adapter);
        Self {
            texture_compression_bc: features.contains(Features::TEXTURE_COMPRESSION_BC),
            texture_compression_astc: features.contains(Features::TEXTURE_COMPRESSION_ASTC),
            timestamp_query: features.contains(Features::TIMESTAMP_QUERY),
            timestamp_query_inside_passes: features.contains(
                Features::TIMESTAMP_QUERY
                    | Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
                    | Features::TIMESTAMP_QUERY_INSIDE_PASSES,
            ),
            base_vertex_first_instance: base_vertex,
            multi_draw_indirect: base_vertex
                && downlevel.contains(DownlevelFlags::INDIRECT_EXECUTION)
                && features.contains(Features::INDIRECT_FIRST_INSTANCE),
            multi_draw_indirect_count: features.contains(Features::MULTI_DRAW_INDIRECT_COUNT),
            binding_arrays: features.contains(binding_array_features())
                && limits.max_binding_array_elements_per_shader_stage > 0,
            shader_f16: features.contains(Features::SHADER_F16),
            pipeline_cache: features.contains(Features::PIPELINE_CACHE),
            depth32float_stencil8: features.contains(Features::DEPTH32FLOAT_STENCIL8),
            waits_between_passes: passes_unordered(&adapter),
            one_pipeline_at_a_time: races_pipelines(&adapter),
            cube_array_textures: downlevel.contains(DownlevelFlags::CUBE_ARRAY_TEXTURES),
            metal_fx: MetalFxSupport::default(),
            features,
            downlevel,
            limits,
            adapter_limits,
            adapter,
        }
    }

    /// What the device may do with `format`, given the adapter's report for it
    /// (`Adapter::get_texture_format_features`). [`crate::GpuContext::format_support`] does
    /// the lookup.
    ///
    /// This mirrors device validation rather than repeating the adapter's report: without
    /// `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`, a WebGPU-compliant device only allows the
    /// guaranteed subset, so for example 2× MSAA would pass the adapter check and then fail
    /// texture creation.
    pub fn format_support(&self, format: TextureFormat, adapter: TextureFormatFeatures) -> FormatSupport {
        if !self.features.contains(format.required_features()) {
            return FormatSupport::default();
        }
        let device_uses_adapter = self.features.contains(Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
            || !self.downlevel.contains(DownlevelFlags::WEBGPU_TEXTURE_FORMAT_SUPPORT);
        let mut support = FormatSupport::new(if device_uses_adapter {
            adapter
        } else {
            format.guaranteed_format_features(self.features)
        });
        // wgpu-core can only render to color formats it knows the per-sample size of. Apple
        // GPUs report Rgb9e5Ufloat as renderable, and wgpu 30 panics in pipeline creation
        // instead of failing validation, so such formats are never called renderable here.
        if !format.is_depth_stencil_format() && format.target_pixel_byte_cost().is_none() {
            support.renderable = false;
        }
        support
    }

    pub(crate) fn log(&self) {
        let info = &self.adapter;
        tracing::info!(
            target: LOG_TARGET,
            adapter = %info.name,
            backend = %info.backend,
            device_type = ?info.device_type,
            driver = %info.driver,
            driver_info = %info.driver_info,
            bc = self.texture_compression_bc,
            astc = self.texture_compression_astc,
            timestamps = self.timestamp_query,
            timestamps_in_passes = self.timestamp_query_inside_passes,
            base_vertex_first_instance = self.base_vertex_first_instance,
            mdi = self.multi_draw_indirect,
            mdi_count = self.multi_draw_indirect_count,
            binding_arrays = self.binding_arrays,
            shader_f16 = self.shader_f16,
            pipeline_cache = self.pipeline_cache,
            depth32float_stencil8 = self.depth32float_stencil8,
            waits_between_passes = self.waits_between_passes,
            one_pipeline_at_a_time = self.one_pipeline_at_a_time,
            cube_arrays = self.cube_array_textures,
            metal_fx_temporal = self.metal_fx.temporal,
            metal_fx_spatial = self.metal_fx.spatial,
            transient_saves_memory = ?info.transient_saves_memory,
            max_texture_2d = self.limits.max_texture_dimension_2d,
            adapter_max_storage_binding = self.adapter_limits.max_storage_buffer_binding_size,
            adapter_max_storage_buffers_per_stage = self.adapter_limits.max_storage_buffers_per_shader_stage,
            adapter_max_compute_invocations = self.adapter_limits.max_compute_invocations_per_workgroup,
            "GPU capabilities"
        );
    }
}

/// Adapters whose drivers don't keep a frame's passes in order, by backend and name ([`GpuCaps::waits_between_passes`]).
///
/// - **CI's macOS runners' "Apple Paravirtual device"** (M6 line 76), a virtual GPU; macOS virtual machines report
///   the same name and would only draw serially. Since the depth-equal main pass (M6 F5c) its Desktop-Low look-dev
///   capture, waited for after every frame, differed run to run from its fourth frame on and the nightly's
///   comparisons with it, while an M5 Max drew every frame of eight runs alike. Every texture a pass uses there is hazard-tracked (the renderer binds no texture arrays), so Metal
///   orders the passes, and submitted pass by pass and waited for, the runs agreed. The likely cause, unproven: the
///   depth-equal pass's depth is a depth-stencil texture, which the passes after it sample through a depth-only
///   view, on Metal a texture object of its own, and this driver orders that view's reads apart from the stores
///   into the texture (wgpu #5016 records its depth32-stencil8 clears failing too).
pub const PASSES_UNORDERED: &[(Backend, &str)] = &[(Backend::Metal, "Apple Paravirtual device")];

/// Whether `adapter` is one of [`PASSES_UNORDERED`].
fn passes_unordered(adapter: &AdapterInfo) -> bool {
    PASSES_UNORDERED.iter().any(|&(backend, name)| adapter.backend == backend && adapter.name == name)
}

/// Adapters whose drivers make broken pipelines when several threads create them at once, by backend and the start of
/// the name ([`GpuCaps::one_pipeline_at_a_time`]).
///
/// - **Qualcomm's Adreno 6xx**, whose driver a Galaxy S10e's Adreno 640 showed it on (Android 12, driver of October
///   2021). Of 240 renderers made there with a warm pipeline cache, their pipelines created on the job system's
///   threads, 27 drew wrong for as long as they lived (a character, an outline or a whole pass missing), and four
///   of those hung the GPU, which can lose the device. Of 328 made with one creation at a time, 144 on one thread
///   and 184 on all of them behind a lock, every one drew right. The cache's own bytes were sound: the pipelines it
///   gave back behind the lock had been compiled at once. The rest of the 6xx generation is
///   taken to have the same fault, to be safe: no other phone was tried.
pub const PIPELINES_RACED: &[(Backend, &str)] = &[(Backend::Vulkan, "Adreno (TM) 6")];

/// Whether `adapter` is one of [`PIPELINES_RACED`].
fn races_pipelines(adapter: &AdapterInfo) -> bool {
    PIPELINES_RACED
        .iter()
        .any(|&(backend, name)| adapter.backend == backend && adapter.name.starts_with(name))
}

/// Adapters that report base vertices and draw static meshes wrong by them, by backend and name
/// ([`GpuCaps::base_vertex_first_instance`]).
///
/// - **"Apple Paravirtual device"**, the GPU of a macOS virtual machine, CI's macOS runners among them. When static
///   meshes began to be selected by base vertex, 370 of the 742 golden scenes failed there, those with buildings
///   worst, and all passed on an M5. Seven were drawn there again: six failed as before, and with buffer offsets all
///   seven passed. It keeps only the low 16 bits of a base vertex: measured there with 32-bit indices, every base up
///   to 65,535 was right, and every one above came out as itself modulo 65,536, whatever the stride, the first
///   instance or the draws before. Effect meshes still pass their small base vertices (below 2,000, with 16-bit
///   indices), which it drew right all along.
pub const BASE_VERTEX_MISDRAWN: &[(Backend, &str)] = &[(Backend::Metal, "Apple Paravirtual device")];

/// Whether `adapter` is one of [`BASE_VERTEX_MISDRAWN`].
fn misdraws_base_vertex(adapter: &AdapterInfo) -> bool {
    BASE_VERTEX_MISDRAWN.iter().any(|&(backend, name)| adapter.backend == backend && adapter.name == name)
}

/// What the device may do with one texture format. See [`GpuCaps::format_support`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FormatSupport {
    /// Usable as a render attachment.
    pub renderable: bool,
    /// Supports blending as a color attachment.
    pub blendable: bool,
    /// Supports linear filtering when sampled.
    pub filterable: bool,
    /// Multisampled textures of this format can be resolved.
    pub multisample_resolve: bool,
    /// Bit `n` set: `2^n` samples are supported.
    sample_counts: u8,
}

impl FormatSupport {
    fn new(features: TextureFormatFeatures) -> Self {
        let flags = features.flags;
        let mut sample_counts = 1;
        for (bit, flag) in [
            (1, TextureFormatFeatureFlags::MULTISAMPLE_X2),
            (2, TextureFormatFeatureFlags::MULTISAMPLE_X4),
            (3, TextureFormatFeatureFlags::MULTISAMPLE_X8),
            (4, TextureFormatFeatureFlags::MULTISAMPLE_X16),
        ] {
            if flags.contains(flag) {
                sample_counts |= 1 << bit;
            }
        }
        Self {
            renderable: features.allowed_usages.contains(TextureUsages::RENDER_ATTACHMENT),
            blendable: flags.contains(TextureFormatFeatureFlags::BLENDABLE),
            filterable: flags.contains(TextureFormatFeatureFlags::FILTERABLE),
            multisample_resolve: flags.contains(TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE),
            sample_counts,
        }
    }

    /// Whether render attachments with `count` samples can be created (1 always can, for a
    /// renderable format).
    pub fn supports_samples(&self, count: u32) -> bool {
        count.is_power_of_two() && count <= 16 && self.sample_counts & (1 << count.trailing_zeros()) != 0
    }
}

/// The limits every Sapphire device is created with, but for the three groups that come from its adapter.
///
/// The engine requests a fixed floor rather than everything the adapter offers, for two
/// reasons: device creation can't fail on a Vulkan 1.1 phone because a desktop-sized limit was
/// asked for, and wgpu validates against the *requested* limits, so code that quietly depends
/// on a desktop-only limit fails on the developer's machine instead of on a phone.
///
/// The floor is wgpu's `downlevel_defaults` (every value at or below the Vulkan 1.1 core
/// minimum: 4 bind groups, 4 storage buffers per stage, 16 KiB uniform bindings, 128 MiB
/// storage bindings, 4 color attachments) with compute workgroups lowered to the Vulkan
/// minimum of 128 invocations and 128×128×64. `sapphire_render`'s tests hold its shaders to these too.
pub const FLOOR_LIMITS: Limits = Limits {
    max_compute_invocations_per_workgroup: 128,
    max_compute_workgroup_size_x: 128,
    max_compute_workgroup_size_y: 128,
    max_compute_workgroup_size_z: 64,
    ..Limits::downlevel_defaults()
};

/// The limits of a device on `adapter` with `features`: [`FLOOR_LIMITS`], with three groups from the adapter:
/// - texture resolution, so swapchains on 5K/6K desktop displays work (asset textures are
///   capped by the content budgets in spec §3.4, not by this limit);
/// - buffer offset alignments, where the adapter's value is always at least as permissive;
/// - binding-array sizes, when the bindless features were enabled.
pub(crate) fn required_limits(adapter: &Limits, features: Features) -> Limits {
    let mut limits = FLOOR_LIMITS.using_resolution(adapter.clone()).using_alignment(adapter.clone());
    if features.contains(binding_array_features()) {
        limits.max_binding_array_elements_per_shader_stage =
            adapter.max_binding_array_elements_per_shader_stage;
        limits.max_binding_array_sampler_elements_per_shader_stage =
            adapter.max_binding_array_sampler_elements_per_shader_stage;
    }
    limits
}

#[cfg(test)]
mod gpu_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// What wgpu-hal reports for a device at exactly the Vulkan 1.1 core minimums.
    fn vulkan_1_1_minimum() -> Limits {
        Limits {
            max_texture_dimension_1d: 4096,
            max_texture_dimension_2d: 4096,
            max_texture_dimension_3d: 256,
            max_texture_array_layers: 256,
            max_bind_groups: 4,
            max_bind_groups_plus_vertex_buffers: u32::MAX,
            max_bindings_per_bind_group: 1024,
            max_dynamic_uniform_buffers_per_pipeline_layout: 8,
            max_dynamic_storage_buffers_per_pipeline_layout: 4,
            max_sampled_textures_per_shader_stage: 16,
            max_samplers_per_shader_stage: 16,
            max_storage_buffers_per_shader_stage: 4,
            max_storage_textures_per_shader_stage: 4,
            max_uniform_buffers_per_shader_stage: 12,
            max_uniform_buffer_binding_size: 16 << 10,
            max_storage_buffer_binding_size: 128 << 20,
            max_vertex_buffers: 16,
            max_buffer_size: 1 << 30,
            max_vertex_attributes: 16,
            max_vertex_buffer_array_stride: 2048,
            max_inter_stage_shader_variables: 64 / 4 - 1,
            min_uniform_buffer_offset_alignment: 256,
            min_storage_buffer_offset_alignment: 256,
            max_color_attachments: 4,
            max_color_attachment_bytes_per_sample: 4 * TextureFormat::MAX_TARGET_PIXEL_BYTE_COST,
            max_compute_workgroup_storage_size: 16 << 10,
            max_compute_invocations_per_workgroup: 128,
            max_compute_workgroup_size_x: 128,
            max_compute_workgroup_size_y: 128,
            max_compute_workgroup_size_z: 64,
            max_compute_workgroups_per_dimension: 65535,
            max_immediate_size: 128,
            max_non_sampler_bindings: u32::MAX,
            max_buffers_and_acceleration_structures_per_shader_stage: u32::MAX,
            ..Limits::defaults()
        }
    }

    #[test]
    fn floor_fits_a_minimum_vulkan_1_1_phone() {
        let adapter = vulkan_1_1_minimum();
        let required = required_limits(&adapter, Features::empty());
        let mut failures = Vec::new();
        required.check_limits_with_fail_fn(&adapter, false, |name, want, have| {
            failures.push(format!("{name}: want {want}, adapter has {have}"));
        });
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn floor_takes_resolution_from_the_adapter() {
        let desktop = Limits { max_texture_dimension_2d: 16384, ..Limits::defaults() };
        assert_eq!(required_limits(&desktop, Features::empty()).max_texture_dimension_2d, 16384);
    }

    #[test]
    fn caps_report_only_enabled_features() {
        let adapter_features = Features::TEXTURE_COMPRESSION_ASTC
            | Features::TIMESTAMP_QUERY
            | Features::TEXTURE_BINDING_ARRAY
            | Features::POLYGON_MODE_LINE;
        let caps = GpuCaps::from_parts(
            AdapterInfo::new(wgpu::DeviceType::IntegratedGpu, Backend::Vulkan),
            adapter_features,
            DownlevelFlags::all(),
            vulkan_1_1_minimum(),
        );
        assert!(caps.texture_compression_astc && caps.timestamp_query);
        assert!(!caps.texture_compression_bc && !caps.timestamp_query_inside_passes);
        // An incomplete bindless group is not enabled at all.
        assert!(!caps.binding_arrays && !caps.features.contains(Features::TEXTURE_BINDING_ARRAY));
        // Features the engine doesn't use stay off.
        assert!(!caps.features.contains(Features::POLYGON_MODE_LINE));
        assert!(!caps.multi_draw_indirect);
        assert!(!caps.waits_between_passes, "a GPU's driver keeps its passes in order");
    }

    /// Only the adapters [`PIPELINES_RACED`] names create their pipelines one at a time: a phone of another make, or
    /// a desktop, keeps its load's builds at once.
    #[test]
    fn only_adreno_6xx_creates_its_pipelines_one_at_a_time() {
        let named = |name: &str, backend| {
            let mut adapter = AdapterInfo::new(wgpu::DeviceType::IntegratedGpu, backend);
            adapter.name = name.to_owned();
            GpuCaps::from_parts(adapter, Features::empty(), DownlevelFlags::all(), vulkan_1_1_minimum())
                .one_pipeline_at_a_time
        };
        for name in ["Adreno (TM) 640", "Adreno (TM) 618", "Adreno (TM) 660"] {
            assert!(named(name, Backend::Vulkan), "{name}");
        }
        for (name, backend) in [
            ("Adreno (TM) 740", Backend::Vulkan),
            ("Mali-G78", Backend::Vulkan),
            ("Apple M5", Backend::Metal),
            ("NVIDIA GeForce RTX 4060", Backend::Vulkan),
            ("Adreno (TM) 640", Backend::Dx12),
        ] {
            assert!(!named(name, backend), "{name} on {backend:?}");
        }
    }

    /// Only the adapters [`PASSES_UNORDERED`] names wait between passes: CI's paravirtual Metal device, by its
    /// name and backend, and no real GPU.
    #[test]
    fn only_the_paravirtual_metal_device_waits_between_passes() {
        let named = |name: &str, device_type, backend| {
            let mut adapter = AdapterInfo::new(device_type, backend);
            adapter.name = name.to_owned();
            GpuCaps::from_parts(adapter, Features::empty(), DownlevelFlags::all(), vulkan_1_1_minimum())
                .waits_between_passes
        };
        assert!(named("Apple Paravirtual device", wgpu::DeviceType::IntegratedGpu, Backend::Metal));
        for (name, device_type, backend) in [
            ("Apple M5 Max", wgpu::DeviceType::IntegratedGpu, Backend::Metal),
            ("Apple M5", wgpu::DeviceType::IntegratedGpu, Backend::Metal),
            ("Apple Paravirtual device", wgpu::DeviceType::IntegratedGpu, Backend::Vulkan),
            ("llvmpipe (LLVM 15.0.7, 256 bits)", wgpu::DeviceType::Cpu, Backend::Vulkan),
            ("Microsoft Basic Render Driver", wgpu::DeviceType::Cpu, Backend::Dx12),
        ] {
            assert!(!named(name, device_type, backend), "{name} on {backend:?}");
        }
    }

    #[test]
    fn only_the_paravirtual_metal_device_goes_without_the_base_vertices_it_reports() {
        let caps = |name: &str, backend| {
            let mut adapter = AdapterInfo::new(wgpu::DeviceType::IntegratedGpu, backend);
            adapter.name = name.to_owned();
            let features = Features::INDIRECT_FIRST_INSTANCE;
            GpuCaps::from_parts(adapter, features, DownlevelFlags::all(), vulkan_1_1_minimum())
        };
        let paravirtual = caps("Apple Paravirtual device", Backend::Metal);
        assert!(!paravirtual.base_vertex_first_instance);
        assert!(!paravirtual.multi_draw_indirect, "it implies base vertices");
        for (name, backend) in [
            ("Apple M5", Backend::Metal),
            ("Apple Paravirtual device", Backend::Vulkan),
            ("Microsoft Basic Render Driver", Backend::Dx12),
        ] {
            let caps = caps(name, backend);
            assert!(caps.base_vertex_first_instance && caps.multi_draw_indirect, "{name} on {backend:?}");
        }
    }

    #[test]
    fn fragment_barycentrics_are_optional_and_metal_only() {
        let enabled = |backend, features| {
            GpuCaps::from_parts(
                AdapterInfo::new(wgpu::DeviceType::IntegratedGpu, backend),
                features,
                DownlevelFlags::all(),
                Limits::defaults(),
            )
            .features
            .contains(Features::SHADER_BARYCENTRICS)
        };
        assert!(enabled(Backend::Metal, Features::SHADER_BARYCENTRICS));
        assert!(!enabled(Backend::Metal, Features::empty()));
        assert!(!enabled(Backend::Vulkan, Features::SHADER_BARYCENTRICS));
    }

    /// What wgpu-hal 30's Metal backend reports for the iOS Simulator, whose device only has
    /// the Apple2 family (legacy feature-set queries all fail), using the pessimistic branch
    /// wherever the value depends on the host GPU.
    fn ios_simulator() -> (DownlevelFlags, Limits) {
        let downlevel = DownlevelFlags::all()
            - DownlevelFlags::BASE_VERTEX
            - DownlevelFlags::INDIRECT_EXECUTION
            - DownlevelFlags::CUBE_ARRAY_TEXTURES
            - DownlevelFlags::COMPARISON_SAMPLERS;
        let buffers = 29; // Metal's 31 buffer slots minus 2 wgpu reserves.
        let limits = Limits {
            max_texture_dimension_1d: 8192,
            max_texture_dimension_2d: 8192,
            max_texture_dimension_3d: 2048,
            max_texture_array_layers: 2048,
            max_bind_groups: u32::MAX,
            max_bind_groups_plus_vertex_buffers: u32::MAX,
            max_bindings_per_bind_group: u32::MAX,
            max_dynamic_uniform_buffers_per_pipeline_layout: buffers,
            max_dynamic_storage_buffers_per_pipeline_layout: buffers,
            max_samplers_per_shader_stage: 16,
            max_sampled_textures_per_shader_stage: 23,
            max_storage_textures_per_shader_stage: 8,
            max_storage_buffers_per_shader_stage: buffers,
            max_uniform_buffers_per_shader_stage: buffers,
            max_vertex_buffers: buffers,
            max_buffer_size: 256 << 20,
            max_uniform_buffer_binding_size: 256 << 20,
            max_storage_buffer_binding_size: 256 << 20,
            min_uniform_buffer_offset_alignment: 32,
            min_storage_buffer_offset_alignment: 32,
            max_vertex_attributes: 31,
            max_vertex_buffer_array_stride: 2048,
            max_inter_stage_shader_variables: 15,
            max_color_attachments: 4,
            max_color_attachment_bytes_per_sample: 32,
            max_compute_workgroup_storage_size: 16 << 10,
            max_compute_invocations_per_workgroup: 512,
            max_compute_workgroup_size_x: 512,
            max_compute_workgroup_size_y: 512,
            max_compute_workgroup_size_z: 512,
            max_compute_workgroups_per_dimension: 0xFFFF,
            max_immediate_size: 0x1000,
            max_non_sampler_bindings: u32::MAX,
            max_buffers_and_acceleration_structures_per_shader_stage: buffers,
            ..Limits::defaults()
        };
        (downlevel, limits)
    }

    #[test]
    fn ios_simulator_is_usable_without_base_vertex() {
        let (downlevel, adapter_limits) = ios_simulator();
        assert!(downlevel.contains(REQUIRED_DOWNLEVEL));
        let caps = GpuCaps::from_parts(
            AdapterInfo::new(wgpu::DeviceType::IntegratedGpu, Backend::Metal),
            Features::TEXTURE_COMPRESSION_ASTC,
            downlevel,
            adapter_limits.clone(),
        );
        assert!(caps.limits.check_limits(&adapter_limits));
        assert!(!caps.base_vertex_first_instance && !caps.multi_draw_indirect);
        // So reflection probes take their fallback there (M5 L0).
        assert!(!caps.cube_array_textures);
    }

    #[test]
    fn cube_arrays_follow_the_downlevel_flag() {
        let caps = |downlevel| {
            GpuCaps::from_parts(
                AdapterInfo::new(wgpu::DeviceType::IntegratedGpu, Backend::Vulkan),
                Features::empty(),
                downlevel,
                vulkan_1_1_minimum(),
            )
        };
        assert!(caps(DownlevelFlags::all()).cube_array_textures);
        // A Vulkan device without `imageCubeArray`.
        assert!(!caps(DownlevelFlags::all() - DownlevelFlags::CUBE_ARRAY_TEXTURES).cube_array_textures);
    }

    #[test]
    fn format_support_follows_device_validation() {
        let format = TextureFormat::Rgba8UnormSrgb;
        let adapter = TextureFormatFeatures {
            allowed_usages: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            flags: TextureFormatFeatureFlags::MULTISAMPLE_X2
                | TextureFormatFeatureFlags::MULTISAMPLE_X4
                | TextureFormatFeatureFlags::MULTISAMPLE_X8
                | TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE
                | TextureFormatFeatureFlags::BLENDABLE
                | TextureFormatFeatureFlags::FILTERABLE,
        };
        let caps = |features| {
            GpuCaps::from_parts(
                AdapterInfo::new(wgpu::DeviceType::IntegratedGpu, Backend::Metal),
                features,
                DownlevelFlags::all(),
                vulkan_1_1_minimum(),
            )
        };

        // Without adapter-specific format features, only the WebGPU guarantees apply.
        let webgpu = caps(Features::empty()).format_support(format, adapter);
        assert!(webgpu.renderable && webgpu.supports_samples(1) && webgpu.supports_samples(4));
        assert!(!webgpu.supports_samples(2) && !webgpu.supports_samples(8));

        let native = caps(Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES).format_support(format, adapter);
        assert!(native.supports_samples(2) && native.supports_samples(8) && native.multisample_resolve);
        assert!(!native.supports_samples(16) && !native.supports_samples(3));

        // Color formats wgpu can't render to stay non-renderable whatever the adapter says.
        let rgb9e5 = caps(Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
            .format_support(TextureFormat::Rgb9e5Ufloat, adapter);
        assert!(!rgb9e5.renderable && rgb9e5.filterable);

        // Formats whose feature isn't enabled aren't usable at all.
        let bc = caps(Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
            .format_support(TextureFormat::Bc7RgbaUnormSrgb, adapter);
        assert_eq!(bc, FormatSupport::default());
    }
}
