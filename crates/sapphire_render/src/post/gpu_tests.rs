//! Post's compositing layers (M1 P2) and screen effects (M1 P3, [`effects`]), rendered and read
//! back. They need a GPU: run them with `cargo test -p sapphire_render --lib -- --ignored post::`.
//!
//! Frames go through post with a tone curve that is linear up to about 0.98, a neutral grade and
//! no bloom or vignette unless a test sets them, so the target holds the scene's own values,
//! sRGB-encoded, to within the LUT's precision, and each layer's effect can be predicted.

mod effects;
mod focus;
mod glare;

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::{Mat4, Vec2, Vec3, Vec4};
use sapphire_assets::material::{
    AnimeCharacterMaterial, CharacterRegion, EnvironmentMaterial, LightSplit, Material, MaterialDocument,
    Outline, Rim,
};
use sapphire_assets::mesh::{
    MaterialSlot, Mesh, PositionFormat, Submesh, VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags,
};
use sapphire_assets::texture::Swizzle;
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};

use super::effects::GpuEffects;
use super::layers::{DEFAULT_LENS, FlareKind, Layers};
use super::{FLARE_EASE_LEFT, FLARE_EASE_SECONDS, PostUniforms};
use crate::graph::{FrameGraph, GraphExecutor};
use crate::quality::{TierId, TierTable};
use crate::shaders::{GpuEvaluator, evaluate_on_gpu};
use crate::{
    AmbientLight, BloomParams, CameraData, CharacterBloom, CharacterBody, CharacterFace, CharacterInstance,
    CharacterLighting, ChromaticAberration, ColorGrade, Diffusion, DirectionalLight, FramePacket,
    FramePacketRing, GradientBlend, GradientLayer, GradientShape, InstanceId, Inversion, LensFlare,
    MAX_GRADIENT_LAYERS, MaterialDrive, MeshHandle, MeshInstance, Msaa, PostEffects, PostParams, RadialBlur,
    RenderSettings, Renderer, ShaderFile, ShaderSources, SkyDisc, SkyGradient, ToneCurve, ViewData, Vignette,
};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

fn srgb_to_linear(value: u8) -> f32 {
    let c = f32::from(value) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// Post that shows linear values below about 0.98 as they are, with no layers.
fn passthrough() -> PostParams {
    PostParams {
        bloom: BloomParams { intensity: 0.0, ..BloomParams::default() },
        tone_curve: ToneCurve {
            linear_start: 0.001,
            linear_length: 0.99,
            black_tightness: 1.0,
            ..ToneCurve::default()
        },
        grade_a: ColorGrade::NEUTRAL,
        grade_b: ColorGrade::NEUTRAL,
        vignette: Vignette { intensity: 0.0, ..Vignette::default() },
        ..PostParams::default()
    }
}

const BLACK: SkyGradient = SkyGradient { zenith: Vec3::ZERO, horizon: Vec3::ZERO, ground: Vec3::ZERO };

/// The vertices and indices of a UV sphere of `radius` around `center`.
fn sphere_geometry(center: Vec3, radius: f32) -> (Vec<Vertex>, Vec<u32>) {
    const RINGS: u32 = 32;
    const SEGMENTS: u32 = 48;
    let mut vertices = Vec::new();
    for ring in 0..=RINGS {
        let theta = PI * ring as f32 / RINGS as f32;
        for segment in 0..=SEGMENTS {
            let phi = TAU * segment as f32 / SEGMENTS as f32;
            let n = Vec3::new(theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin());
            vertices.push(Vertex {
                position: (center + n * radius).to_array(),
                normal: n.to_array(),
                outline_normal: n.to_array(),
                uv: [segment as f32 / SEGMENTS as f32, ring as f32 / RINGS as f32],
                color: VERTEX_COLOR_NEUTRAL,
                flags: VertexFlags::NONE,
            });
        }
    }
    let stride = SEGMENTS + 1;
    let mut indices = Vec::new();
    for ring in 0..RINGS {
        for segment in 0..SEGMENTS {
            let a = ring * stride + segment;
            let (b, c, d) = (a + stride, a + 1, a + stride + 1);
            indices.extend([a, c, b, c, d, b]);
        }
    }
    (vertices, indices)
}

/// A flat material in `rgb`, lit everywhere, with no rim or outline.
fn flat(rgb: [f32; 3]) -> AnimeCharacterMaterial {
    AnimeCharacterMaterial {
        base_color: [rgb[0], rgb[1], rgb[2], 1.0],
        light_split: LightSplit { threshold: 0.0, softness: 0.02 },
        regions: vec![CharacterRegion {
            shade_color: [1.0; 3],
            outline_color: [0.0; 3],
            ..CharacterRegion::default()
        }],
        rim: Rim { strength: 0.0, ..Rim::default() },
        outline: Outline { width: 0.0, ..Outline::default() },
        ..AnimeCharacterMaterial::default()
    }
}

/// The sun along the view direction of every test camera (−Z), so every surface faces it.
const SUN: DirectionalLight = DirectionalLight { direction: Vec3::NEG_Z, color: Vec3::ONE, intensity: 1.0 };

/// A renderer drawing frames into a readable sRGB target, with the meshes it uploaded.
struct Harness {
    gpu: GpuContext,
    renderer: Renderer,
    graph: GraphExecutor,
    packets: FramePacketRing,
    target: wgpu::Texture,
    size: (u32, u32),
    camera: CameraData,
    /// Copied into every packet.
    sky: SkyGradient,
    /// Added with the next packet.
    pending: Vec<MeshInstance>,
    /// Listed as characters in every packet.
    characters: Vec<InstanceId>,
    next_id: u64,
}

impl Harness {
    fn new(settings: RenderSettings, size: (u32, u32)) -> Self {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let renderer = Renderer::new(&gpu, FORMAT, settings).expect("renderer");
        let target = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let aspect = size.0 as f32 / size.1 as f32;
        let camera = CameraData::look_at(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, Vec3::Y, 0.8, aspect, 0.05);
        Self {
            gpu,
            renderer,
            graph: GraphExecutor::new(),
            packets: FramePacketRing::new(),
            target,
            size,
            camera,
            sky: BLACK,
            pending: Vec::new(),
            characters: Vec::new(),
            next_id: 0,
        }
    }

    /// Adds a sphere of `radius` at `center` in `material`, as a character or not.
    fn sphere<D: MaterialDocument>(&mut self, center: Vec3, radius: f32, material: D, character: bool) {
        let (vertices, indices) = sphere_geometry(center, radius);
        let submeshes = vec![Submesh { first_index: 0, index_count: indices.len() as u32, material: 0 }];
        let swizzles = vec![Swizzle::IDENTITY; material.textures().len()];
        let cooked = Material::from_document(&material, &swizzles).expect("a valid material");
        let slots = vec![MaterialSlot::embedded("sphere", cooked)];
        let mesh = Mesh::from_vertices(&vertices, indices, submeshes, slots, PositionFormat::Float32);
        let bytes = mesh.to_cooked().expect("cook");
        let mesh = Mesh::read(&bytes).expect("a valid mesh");
        let materials = self.renderer.upload_embedded_materials(mesh).expect("materials");
        let handle: MeshHandle = self.renderer.upload_mesh(mesh, &materials).expect("upload");
        let id = InstanceId(self.next_id);
        self.next_id += 1;
        self.pending.push(MeshInstance { id, mesh: handle, transform: Mat4::IDENTITY });
        if character {
            self.characters.push(id);
        }
    }

    /// Begins the next packet with `post`, set up by `fill`, as every frame's is.
    fn begin(&mut self, post: PostParams, fill: impl Fn(&mut FramePacket)) {
        let packet = self.packets.begin();
        packet.views.push(ViewData::new(self.camera));
        packet.sun = SUN;
        packet.sky = self.sky;
        packet.ambient = AmbientLight { intensity: 0.0, ..AmbientLight::default() };
        packet.post = post;
        packet.instances.changed.append(&mut self.pending);
        for &id in &self.characters {
            let lighting = CharacterLighting::unstyled(SUN);
            let face = CharacterFace::default();
            packet.characters.push(CharacterInstance {
                id,
                lighting,
                face,
                body: CharacterBody::default(),
                opacity: 1.0,
                drive: MaterialDrive::NONE,
            });
        }
        fill(packet);
    }

    /// Renders `frames` frames with `post`, each packet set up by `fill`, and reads the last back
    /// as sRGB-encoded texels.
    fn render_frames(
        &mut self,
        frames: u32,
        post: PostParams,
        fill: impl Fn(&mut FramePacket),
    ) -> Vec<[u8; 4]> {
        for _ in 0..frames {
            self.begin(post, &fill);
            let scope = self.gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
            self.renderer.prepare(&self.gpu, self.packets.current());
            let view = self.target.create_view(&wgpu::TextureViewDescriptor::default());
            let mut graph = FrameGraph::new();
            let target = graph.import_texture("target", &view);
            self.renderer.record(&mut graph, target).expect("a view and a target");
            self.graph.execute(&self.gpu, graph).expect("a valid graph");
            assert!(pollster::block_on(scope.pop()).is_none(), "no validation errors");
        }
        read_texture(&self.gpu, &self.target)
    }

    /// Prepares a frame with `post`, its packet set up by `fill`, and never records it: a frame lost before its
    /// passes run (RC-4).
    fn lose(&mut self, post: PostParams, fill: impl Fn(&mut FramePacket)) {
        self.begin(post, fill);
        self.renderer.prepare(&self.gpu, self.packets.current());
    }

    fn render(&mut self, post: PostParams) -> Vec<[u8; 4]> {
        self.render_frames(1, post, |_| {})
    }

    /// Where world-space `point` lands on the target, in pixels from the top left.
    fn project(&self, point: Vec3) -> Vec2 {
        let clip = self.camera.proj * self.camera.view * point.extend(1.0);
        let ndc = clip.truncate() / clip.w;
        Vec2::new((ndc.x + 1.0) * 0.5 * self.size.0 as f32, (1.0 - ndc.y) * 0.5 * self.size.1 as f32)
    }

    /// The direction from the camera through texture coordinates `uv`.
    fn direction(&self, uv: Vec2) -> Vec3 {
        let ndc = Vec4::new(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 1.0, 1.0);
        let near = (self.camera.proj * self.camera.view).inverse() * ndc;
        (near.truncate() / near.w - self.camera.position).normalize()
    }
}

fn read_texture(gpu: &GpuContext, texture: &wgpu::Texture) -> Vec<[u8; 4]> {
    let (width, height) = (texture.width(), texture.height());
    let padded = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(padded * height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device().create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        texture.size(),
    );
    gpu.queue().submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
    gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let mapped = buffer.get_mapped_range(..).expect("mapped");
    mapped
        .chunks_exact(padded as usize)
        .flat_map(|row| row[..width as usize * 4].as_chunks::<4>().0.iter().copied())
        .collect()
}

/// Linear light each pixel of `with` adds over `without`, by luminance.
fn added(with: &[[u8; 4]], without: &[[u8; 4]]) -> Vec<f32> {
    let luminance = |t: [u8; 4]| {
        Vec3::new(0.2126, 0.7152, 0.0722).dot(Vec3::new(
            srgb_to_linear(t[0]),
            srgb_to_linear(t[1]),
            srgb_to_linear(t[2]),
        ))
    };
    with.iter().zip(without).map(|(&a, &b)| luminance(a) - luminance(b)).collect()
}

/// The largest difference of any channel between two images, in display steps.
fn max_step(a: &[[u8; 4]], b: &[[u8; 4]]) -> u8 {
    a.iter().zip(b).flat_map(|(a, b)| (0..3).map(move |c| a[c].abs_diff(b[c]))).max().unwrap_or(0)
}

#[test]
#[ignore = "needs a GPU"]
fn disabling_bloom_releases_only_its_dormant_bindings() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
    let settings = RenderSettings::default();
    let mut post = super::PostProcess::new(
        &gpu,
        FORMAT,
        settings.bloom_levels,
        settings.post_effects,
        settings.depth_of_field,
        settings.distortion.any(),
        super::Upscaler::Edge { sharpen: 50 },
        settings.shafts,
        false,
        settings.adaptation,
        settings.glare,
        settings.post_variants,
        false,
        &crate::pipeline_builds::PipelineBuilds::new(None),
        &ShaderSources::compiled_in(),
    )
    .expect("post");
    let layout = gpu.device().create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    });
    let bind = |cache: &mut super::CachedBindGroup| {
        cache.get(gpu.device(), None, &layout, &[&post.no_bloom]).clone()
    };
    bind(&mut post.bind_groups.upscale_edge);
    bind(&mut post.bind_groups.upscale_sharpen);
    let prefilter = bind(&mut post.bind_groups.prefilter);
    bind(&mut post.bind_groups.down[0]);
    bind(&mut post.bind_groups.up[0]);
    bind(&mut post.bind_groups.composite);
    // As in Renderer, prepare the frame before checking its upscale path. Reduced flash swing
    // disables that path, and the swing uniform starts at zero until the first prepare.
    let enabled =
        PostParams { bloom: BloomParams { intensity: 1.0, ..BloomParams::default() }, ..passthrough() };
    post.prepare(gpu.queue(), &enabled, None, (None, None), None, false, (0.0, false));
    assert!(post.ready_upscale((48, 36), (64, 48)));
    assert!(!post.bind_groups.upscale_edge.is_empty());
    assert!(!post.bind_groups.upscale_sharpen.is_empty());
    assert!(!post.ready_upscale((64, 48), (64, 48)));
    assert!(post.bind_groups.upscale_edge.is_empty());
    assert!(post.bind_groups.upscale_sharpen.is_empty());
    assert!(post.ready_upscale((36, 48), (48, 64)), "pipelines stay ready after rotation");
    assert_eq!(post.bind_groups.prefilter.get(gpu.device(), None, &layout, &[&post.no_bloom]), &prefilter);
    post.shed_bloom_levels(settings.bloom_levels - 1);
    // The shorter chain takes effect on the next prepare. The current frame still draws both passes.
    assert!(!post.bind_groups.down[0].is_empty() && !post.bind_groups.up[0].is_empty());
    post.prepare(gpu.queue(), &enabled, None, (None, None), None, false, (0.0, false));
    assert!(!post.bind_groups.prefilter.is_empty());
    assert!(post.bind_groups.down[0].is_empty() && post.bind_groups.up[0].is_empty());
    post.prepare(gpu.queue(), &passthrough(), None, (None, None), None, false, (0.0, false));
    assert!(post.bind_groups.prefilter.is_empty());
    assert!(post.bind_groups.down.iter().all(super::CachedBindGroup::is_empty));
    assert!(post.bind_groups.up.iter().all(super::CachedBindGroup::is_empty));
    assert!(!post.bind_groups.composite.is_empty(), "the active composite keeps its binding");
}

/// The mean difference of the channels between two images, in display steps.
fn mean_step(a: &[[u8; 4]], b: &[[u8; 4]]) -> f64 {
    let sum: u64 =
        a.iter().zip(b).flat_map(|(a, b)| (0..3).map(move |c| u64::from(a[c].abs_diff(b[c])))).sum();
    sum as f64 / (a.len() * 3) as f64
}

/// Sums `values` over the pixels of a `size` image whose centers lie between `inner` and
/// `outer` pixels from `center`.
fn ring_sum(values: &[f32], size: (u32, u32), center: Vec2, inner: f32, outer: f32) -> f32 {
    let mut sum = 0.0;
    for (index, &value) in values.iter().enumerate() {
        let pixel = Vec2::new((index as u32 % size.0) as f32 + 0.5, (index as u32 / size.0) as f32 + 0.5);
        let distance = pixel.distance(center);
        if distance >= inner && distance < outer {
            sum += value;
        }
    }
    sum
}

/// The weighted centroid of `values` over the pixels within `radius` of `around`.
fn centroid(values: &[f32], size: (u32, u32), around: Vec2, radius: f32) -> (Vec2, f32) {
    let (mut sum, mut weight) = (Vec2::ZERO, 0.0);
    for (index, &value) in values.iter().enumerate() {
        let pixel = Vec2::new((index as u32 % size.0) as f32 + 0.5, (index as u32 / size.0) as f32 + 0.5);
        if pixel.distance(around) < radius && value > 0.0 {
            sum += pixel * value;
            weight += value;
        }
    }
    (sum / weight.max(1e-9), weight)
}

#[test]
#[ignore = "needs a GPU"]
fn diffusion_glows_wider_than_bloom_softly_and_only_above_its_threshold() {
    let size = (320, 180);
    let mut harness = Harness::new(RenderSettings::default(), size);
    harness.sphere(Vec3::ZERO, 0.25, flat([6.0; 3]), false);
    let center = harness.project(Vec3::ZERO);
    let radius = harness.project(Vec3::new(0.25, 0.0, 0.0)).x - center.x;
    let plain = harness.render(passthrough());
    let diffusion = |intensity: f32, threshold: f32| PostParams {
        diffusion: Diffusion { intensity, threshold, color: Vec3::ONE },
        ..passthrough()
    };
    let glow = |harness: &mut Harness, intensity: f32, threshold: f32| {
        added(&harness.render(diffusion(intensity, threshold)), &plain)
    };
    // Off draws exactly the plain frame.
    assert_eq!(harness.render(diffusion(0.0, 0.0)), plain, "no intensity, no glow");
    // Energy: the glow grows with its intensity, never past white.
    let outside = |values: &[f32]| ring_sum(values, size, center, radius * 1.5, 1000.0);
    let energies = [0.5, 1.0, 2.0, 4.0].map(|intensity| outside(&glow(&mut harness, intensity, 0.0)));
    assert!(energies[0] > 1.0, "a visible glow: {energies:?}");
    assert!(energies.windows(2).all(|pair| pair[1] > pair[0]), "it grows with intensity: {energies:?}");
    // Centered on its source.
    let wide = glow(&mut harness, 2.0, 0.0);
    let (middle, _) = centroid(&wide, size, center, 60.0);
    assert!(middle.distance(center) < 2.0, "{middle} vs {center}");
    // Extent: it holds its light much farther out than bloom, which falls off fast past the
    // source (both reach as far as the bloom chain's widest level does).
    let bloom = PostParams {
        bloom: BloomParams { threshold: 0.0, knee: 0.0, intensity: 1.0, scatter: 0.7 },
        ..passthrough()
    };
    let bloom = added(&harness.render(bloom), &plain);
    let reach = |values: &[f32]| {
        let near = ring_sum(values, size, center, radius * 1.5, radius * 3.0);
        let far = ring_sum(values, size, center, radius * 3.0, radius * 6.0);
        far / near
    };
    let (diffusion_reach, bloom_reach) = (reach(&wide), reach(&bloom));
    eprintln!(
        "light 3-6 radii out over 1.5-3 radii out: diffusion {diffusion_reach:.3}, bloom {bloom_reach:.3}"
    );
    assert!(
        diffusion_reach > 1.3 * bloom_reach,
        "far over near light: diffusion {diffusion_reach}, bloom {bloom_reach}"
    );
    assert!(ring_sum(&wide, size, center, radius * 6.0, radius * 8.0) > 1.0, "and still glows 6 radii out");
    // The threshold: a higher one lets less through, and one far above the source's light none.
    let thresholds = [0.0, 0.2, 0.8].map(|threshold| outside(&glow(&mut harness, 2.0, threshold)));
    assert!(thresholds.windows(2).all(|pair| pair[1] < pair[0]), "{thresholds:?}");
    let above = harness.render(diffusion(2.0, 1000.0));
    assert!(max_step(&above, &plain) <= 1, "below its threshold, no glow");
}

#[test]
#[ignore = "needs a GPU"]
fn bloom_taps_stay_finite_on_infinite_scene_color() {
    // Scene color can hold infinities, and `soft_threshold`'s inf / inf is NaN (own review RS2-2).
    // Each tap stops at the ceiling once exposed, so what bloom's levels store stays finite in
    // either format at any exposure, and at a strength above 1. The inputs reach the shader through
    // a buffer, so no compiler can fold them: without the guard Metal returns NaN here in spite of
    // its fast math, and CI's lavapipe job runs this too.
    let sources = ShaderSources::compiled_in();
    let wgsl = sources.get(ShaderFile::Post);
    let infinite = f32::INFINITY;
    // Five mantissa bits and the largest finite exponent of the compact blue channel.
    let ceiling = (2.0 - 1.0 / 32.0) * 32768.0;
    let taps = [
        ("the world's", "prefilter_tap(input.rgb, input.a)"),
        ("a character's", "character_tap(input.rgb, 0.0, input.a)"),
        ("a character's edge", "character_tap(input.rgb, 0.5, input.a)"),
        ("the world's, in the character mask's variant", "character_tap(input.rgb, 1.0, input.a)"),
    ];
    for (tap, expression) in taps {
        let evaluator = GpuEvaluator::new(wgsl, Some(size_of::<PostUniforms>()), expression, 6);
        for exposure in [-1.0, 0.0, 0.9, 3.0] {
            // What this exposure takes exactly to the ceiling.
            let at_ceiling = ceiling / 2f32.powf(exposure);
            let inputs = [
                [infinite, infinite, infinite, 1.0],
                [at_ceiling, at_ceiling, at_ceiling, 1.0],
                [infinite, 1.0, 0.0, 4.0],
                [at_ceiling, 1.0, 0.0, 4.0],
                // A signed fog correction cannot subtract light from a nearby bloom.
                [8.0, -1.0, 0.5, 1.0],
                [8.0, 0.0, 0.5, 1.0],
            ];
            let params = PostParams {
                exposure,
                bloom: BloomParams { threshold: 1.0, knee: 0.5, intensity: 1.0, scatter: 0.7 },
                character_bloom: CharacterBloom { threshold: 1.5, strength: 4.0 },
                ..passthrough()
            };
            let uniforms = PostUniforms::new(&params, &Layers::new(&params, 1.0), GpuEffects::default());
            let bytes = bytemuck::bytes_of(&uniforms);
            let results = evaluator.evaluate(Some(bytes), &inputs);
            for (result, input) in results.iter().zip(inputs) {
                let finite = result.iter().all(|c| c.is_finite());
                assert!(finite, "{tap} at {exposure} EV: {input:?} gives {result:?}");
                // Light × Karis over Karis: what a level of such taps stores, within rounding.
                let stored = result[0].max(result[1]).max(result[2]) / result[3];
                assert!(stored <= ceiling * 1.000_01, "{tap} at {exposure} EV: {input:?} stores {stored}");
            }
            for pair in results.chunks(2) {
                let same = pair[0].iter().zip(pair[1]).all(|(a, b)| (a - b).abs() <= 1e-4 * b.abs());
                assert!(same, "{tap} at {exposure} EV: taps respect both bounds: {pair:?}");
            }
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn sharpening_stays_finite_on_infinite_scene_color() {
    // Sharpening's `compress` had the same inf / inf (own review RS2-5), which left an infinite
    // surface black. It takes scene color's largest finite value first, as temporal AA's does.
    // Through a buffer, as above: without the guard Metal returns NaN here too.
    let sources = ShaderSources::compiled_in();
    let wgsl = sources.get(ShaderFile::Post);
    let infinite = f32::INFINITY;
    // `COLOR_MAX`, f16's largest.
    let ceiling = 65504.0;
    let inputs = [
        [infinite, infinite, infinite, 1.0],
        [ceiling, ceiling, ceiling, 1.0],
        [infinite, 1.0, 0.0, 1.0],
        [ceiling, 1.0, 0.0, 1.0],
    ];
    let steps = [
        ("compress", "vec4<f32>(compress(input.rgb), 1.0)"),
        ("expand", "vec4<f32>(expand(compress(input.rgb)), 1.0)"),
    ];
    for (step, expression) in steps {
        let evaluator = GpuEvaluator::new(wgsl, Some(size_of::<PostUniforms>()), expression, 4);
        for exposure in [-1.0, 0.0, 0.9, 16.0] {
            let params = PostParams { exposure, sharpening: 0.5, ..passthrough() };
            let uniforms = PostUniforms::new(&params, &Layers::new(&params, 1.0), GpuEffects::default());
            let bytes = bytemuck::bytes_of(&uniforms);
            let results = evaluator.evaluate(Some(bytes), &inputs);
            for (result, input) in results.iter().zip(inputs) {
                let finite = result.iter().all(|c| c.is_finite());
                assert!(finite, "{step} at {exposure} EV: {input:?} gives {result:?}");
                if step == "compress" {
                    assert!(result[..3].iter().all(|c| (0.0..=1.0).contains(c)));
                }
            }
            for pair in results.chunks(2) {
                let same = pair[0].iter().zip(pair[1]).all(|(a, b)| (a - b).abs() <= 1e-4 * b.abs());
                assert!(same, "{step} at {exposure} EV: infinity is the ceiling: {pair:?}");
            }
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn radial_taps_stay_finite_on_infinite_scene_color() {
    // Chromatic aberration's split moves each channel's tent along the radial blur's ray, so a tap
    // can lie outside one: its weight is 0, and infinity × 0 is NaN (own review RS2-6). Through a
    // buffer, as above: without the guard Metal returns NaN in exactly the channels weighing 0.
    let sources = ShaderSources::compiled_in();
    let wgsl = sources.get(ShaderFile::Post);
    // A ray as `radial_blur` sets one up: strength 0.05, split 0.1, 12 taps.
    let ray = "RadialRay(vec2<f32>(0.5), vec2<f32>(0.0), 1.1, 0.0208, 0.0, 0.1, 0.975, 0.0458)";
    // `COLOR_MAX`, f16's largest.
    let ceiling = 65504.0;
    // Taps that only blue's, green's and red's tent reaches.
    let inputs: Vec<[f32; 4]> = [1.075, 0.975, 0.875]
        .into_iter()
        .flat_map(|scale| {
            [[f32::INFINITY, f32::INFINITY, f32::INFINITY, scale], [ceiling, ceiling, ceiling, scale]]
        })
        .collect();
    let evaluate = |field: &str| {
        let expression = format!("vec4<f32>(radial_weighted({ray}, input.a, input.rgb).{field}, 0.0)");
        evaluate_on_gpu(wgsl, None, &expression, &inputs)
    };
    let (colors, weights) = (evaluate("color"), evaluate("weight"));
    for ((color, weight), input) in colors.iter().zip(&weights).zip(&inputs) {
        let reached = weight[..3].iter().filter(|w| **w > 0.0).count();
        assert_eq!(reached, 1, "one channel's tent reaches the tap at {}: {weight:?}", input[3]);
        let finite = color.iter().all(|c| c.is_finite());
        assert!(finite, "{input:?} under weights {weight:?} gives {color:?}");
    }
    for pair in colors.chunks(2) {
        let same = pair[0].iter().zip(pair[1]).all(|(a, b)| (a - b).abs() <= 1e-4 * b.abs());
        assert!(same, "infinity is the ceiling: {pair:?}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn infinite_scene_color_blooms_without_a_black_block() {
    // A NaN in bloom's first level spreads down its chain and back up, and the composite's shaper
    // shows it as black: without the guard, one such sphere blacked out the whole frame on Metal.
    // An emission above f16's range is stored as infinity or its largest value, as the backend
    // likes (Metal's frame was fine at 1e6); f32's largest under an emission key of 2 is infinite
    // on every backend. Only without temporal AA, whose resolve clamps scene color for itself.
    let size = (320, 180);
    let sky = Vec3::splat(0.25);
    let paths = [
        ("4x MSAA", RenderSettings::default()),
        ("no AA", RenderSettings { msaa: Msaa::Off, ..RenderSettings::default() }),
    ];
    let emissions = [(1e6, 1.0), (f32::MAX, 2.0)];
    let lens = PostEffects {
        radial_blur: RadialBlur { center: Vec2::splat(0.5), strength: 0.05 },
        chromatic_aberration: ChromaticAberration { center: Vec2::splat(0.5), strength: 0.05 },
        ..PostEffects::NONE
    };
    // The prefilter's two variants, and the composite's sharpening (own review RS2-5) and lens
    // effects (RS2-6) variants.
    let neutral = CharacterBloom::NEUTRAL;
    let variants = [
        ("plain", neutral, 0.0, PostEffects::NONE),
        ("the character mask", CharacterBloom { threshold: 1.5, strength: 0.3 }, 0.0, PostEffects::NONE),
        ("sharpening", neutral, 0.5, PostEffects::NONE),
        ("the lens effects", neutral, 0.0, lens),
    ];
    for (path, settings) in paths {
        for (emission, scale) in emissions {
            let mut harness = Harness::new(settings, size);
            harness.sky = SkyGradient { zenith: sky, horizon: sky, ground: sky };
            let base_color = [0.0, 0.0, 0.0, 1.0];
            let emitter = EnvironmentMaterial { base_color, emission: [emission; 3], ..Default::default() };
            harness.sphere(Vec3::ZERO, 0.8, emitter, false);
            for exposure in [0.0, 0.9] {
                // Without bloom, the sky's own value at this exposure, read from the image.
                let plain = PostParams { exposure, ..passthrough() };
                let image = harness.render_frames(1, plain, |packet| packet.emission_scale = scale);
                let floor = image[0];
                let lit = |image: &[[u8; 4]]| {
                    image.iter().filter(|t| (0..3).all(|c| t[c] > floor[c].saturating_add(1))).count()
                };
                let light = lit(&image);
                for (variant, character_bloom, sharpening, effects) in variants {
                    let post = PostParams {
                        bloom: BloomParams { threshold: 1.0, knee: 0.5, intensity: 0.5, scatter: 0.7 },
                        character_bloom,
                        sharpening,
                        effects,
                        ..plain
                    };
                    let image = harness.render_frames(1, post, |packet| packet.emission_scale = scale);
                    let dark = image.iter().filter(|t| (0..3).any(|c| t[c] < floor[c].saturating_sub(1)));
                    assert_eq!(
                        dark.count(),
                        0,
                        "{path}, emission {emission} × {scale}, {exposure} EV, {variant}: \
                         pixels darker than the sky {floor:?}"
                    );
                    // A prefilter that takes the light for zero draws no dark pixel, only no glow.
                    let glow = lit(&image);
                    assert!(
                        glow > light,
                        "{path}, emission {emission} × {scale}, {exposure} EV, {variant}: \
                         {glow} pixels brighter than the sky, {light} without bloom"
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn characters_bloom_with_their_own_threshold_and_strength_with_and_without_temporal_aa() {
    let size = (320, 180);
    let paths = [
        ("4x MSAA", RenderSettings::default(), 1),
        ("TAA", RenderSettings { msaa: Msaa::Off, temporal: true, ..RenderSettings::default() }, 24),
    ];
    for (path, settings, frames) in paths {
        let mut harness = Harness::new(settings, size);
        // Two equally bright spheres: a character on the left, the world on the right.
        harness.sphere(Vec3::new(-1.0, 0.0, 0.0), 0.2, flat([3.0; 3]), true);
        harness.sphere(Vec3::new(1.0, 0.0, 0.0), 0.2, flat([3.0; 3]), false);
        let (left, right) = (harness.project(Vec3::new(-1.0, 0.0, 0.0)), harness.project(Vec3::X));
        let radius = harness.project(Vec3::new(1.2, 0.0, 0.0)).x - right.x;
        let bloom = |character_bloom| PostParams {
            bloom: BloomParams { threshold: 1.0, knee: 0.5, intensity: 1.0, scatter: 0.7 },
            character_bloom,
            ..passthrough()
        };
        let unbloomed = harness.render_frames(frames, passthrough(), |_| {});
        let glow = |harness: &mut Harness, character_bloom| {
            let image = harness.render_frames(frames, bloom(character_bloom), |_| {});
            let added = added(&image, &unbloomed);
            let around = |center| ring_sum(&added, size, center, radius * 1.3, radius * 3.0);
            (around(left), around(right))
        };
        let (character, world) = glow(&mut harness, CharacterBloom::NEUTRAL);
        assert!(world > 1.0, "{path}: the world blooms: {world}");
        assert!((character / world - 1.0).abs() < 0.03, "{path}: neutral, alike: {character} vs {world}");
        let own = CharacterBloom { threshold: 2.0, strength: 0.25 };
        let (masked, world_masked) = glow(&mut harness, own);
        assert!(masked < 0.2 * world_masked, "{path}: the character blooms less: {masked} vs {world_masked}");
        assert!(world_masked > 0.95 * world && world_masked <= world * 1.001, "{path}: the world's holds");
        // Strength alone scales the character's bloom (not exactly in proportion: the Karis
        // average weighs dimmer taps more).
        let (half, _) = glow(&mut harness, CharacterBloom { threshold: 1.0, strength: 0.5 });
        assert!(
            half > 0.35 * character && half < 0.75 * character,
            "{path}: half strength: {half} vs {character}"
        );
        assert!(harness.renderer.stats().post.character_bloom, "{path}");
        eprintln!(
            "{path}: character over world bloom {:.3} neutral, {:.3} with its own, {:.3} at half strength",
            character / world,
            masked / world_masked,
            half / character
        );
    }
}

/// The CPU twin of post.wgsl's `blended`, on sRGB-encoded values.
fn blend(a: f32, b: f32, mode: GradientBlend) -> f32 {
    match mode {
        GradientBlend::Normal => b,
        GradientBlend::Multiply => a * b,
        GradientBlend::Screen => 1.0 - (1.0 - a) * (1.0 - b),
        GradientBlend::Overlay if a < 0.5 => 2.0 * a * b,
        GradientBlend::Overlay => 1.0 - (1.0 - a) * (2.0 - 2.0 * b),
        GradientBlend::SoftLight if b <= 0.5 => a - (1.0 - 2.0 * b) * a * (1.0 - a),
        GradientBlend::SoftLight => {
            let lifted = if a <= 0.25 { ((16.0 * a - 12.0) * a + 4.0) * a } else { a.sqrt() };
            a + (2.0 * b - 1.0) * (lifted - a)
        }
        GradientBlend::Add => (a + b).min(1.0),
    }
}

#[test]
#[ignore = "needs a GPU"]
fn gradient_layers_ramp_across_the_frame_and_blend_as_compositing_tools_do() {
    let size = (160, 90);
    let mut harness = Harness::new(RenderSettings::default(), size);
    let grey = 0.3;
    harness.sky =
        SkyGradient { zenith: Vec3::splat(grey), horizon: Vec3::splat(grey), ground: Vec3::splat(grey) };
    let plain = harness.render(passthrough());
    let base = linear_to_srgb(grey);
    let color = Vec3::new(0.15, 0.55, 0.9);
    let layer = |shape, blend, opacity| GradientLayer { shape, blend, color, opacity, start: 0.0, end: 1.0 };
    let with = |layers: &[GradientLayer], strength: f32| {
        let mut gradients = [GradientLayer::NONE; MAX_GRADIENT_LAYERS];
        gradients[..layers.len()].copy_from_slice(layers);
        PostParams { gradients, filter_strength: strength, ..passthrough() }
    };
    let at = |image: &[[u8; 4]], x: u32, y: u32| {
        let texel = image[(y * size.0 + x) as usize];
        [texel[0], texel[1], texel[2]].map(|v| f32::from(v) / 255.0)
    };
    let top = linear(0.0);
    let modes = [
        GradientBlend::Normal,
        GradientBlend::Multiply,
        GradientBlend::Screen,
        GradientBlend::Overlay,
        GradientBlend::SoftLight,
        GradientBlend::Add,
    ];
    for mode in modes {
        let image = harness.render(with(&[layer(top, mode, 0.8)], 1.0));
        // Full at the top edge, about half its opacity halfway down (smoothstep's middle), none
        // at the bottom.
        for y in [0, size.1 / 2] {
            let ramp = 1.0 - (y as f32 + 0.5) / size.1 as f32;
            let smooth = ramp * ramp * (3.0 - 2.0 * ramp) * 0.8;
            let expected = color.to_array().map(|c| {
                let b = linear_to_srgb(c);
                base + (blend(base, b, mode) - base) * smooth
            });
            let actual = at(&image, size.0 / 2, y);
            for channel in 0..3 {
                assert!(
                    (actual[channel] - expected[channel]).abs() < 2.5 / 255.0,
                    "{mode:?} at row {y}: {actual:?} vs {expected:?}"
                );
            }
        }
        assert!(
            (at(&image, size.0 / 2, size.1 - 1)[0] - base).abs() < 2.5 / 255.0,
            "{mode:?}: nothing at the bottom"
        );
    }
    // From the right edge: full there, nothing at the left.
    let right = harness.render(with(&[layer(linear(FRAC_PI_2), GradientBlend::Normal, 1.0)], 1.0));
    let expected = color.to_array().map(linear_to_srgb);
    assert!((at(&right, size.0 - 1, 40)[2] - expected[2]).abs() < 3.0 / 255.0);
    assert!((at(&right, 0, 40)[2] - base).abs() < 2.5 / 255.0);
    // Radial: full at its center, none past its end (half the diagonal here).
    let pool = GradientLayer { end: 0.5, ..layer(radial(Vec2::new(0.25, 0.5)), GradientBlend::Normal, 1.0) };
    let radial = harness.render(with(&[pool], 1.0));
    assert!((at(&radial, size.0 / 4, size.1 / 2)[2] - expected[2]).abs() < 3.0 / 255.0, "the center");
    assert!((at(&radial, size.0 - 1, size.1 / 2)[2] - base).abs() < 2.5 / 255.0, "past its end");
    // Layers composite in order: multiply then screen differs from screen then multiply.
    let multiply = layer(top, GradientBlend::Multiply, 1.0);
    let screen = GradientLayer { color: Vec3::splat(0.4), ..layer(top, GradientBlend::Screen, 1.0) };
    let first = harness.render(with(&[multiply, screen], 1.0));
    let second = harness.render(with(&[screen, multiply], 1.0));
    assert!(max_step(&first, &second) > 10, "the order shows");
    // The player's filter strength scales them: at 0 the frame is untinted.
    let untinted = harness.render(with(&[multiply, screen], 0.0));
    assert_eq!(untinted, plain, "filter strength 0 with a neutral grade: exactly the plain frame");
    assert_eq!(harness.renderer.stats().post.gradient_layers, 0);
    harness.render(with(&[multiply, screen], 1.0));
    assert_eq!(harness.renderer.stats().post.gradient_layers, 2);
}

fn linear(edge: f32) -> GradientShape {
    GradientShape::Linear { edge }
}

fn radial(center: Vec2) -> GradientShape {
    GradientShape::Radial { center }
}

/// The lens flare scene: a black sky with the sun's disc at `sun_uv` on the frame. Each frame is a camera cut, so
/// its flare is its own measure, not eased from the frame before (M6 V10b).
fn flare_frame(harness: &mut Harness, sun_uv: Vec2, flare: f32) -> Vec<[u8; 4]> {
    let toward = harness.direction(sun_uv);
    let post = PostParams { lens_flare: LensFlare { intensity: flare, ..LensFlare::NONE }, ..passthrough() };
    harness.render_frames(1, post, |packet| {
        packet.views[0].cut = true;
        packet.celestial.sun.direction = -toward;
        packet.sky_layers.sun =
            SkyDisc { color: Vec3::ONE, intensity: 40.0, glow: Vec3::ZERO, glow_radius: 0.0 };
    })
}

/// How a frame of [`the_flares_step_eases_as_its_cpu_model_over_a_scripted_occlusion`]'s script is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FlareFrame {
    /// With the flare on, stepping it.
    On,
    /// With the flare off: the step doesn't run, and the next frame with a flare starts over.
    Off,
    /// With the flare on, after `Renderer::settle_eye`: a still preview's, which takes the frame's measure.
    Settled,
    /// Prepared and never recorded (RC-4): the next frame that runs steps from the last that ran.
    Lost,
}

/// The lens flares' step (M6 V10b) over a scripted occlusion, against its CPU model run unseeded over the whole
/// script: the sun's disc stands clear, then behind a dark sphere, then clear again, at 60 frames a second; then a
/// frame without the flare, after which the flare starts over at its measure; behind again with a still preview's
/// settle mid-ease, which takes the measure at once; a frame lost mid-rise, after which the next steps both
/// frames' seconds; and last the clock holds while the sun goes behind (the eased one holds) and comes out under
/// `settle_eye` each frame, as photo mode's held fight does (the eased one takes each frame's measure). The model
/// carries its own eased value from frame to frame and only the measure comes from the GPU, so it checks the
/// trace as a whole, not each step alone.
#[test]
#[ignore = "needs a GPU"]
fn the_flares_step_eases_as_its_cpu_model_over_a_scripted_occlusion() {
    use FlareFrame::{Lost, Off, On, Settled};
    let size = (320, 180);
    let mut harness = Harness::new(RenderSettings::default(), size);
    let (clear, hidden) = (Vec2::new(0.25, 0.3), Vec2::new(0.5, 0.5));
    // The sphere hides the middle of the frame, where the sun goes behind it.
    let toward = harness.direction(hidden);
    let eye = harness.camera.position;
    harness.sphere(eye + toward * 3.0, 0.3, flat([0.02; 3]), false);
    let on = PostParams { lens_flare: LensFlare { intensity: 1.0, ..LensFlare::NONE }, ..passthrough() };
    let off = passthrough();
    // (where the sun is, the clock's seconds, how it's drawn) a frame.
    let mut script: Vec<(Vec2, f64, FlareFrame)> = Vec::new();
    let frame = |index: usize| index as f64 / 60.0;
    script.extend((0..6).map(|index| (clear, frame(index), On)));
    script.extend((6..26).map(|index| (hidden, frame(index), On)));
    script.extend((26..30).map(|index| (clear, frame(index), On)));
    script.push((clear, frame(30), Off));
    script.extend((31..34).map(|index| (clear, frame(index), On)));
    script.extend((34..40).map(|index| (hidden, frame(index), if index == 36 { Settled } else { On })));
    script.extend((40..50).map(|index| (clear, frame(index), if index == 41 { Lost } else { On })));
    script.extend((50..53).map(|_| (hidden, frame(49), On)));
    script.extend((53..56).map(|_| (clear, frame(49), Settled)));
    // The model's eased visibility (none before a start, or after a frame without the flare) and the clock of the
    // last frame that ran.
    let mut model: Option<f32> = None;
    let mut ran: Option<f64> = None;
    // (the frame's index, the measure, the eased one on the GPU) each frame that ran with the flare.
    let mut trace = Vec::new();
    for (index, &(uv, time, drawn)) in script.iter().enumerate() {
        let toward = harness.direction(uv);
        let fill = |packet: &mut FramePacket| {
            packet.time_seconds = time;
            packet.celestial.sun.direction = -toward;
            packet.sky_layers.sun =
                SkyDisc { color: Vec3::ONE, intensity: 40.0, glow: Vec3::ZERO, glow_radius: 0.0 };
        };
        match drawn {
            Lost => {
                harness.lose(on, fill);
                continue;
            }
            Off => {
                harness.render_frames(1, off, fill);
                assert!(!harness.renderer.stats().post.flare_step, "a frame without a flare doesn't step it");
                (model, ran) = (None, Some(time));
                continue;
            }
            Settled => harness.renderer.settle_eye(),
            On => {}
        }
        harness.render_frames(1, on, fill);
        let stats = harness.renderer.stats().post;
        assert!(stats.flare_step, "a frame with a flare steps it");
        assert_eq!(stats.settled, drawn == Settled, "frame {index}: settled at once only when asked");
        let state = harness.renderer.flare_state();
        let share = match (model, ran) {
            (Some(_), Some(last)) if drawn != Settled => crate::post::flare_share((time - last) as f32),
            _ => 1.0,
        };
        let expected = crate::post::flare_eased(model.unwrap_or(f32::NAN), state.sun_measured, share);
        assert!(
            (state.sun - expected).abs() < 1e-5,
            "frame {index} at {time}: {} on the GPU, {expected} modelled",
            state.sun
        );
        (model, ran) = (Some(expected), Some(time));
        trace.push((index, state.sun_measured, state.sun));
    }
    let at = |index: usize| {
        let &(_, measure, eased) = trace.iter().find(|frame| frame.0 == index).expect("a frame that ran");
        (measure, eased)
    };
    // Clear, the measure is whole; behind the sphere none; the eased one lags and comes back within its seconds.
    let (first_measure, first) = at(0);
    assert!(first_measure > 0.9 && first == first_measure, "a start takes the measure: {:?}", at(0));
    let (measure, eased) = at(6);
    assert!(measure < 0.01 && eased > 0.6, "a frame behind: measured {measure}, eased {eased}");
    let behind = (FLARE_EASE_SECONDS * 60.0).round() as usize;
    assert!(at(6 + behind - 1).1 < FLARE_EASE_LEFT * 1.2, "faded in its seconds: {:?}", at(6 + behind - 1));
    let (measure, eased) = at(26);
    assert!(measure > 0.5 && eased < 0.6 * measure, "a frame out again: measured {measure}, eased {eased}");
    // After a frame without the flare, it starts over at the measure, though it was still rising.
    assert!(at(29).1 < 0.95 * at(29).0, "still rising before the frame without it: {:?}", at(29));
    let (measure, eased) = at(31);
    assert!(measure > 0.9 && eased == measure, "the flare back starts over: {:?}", at(31));
    // A still preview's settle mid-ease takes the measure: the frame before was still fading.
    assert!(at(35).1 > 0.2, "fading before the settle: {:?}", at(35));
    let (measure, eased) = at(36);
    assert!(measure < 0.01 && eased == measure, "a settled frame takes its measure: {:?}", at(36));
    // The frame after the lost one steps both frames' seconds, not one's.
    let one_frame = crate::post::flare_eased(at(40).1, at(42).0, crate::post::flare_share(1.0 / 60.0));
    assert!((at(42).1 - one_frame).abs() > 1e-3, "two frames' step: {:?} against one's {one_frame}", at(42));
    // The held clock holds it, though the sun went behind; under a held clock with `settle_eye`, as photo mode
    // holds its fight, each frame takes its measure.
    let held = at(49).1;
    assert!(
        (50..53).map(at).all(|(measure, eased)| measure < 0.01 && eased == held),
        "{:?}",
        &trace[trace.len() - 6..]
    );
    assert!(
        (53..56).map(at).all(|(measure, eased)| measure > 0.9 && eased == measure),
        "{:?}",
        &trace[trace.len() - 3..]
    );
}

/// The moon's flare (M6 V10b): the lens along the axis from the moon's disc by the same step, at the key's moon
/// intensity; the sun below the horizon throws none, though its intensity is on.
#[test]
#[ignore = "needs a GPU"]
fn the_moon_throws_a_flare_by_the_same_step_and_a_sun_below_the_horizon_none() {
    let size = (640, 360);
    let mut harness = Harness::new(RenderSettings::default(), size);
    let (moon, sun) = (Vec2::new(0.8, 0.3), Vec2::new(0.3, 0.8));
    let (to_moon, to_sun) = (harness.direction(moon), harness.direction(sun));
    assert!(to_moon.y > 0.1 && to_sun.y < -0.1, "the moon up and the sun down");
    let night = |harness: &mut Harness, flare: LensFlare| {
        let post = PostParams { lens_flare: flare, ..passthrough() };
        harness.render_frames(1, post, |packet| {
            packet.views[0].cut = true;
            packet.celestial.sun.direction = -to_sun;
            packet.sky_layers.sun =
                SkyDisc { color: Vec3::ONE, intensity: 40.0, glow: Vec3::ZERO, glow_radius: 0.0 };
            packet.celestial.moon.direction = -to_moon;
            packet.sky_layers.moon = SkyDisc {
                color: Vec3::new(0.8, 0.9, 1.0),
                intensity: 6.0,
                glow: Vec3::ZERO,
                glow_radius: 0.0,
            };
        })
    };
    let plain = night(&mut harness, LensFlare::NONE);
    let sun_only = night(&mut harness, LensFlare { intensity: 1.0, ..LensFlare::NONE });
    let stats = harness.renderer.stats().post;
    assert!(!stats.lens_flare && !stats.moon_flare && !stats.flare_step, "{stats:?}");
    assert_eq!(sun_only, plain, "a sun under the horizon throws no flare");
    let moonlit = night(&mut harness, LensFlare { intensity: 1.0, moon: 1.0, ..LensFlare::NONE });
    let stats = harness.renderer.stats().post;
    assert!(stats.moon_flare && stats.flare_step && !stats.lens_flare, "{stats:?}");
    let state = harness.renderer.flare_state();
    assert!(state.moon > 0.9 && state.sun == 0.0, "{state:?}");
    let flare = added(&moonlit, &plain);
    let total: f32 = flare.iter().copied().filter(|v| *v > 0.0).sum();
    assert!(total > 100.0, "a visible moon flare: {total}");
    // Its ghosts lie along the axis from the moon through the middle, as the sun's do.
    let to_pixels = |uv: Vec2| uv * Vec2::new(size.0 as f32, size.1 as f32);
    for (index, element) in DEFAULT_LENS.iter().enumerate() {
        if !matches!(element.kind, FlareKind::Disc | FlareKind::Hexagon) || element.position < 0.5 {
            continue;
        }
        let expected = to_pixels(moon + (Vec2::splat(0.5) - moon) * 2.0 * element.position);
        let reach = element.radius * size.1 as f32;
        if expected.x - reach < 0.0 || expected.y + reach > size.1 as f32 {
            continue;
        }
        let (found, weight) = centroid(&flare, size, expected, reach * 1.2);
        assert!(weight > 1.0, "element {index} drew: {weight}");
        assert!(found.distance(expected) < 1.5, "element {index} at {found}, expected {expected}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn lens_flare_elements_sit_along_the_suns_axis_and_fade_as_the_sun_is_covered() {
    let size = (640, 360);
    let mut harness = Harness::new(RenderSettings::default(), size);
    let sun = Vec2::new(0.2, 0.3);
    let plain = flare_frame(&mut harness, sun, 0.0);
    let flared = flare_frame(&mut harness, sun, 1.0);
    let flare = added(&flared, &plain);
    let total: f32 = flare.iter().copied().filter(|v| *v > 0.0).sum();
    assert!(total > 100.0, "a visible flare: {total}");
    assert!(harness.renderer.stats().post.lens_flare);
    // Each ghost sits where the lens puts it along the axis from the sun through the middle.
    let to_pixels = |uv: Vec2| uv * Vec2::new(size.0 as f32, size.1 as f32);
    for (index, element) in DEFAULT_LENS.iter().enumerate() {
        if !matches!(element.kind, FlareKind::Disc | FlareKind::Hexagon) || element.position < 0.5 {
            continue;
        }
        let expected = to_pixels(sun + (Vec2::splat(0.5) - sun) * 2.0 * element.position);
        let reach = element.radius * size.1 as f32;
        if expected.x + reach > size.0 as f32 || expected.y + reach > size.1 as f32 {
            continue;
        }
        let (found, weight) = centroid(&flare, size, expected, reach * 1.2);
        assert!(weight > 1.0, "element {index} drew: {weight}");
        assert!(found.distance(expected) < 1.5, "element {index} at {found}, expected {expected}");
    }
    // A dark sphere in front of the sun puts the flare out; one covering part of its disc dims it.
    let toward = harness.direction(sun);
    let eye = harness.camera.position;
    let side = toward.cross(Vec3::Y).normalize();
    let covered = |offset: f32| {
        let mut covering = Harness::new(RenderSettings::default(), size);
        covering.sphere(eye + toward * 3.0 + side * offset, 0.15, flat([0.02; 3]), false);
        let without = flare_frame(&mut covering, sun, 0.0);
        let with = flare_frame(&mut covering, sun, 1.0);
        added(&with, &without).iter().copied().filter(|v| *v > 0.0).sum::<f32>()
    };
    let hidden = covered(0.0);
    assert!(hidden < 0.01 * total, "covered: {hidden} of {total}");
    let partly = covered(0.15);
    assert!(partly > 0.1 * total && partly < 0.9 * total, "partly covered: {partly} of {total}");
    // A sun off the frame draws none.
    let gone = Vec2::new(-0.05, 0.3);
    let outside = added(&flare_frame(&mut harness, gone, 1.0), &flare_frame(&mut harness, gone, 0.0));
    assert!(outside.iter().all(|v| v.abs() < 1e-3), "off screen, no flare");
}

#[test]
#[ignore = "needs a GPU"]
fn the_vignette_darkens_or_tints_the_corners_and_leaves_the_middle() {
    let size = (160, 90);
    let mut harness = Harness::new(RenderSettings::default(), size);
    let grey = 0.4;
    harness.sky =
        SkyGradient { zenith: Vec3::splat(grey), horizon: Vec3::splat(grey), ground: Vec3::splat(grey) };
    let vignette =
        |color| PostParams { vignette: Vignette { intensity: 0.5, start: 0.3, color }, ..passthrough() };
    let at = |image: &[[u8; 4]], x: u32, y: u32| image[(y * size.0 + x) as usize].map(srgb_to_linear);
    let dark = harness.render(vignette(Vec3::ZERO));
    assert!((at(&dark, size.0 / 2, size.1 / 2)[0] - grey).abs() < 0.01, "the middle is untouched");
    // The corner pixel's center reaches 0.99 of the way: smoothstep there is about 1.
    let corner = at(&dark, 0, 0);
    assert!((corner[0] - grey * 0.5).abs() < 0.01, "half as bright at the corners: {corner:?}");
    // Tinted toward blue: red and green go as before, blue stays.
    let blue = harness.render(vignette(Vec3::new(0.0, 0.0, 1.0)));
    let corner = at(&blue, size.0 - 1, size.1 - 1);
    assert!((corner[0] - grey * 0.5).abs() < 0.01 && (corner[2] - grey).abs() < 0.01, "{corner:?}");
    assert!(harness.renderer.stats().post.vignette_tint);
    assert_eq!(at(&blue, size.0 / 2, size.1 / 2), at(&dark, size.0 / 2, size.1 / 2));
}

#[test]
#[ignore = "needs a GPU"]
fn sharpening_steepens_edges_within_their_neighbors_and_off_draws_the_plain_frame() {
    for (scale, settings) in [(1.0, RenderSettings::default()), (0.5, RenderSettings::default())] {
        let size = (240, 135);
        let mut harness = Harness::new(settings, size);
        harness.renderer.set_render_scale(scale);
        harness.sky =
            SkyGradient { zenith: Vec3::splat(0.6), horizon: Vec3::splat(0.6), ground: Vec3::splat(0.6) };
        harness.sphere(Vec3::ZERO, 1.0, flat([0.1, 0.2, 0.3]), false);
        let soft = harness.render(passthrough());
        let off = harness.render(PostParams { sharpening: 0.0, ..passthrough() });
        assert_eq!(off, soft, "scale {scale}: off is the plain frame");
        assert!(!harness.renderer.stats().post.sharpening);
        let sharp = harness.render(PostParams { sharpening: 1.0, ..passthrough() });
        assert!(harness.renderer.stats().post.sharpening);
        // Across the sphere's left edge, the middle row: the steepest step grows.
        let row = |image: &[[u8; 4]]| -> Vec<i32> {
            let y = size.1 / 2;
            (0..size.0).map(|x| i32::from(image[(y * size.0 + x) as usize][1])).collect()
        };
        let steepest = |row: &[i32]| row.windows(2).map(|pair| (pair[1] - pair[0]).abs()).max().unwrap_or(0);
        let (soft_row, sharp_row) = (row(&soft), row(&sharp));
        assert!(
            steepest(&sharp_row) > steepest(&soft_row),
            "scale {scale}: {} vs {}",
            steepest(&sharp_row),
            steepest(&soft_row)
        );
        // RCAS rings at hard edges (the halo R7 measured), but less than the edge's own contrast:
        // no sharpened value leaves the range of the soft frame's 5 × 3 pixels around it by as
        // much as that range.
        let green = |image: &[[u8; 4]], x: u32, y: u32| i32::from(image[(y * size.0 + x) as usize][1]);
        let y = size.1 / 2;
        let mut ring = 0;
        for x in 2..size.0 - 2 {
            let around: Vec<i32> = (x - 2..=x + 2)
                .flat_map(|x| (y - 1..=y + 1).map(move |y| (x, y)))
                .map(|(x, y)| green(&soft, x, y))
                .collect();
            let (low, high) = (*around.iter().min().expect("15"), *around.iter().max().expect("15"));
            let value = green(&sharp, x, y);
            let past = (low - value).max(value - high).max(0);
            assert!(past < (high - low).max(3), "scale {scale}: x {x}: {value} past {low}..={high}");
            ring = ring.max(past);
        }
        eprintln!("scale {scale}: RCAS rings at most {ring} steps past the edge's neighbors");
        // Flat regions stay as they were.
        let flat_texel = |image: &[[u8; 4]]| image[(10 * size.0 + 10) as usize];
        let (sharp_flat, soft_flat) = (flat_texel(&sharp), flat_texel(&soft));
        assert!((0..3).all(|c| sharp_flat[c].abs_diff(soft_flat[c]) <= 1), "scale {scale}");
        // The sharpening variant's own path, with next to no sharpening, draws the plain frame.
        let barely = harness.render(PostParams { sharpening: 1e-6, ..passthrough() });
        assert!(max_step(&barely, &soft) <= 1, "scale {scale}");
        let mut effects = PostEffects::NONE;
        effects.glitch.amount = 1.0;
        effects.glitch.split = 0.01;
        harness.render(PostParams { sharpening: 1.0, effects, ..passthrough() });
        let stats = harness.renderer.stats().post;
        assert!(stats.effects.glitch && !stats.sharpening);
    }
}

/// Every compositing layer at once: what the mobile-against-desktop test compares.
fn composited() -> PostParams {
    let top = GradientLayer {
        shape: GradientShape::Linear { edge: 0.0 },
        blend: GradientBlend::Multiply,
        color: Vec3::new(0.5, 0.6, 0.9),
        opacity: 0.4,
        start: 0.0,
        end: 0.6,
    };
    let pool = GradientLayer {
        shape: GradientShape::Radial { center: Vec2::new(0.5, 0.45) },
        blend: GradientBlend::SoftLight,
        color: Vec3::new(1.0, 0.85, 0.7),
        opacity: 0.3,
        start: 0.0,
        end: 0.9,
    };
    PostParams {
        bloom: BloomParams { threshold: 1.0, knee: 0.5, intensity: 0.4, scatter: 0.7 },
        vignette: Vignette { intensity: 0.3, start: 0.4, color: Vec3::new(0.1, 0.05, 0.2) },
        diffusion: Diffusion { intensity: 1.5, threshold: 0.1, color: Vec3::new(1.0, 0.8, 0.6) },
        character_bloom: CharacterBloom { threshold: 1.5, strength: 0.3 },
        gradients: [top, pool, GradientLayer::NONE, GradientLayer::NONE],
        lens_flare: LensFlare { intensity: 1.0, color: Vec3::new(1.0, 0.8, 0.6), moon: 0.0 },
        ..passthrough()
    }
}

#[test]
#[ignore = "needs a GPU"]
fn mobile_lows_fused_pass_composites_as_desktop_does() {
    // At 1080 rows Mobile-Low renders 590 and has four bloom levels; Desktop-Low renders all
    // 1080 rows with five. The same scene at a sixth of that, each tier at its own scale.
    let size = (320, 180);
    let table = TierTable::shipped();
    let tiers = [TierId::DesktopLow, TierId::MobileLow].map(|id| {
        let tier = table.get(id);
        // One frame shows everything, so both draw with 4× MSAA.
        let settings = RenderSettings { msaa: Msaa::X4, temporal: false, ..tier.render_settings() };
        (id, settings, tier.resolution.base_scale(1080))
    });
    let mut contributions = Vec::new();
    for (id, settings, scale) in tiers {
        let mut harness = Harness::new(settings, size);
        harness.renderer.set_render_scale(scale);
        harness.sky = SkyGradient {
            zenith: Vec3::new(0.15, 0.3, 0.7),
            horizon: Vec3::new(0.9, 0.7, 0.5),
            ground: Vec3::new(0.2, 0.15, 0.25),
        };
        harness.sphere(Vec3::new(-0.8, 0.0, 0.0), 0.5, flat([2.5, 1.8, 1.4]), true);
        harness.sphere(Vec3::new(0.9, 0.3, 0.0), 0.35, flat([3.0; 3]), false);
        let sun_uv = Vec2::new(0.8, 0.25);
        let toward = harness.direction(sun_uv);
        let fill = |packet: &mut FramePacket| {
            packet.celestial.sun.direction = -toward;
            packet.sky_layers.sun =
                SkyDisc { color: Vec3::ONE, intensity: 30.0, glow: Vec3::ZERO, glow_radius: 0.0 };
        };
        let plain = harness.render_frames(1, composited().plain(), fill);
        let layered = harness.render_frames(1, composited(), fill);
        let stats = harness.renderer.stats();
        assert!(stats.post.diffusion && stats.post.lens_flare && stats.post.character_bloom, "{id:?}");
        contributions.push((id, plain, layered));
    }
    let [(_, desktop_plain, desktop), (_, mobile_plain, mobile)] = &contributions[..] else {
        panic!("two tiers")
    };
    // The layers add the same to each tier's own frame: the difference between the two tiers'
    // composites is no more than the difference between their plain frames (resolution, bloom
    // levels), plus a little for the diffusion's level, a different size on each.
    let plain_difference = mean_step(desktop_plain, mobile_plain);
    let layered_difference = mean_step(desktop, mobile);
    assert!(
        layered_difference < plain_difference + 1.0,
        "composited {layered_difference:.3} vs plain {plain_difference:.3} mean steps apart"
    );
    let layer_effect = mean_step(desktop, desktop_plain);
    assert!(layer_effect > 5.0, "the layers change the frame: {layer_effect:.3}");
    eprintln!(
        "Mobile-Low vs Desktop-Low: composited {layered_difference:.3}, plain {plain_difference:.3} mean steps \
         apart; the layers move Desktop-Low's frame by {layer_effect:.3}"
    );
}

#[test]
#[ignore = "needs a GPU"]
fn editing_post_wgsl_rebuilds_the_pipelines_built_and_builds_later_ones_from_the_edit() {
    let scene = || {
        let mut harness = Harness::new(RenderSettings::default(), (160, 90));
        harness.sky =
            SkyGradient { zenith: Vec3::splat(0.3), horizon: Vec3::splat(0.5), ground: Vec3::splat(0.2) };
        harness.sphere(Vec3::ZERO, 1.0, flat([2.0, 1.0, 0.5]), true);
        harness
    };
    let mut harness = scene();
    let before = harness.render(composited());
    // The compositing variants, built with the renderer: the bloom chain's four, the fused
    // pass's four and the lens flares' step (M6 V10b).
    assert_eq!(harness.renderer.stats().post.pipelines, 9);

    // An inversion that paints the frame red instead: code of the color effects' variants, which
    // no pipeline built so far has.
    let compiled_in = ShaderSources::compiled_in();
    let inverts = "color = mix(color, 1.0 - color, inversion.x";
    let text = compiled_in.get(ShaderFile::Post);
    assert_eq!(text.matches(inverts).count(), 1);
    let mut red_inversion = compiled_in.clone();
    let paints_red = "color = mix(color, vec3<f32>(1.0, 0.0, 0.0), inversion.x";
    red_inversion.set(ShaderFile::Post, text.replace(inverts, paints_red));
    let update = harness.renderer.set_shader_sources(&red_inversion).expect("a valid edit");
    assert_eq!((update.programs, update.pipelines), (1, 9), "the pipelines built, and no others");
    assert_eq!(harness.render(composited()), before, "the edit changes none of their pixels");

    // The inversion's variant, built on the frame that first draws it, comes from the edit.
    let effects =
        PostEffects { inversion: Inversion { amount: 1.0, ..Inversion::NONE }, ..PostEffects::NONE };
    let flash = PostParams { effects, ..composited() };
    let red = harness.render(flash);
    assert!(red.iter().all(|&texel| texel == [255, 0, 0, 255]), "{:?}", red[0]);
    let stats = harness.renderer.stats().post;
    assert_eq!((stats.pipelines, stats.first_use_builds), (10, 1));

    // Back to the compiled-in shaders: every pipeline built is rebuilt, the inversion's too, which
    // inverts the frame again as a renderer that never saw the edit does.
    let update = harness.renderer.set_shader_sources(&compiled_in).expect("compiled in");
    assert_eq!((update.programs, update.pipelines), (1, 10));
    let inverted = scene().render(flash);
    assert_ne!(inverted, red);
    assert_eq!(harness.render(flash), inverted);
    assert_eq!(harness.render(composited()), before);
}

/// Extreme finite positions still have a defined screen-space ramp. Exercise the actual
/// PostProcess camera aspect/packing/uniform path, rather than a CPU-only expression mirror.
#[test]
#[ignore = "needs a GPU"]
fn extreme_gradients_preserve_their_intended_tint_on_the_actual_frame() {
    use sapphire_look::post::{GradientBlend, GradientLayer, GradientShape};

    let mut harness = Harness::new(RenderSettings::default(), (80, 160));
    harness.sky =
        SkyGradient { zenith: Vec3::splat(0.3), horizon: Vec3::splat(0.3), ground: Vec3::splat(0.3) };
    let plain = harness.render(passthrough());
    let layer = |shape, start, end| GradientLayer {
        shape,
        start,
        end,
        blend: GradientBlend::Normal,
        color: Vec3::ONE,
        opacity: 1.0,
    };
    let mut render = |layer| {
        let mut post = passthrough();
        post.gradients[0] = layer;
        harness.render(post)
    };

    let linear = GradientShape::Linear { edge: 0.0 };
    let half = render(layer(linear, f32::MAX, -f32::MAX));
    for (actual, baseline) in half.iter().zip(&plain) {
        for channel in 0..3 {
            let expected = 0.5 + 0.5 * f32::from(baseline[channel]) / 255.0;
            assert!((f32::from(actual[channel]) / 255.0 - expected).abs() < 2.5 / 255.0);
        }
    }
    let hidden = render(layer(linear, f32::MAX, f32::MAX));
    assert!(max_step(&plain, &hidden) <= 1, "the distant positive hard edge is outside the frame");
    let full = render(layer(linear, -f32::MAX, -f32::MAX));
    assert!(full.iter().all(|texel| texel[..3].iter().all(|value| *value >= 254)));

    // For the actual aspect0.5, the normalized distance to(MAX,0) is below MAX throughout
    // the viewport. The old squared length overflowed and made this a full white layer.
    let radial = GradientShape::Radial { center: Vec2::new(f32::MAX, 0.0) };
    let hidden = render(layer(radial, f32::MAX, f32::MAX));
    assert!(max_step(&plain, &hidden) <= 1, "packing and shader use the same actual aspect");
}

#[test]
#[ignore = "needs a GPU"]
fn the_bloom_store_ceiling_fits_every_packed_channel() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
    let format = wgpu::TextureFormat::Rg11b10Ufloat;
    if !gpu.format_support(format).renderable {
        return;
    }
    let source = ShaderSources::compiled_in();
    let [r, g, b, _] =
        evaluate_on_gpu(source.get(ShaderFile::Post), None, "bloom_store(input.rgb)", &[[f32::INFINITY; 4]])
            [0];
    let color = wgpu::Color { r: r.into(), g: g.into(), b: b.into(), a: 1.0 };
    let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut encoder = gpu.device().create_command_encoder(&Default::default());
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &texture.create_view(&Default::default()),
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(color), store: wgpu::StoreOp::Store },
        })],
        ..Default::default()
    });
    gpu.queue().submit([encoder.finish()]);
    let bits = u32::from_le_bytes(read_texture(&gpu, &texture)[0]);
    for shift in [6, 17, 27] {
        assert_ne!((bits >> shift) & 31, 31, "nonfinite channel in {bits:#010x}");
    }
    assert_eq!(bits >> 22, (30 << 5) | 31, "blue reaches its last finite value");
}
