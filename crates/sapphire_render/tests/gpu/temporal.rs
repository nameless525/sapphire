//! Temporal AA tests that need a GPU (M1 R7). Run with
//! `cargo test -p sapphire_render --test gpu temporal:: -- --ignored`.
//!
//! Set `SAPPHIRE_TAA_DUMP=<dir>` to write the frames the tests compare there as PNGs.

use std::f32::consts::{PI, TAU};

use crate::{look_tiers::passthrough, srgb_to_linear};
use glam::{Mat4, Quat, Vec3};
use sapphire_assets::material::{
    AnimeCharacterMaterial, CharacterRegion, LightSplit, Material, Outline, Rim,
};
use sapphire_assets::mesh::{
    MaterialSlot, Mesh, MorphDelta, MorphTarget, PositionFormat, Submesh, VERTEX_COLOR_NEUTRAL, Vertex,
    VertexFlags,
};
use sapphire_assets::texture::Swizzle;
use sapphire_render::graph::{FrameGraph, GraphExecutor, GraphReport, TextureId};
use sapphire_render::quality::{TierId, TierTable};
use sapphire_render::temporal::{jitter, jitter_phases};
use sapphire_render::{
    CameraData, Celestial, CharacterBody, CharacterFace, CharacterInstance, CharacterLighting,
    DirectionalLight, Focus, FramePacketRing, HistoryReset, InstanceId, MaterialDrive, MeshHandle,
    MeshInstance, Msaa, PrepassTargets, RenderSettings, Renderer, ResolveOutputs, ShaderError, ShaderFile,
    ShaderSources, ShaderUpdate, SkyDisc, SkyGradient, SkyLayers, TemporalUpscaler, UpscalerFallback,
    VfxLight, VfxShape, VfxSprite, ViewData, scaled_size,
};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

fn gpu() -> GpuContext {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device")
}

fn target(gpu: &GpuContext, (width, height): (u32, u32)) -> wgpu::Texture {
    gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn cooked(material: &AnimeCharacterMaterial) -> Material {
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    Material::from_document(material, &swizzles).expect("a valid material")
}

/// A flat material in `rgb`: lit everywhere (no shadow tone, no rim), with a black outline
/// `outline_px` wide at 1080 rows.
fn flat(rgb: [f32; 3], outline_px: f32) -> AnimeCharacterMaterial {
    AnimeCharacterMaterial {
        base_color: [rgb[0], rgb[1], rgb[2], 1.0],
        light_split: LightSplit { threshold: 0.0, softness: 0.02 },
        regions: vec![CharacterRegion {
            shade_color: [1.0; 3],
            outline_color: [0.0; 3],
            ..CharacterRegion::default()
        }],
        rim: Rim { strength: 0.0, ..Rim::default() },
        outline: Outline { width: outline_px, ..Outline::default() },
        ..AnimeCharacterMaterial::default()
    }
}

/// [`flat`] with a two-tone light split: the side away from the sun in a third of the color.
fn two_tone(rgb: [f32; 3], outline_px: f32) -> AnimeCharacterMaterial {
    let mut material = flat(rgb, outline_px);
    material.regions[0].shade_color = [0.35; 3];
    material
}

fn mesh(vertices: &[Vertex], indices: Vec<u32>, material: &AnimeCharacterMaterial) -> Mesh {
    let submeshes = vec![Submesh { first_index: 0, index_count: indices.len() as u32, material: 0 }];
    let slots = vec![MaterialSlot::embedded("surface", cooked(material))];
    Mesh::from_vertices(vertices, indices, submeshes, slots, PositionFormat::Float32)
}

fn vertex(position: Vec3, normal: Vec3) -> Vertex {
    Vertex {
        position: position.to_array(),
        normal: normal.to_array(),
        outline_normal: normal.to_array(),
        uv: [0.0, 0.0],
        color: VERTEX_COLOR_NEUTRAL,
        flags: VertexFlags::NONE,
    }
}

/// A unit UV sphere at the origin.
fn sphere(material: &AnimeCharacterMaterial) -> Mesh {
    const RINGS: u32 = 48;
    const SEGMENTS: u32 = 64;
    let mut vertices = Vec::new();
    for ring in 0..=RINGS {
        let theta = PI * ring as f32 / RINGS as f32;
        for segment in 0..=SEGMENTS {
            let phi = TAU * segment as f32 / SEGMENTS as f32;
            let n = Vec3::new(theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin());
            vertices.push(vertex(n, n));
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
    mesh(&vertices, indices, material)
}

/// `sphere` with a morph target of zero deltas, as a character's mesh would have, looking
/// exactly like the sphere. Its instances are characters when the frame lists them
/// ([`Frames::characters`]): the character prepass draws those (M1 C5).
fn character_sphere(material: &AnimeCharacterMaterial) -> Mesh {
    let mut mesh = sphere(material);
    mesh.morph_targets =
        vec![MorphTarget { name: "still".into(), default_weight: 0.0, first_delta: 0, delta_count: 1 }];
    mesh.morph_deltas = vec![MorphDelta::new(0, [0.0; 3], [0.0; 3])];
    mesh
}

/// Rectangles in the plane z = 0 facing +Z, each `[min, max]` in x and y, without outlines.
fn rectangles(rects: &[[[f32; 2]; 2]], material: &AnimeCharacterMaterial) -> Mesh {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for [min, max] in rects {
        let base = vertices.len() as u32;
        for (x, y) in [(min[0], min[1]), (max[0], min[1]), (max[0], max[1]), (min[0], max[1])] {
            vertices.push(vertex(Vec3::new(x, y, 0.0), Vec3::Z));
        }
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    let material =
        AnimeCharacterMaterial { outline: Outline { width: 0.0, ..Outline::default() }, ..material.clone() };
    mesh(&vertices, indices, &material)
}

/// `count` bars `width` wide and 4 high across x ∈ [-span, span]: hard edges with the sky
/// between them.
fn comb(count: u32, width: f32, span: f32, material: &AnimeCharacterMaterial) -> Mesh {
    let bars: Vec<[[f32; 2]; 2]> = (0..count)
        .map(|bar| {
            let x = -span + 2.0 * span * (bar as f32 + 0.5) / count as f32;
            [[x - width * 0.5, -2.0], [x + width * 0.5, 2.0]]
        })
        .collect();
    rectangles(&bars, material)
}

fn upload(renderer: &mut Renderer, mesh: &Mesh) -> MeshHandle {
    let bytes = mesh.to_cooked().expect("cook");
    let mesh = Mesh::read(&bytes).expect("a valid mesh");
    let materials = renderer.upload_embedded_materials(mesh).expect("materials");
    renderer.upload_mesh(mesh, &materials).expect("upload")
}

/// A camera at `eye` looking down -Z, `height` world units filling the image's height in the
/// plane z = 0 (`pixels per unit` = target height / `height` there).
fn camera(size: (u32, u32), eye: Vec3, height: f32) -> CameraData {
    let fov = 30f32.to_radians();
    let distance = height * 0.5 / (fov * 0.5).tan();
    let eye = Vec3::new(eye.x, eye.y, eye.z + distance);
    CameraData::look_at(eye, eye - Vec3::Z, Vec3::Y, fov, size.0 as f32 / size.1 as f32, 0.05)
}

fn instance(id: u64, mesh: MeshHandle, transform: Mat4) -> MeshInstance {
    MeshInstance { id: InstanceId(id), mesh, transform }
}

fn taa_settings() -> RenderSettings {
    super::upscaled(RenderSettings { msaa: Msaa::Off, temporal: true, ..RenderSettings::default() })
}

/// What to read back after a frame: a texture from the frame's targets.
type Read<'a> = (fn(&PrepassTargets) -> Option<TextureId>, &'a Readback);

/// The sky's grey: the middle of 8-bit code 188. A flat sky's history can rest a half-float step
/// under the frame (WARP's does), and at linear 0.5, which is code 187.52, that step reads one
/// whole code lower across the frame and swamps what the tests measure at edges.
const SKY_GREY: f32 = 0.5029;

/// A renderer and its frames, drawing into one target.
struct Frames {
    renderer: Renderer,
    graph: GraphExecutor,
    packets: FramePacketRing,
    target: wgpu::Texture,
    sky: SkyGradient,
    /// Where the bodies and the stars are, and what the sky draws of them (M1 W2): by default
    /// the gradient alone.
    layers: Option<(Celestial, SkyLayers)>,
    /// The instances each frame lists as characters.
    characters: Vec<InstanceId>,
    character_opacity: f32,
    /// The effects each frame draws, and depth of field's focus, which post draws with (M6 F6's test).
    sprites: Vec<VfxSprite>,
    focus: Option<Focus>,
}

impl Frames {
    fn new(gpu: &GpuContext, settings: RenderSettings, size: (u32, u32)) -> Self {
        let mut graph = GraphExecutor::new();
        graph.set_report(true);
        Self {
            renderer: Renderer::new(gpu, FORMAT, settings).expect("renderer"),
            graph,
            packets: FramePacketRing::new(),
            target: target(gpu, size),
            sky: SkyGradient {
                zenith: Vec3::splat(SKY_GREY),
                horizon: Vec3::splat(SKY_GREY),
                ground: Vec3::splat(SKY_GREY),
            },
            layers: None,
            characters: Vec::new(),
            character_opacity: 1.0,
            sprites: Vec::new(),
            focus: None,
        }
    }

    fn taa(gpu: &GpuContext, size: (u32, u32)) -> Self {
        Self::new(gpu, taa_settings(), size)
    }

    fn msaa(gpu: &GpuContext, size: (u32, u32)) -> Self {
        Self::new(gpu, RenderSettings::default(), size)
    }

    fn size(&self) -> (u32, u32) {
        (self.target.width(), self.target.height())
    }

    fn report(&self) -> &GraphReport {
        self.graph.report().expect("the report is on")
    }

    /// Draws one frame from `view` with the `changed` instances, reading `reads` back, and
    /// returns the target's pixels. Fails on a validation error.
    fn frame(
        &mut self,
        gpu: &GpuContext,
        view: ViewData,
        changed: &[MeshInstance],
        reads: &[Read<'_>],
    ) -> Vec<[u8; 4]> {
        self.record_frame(gpu, view, changed, reads);
        read_back(gpu, &self.target)
    }

    /// Runs the same frame and waits for completion when its color pixels are unobserved.
    fn complete(&mut self, gpu: &GpuContext, view: ViewData, changed: &[MeshInstance], reads: &[Read<'_>]) {
        self.record_frame(gpu, view, changed, reads);
        gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("frame complete");
    }

    fn record_frame(
        &mut self,
        gpu: &GpuContext,
        view: ViewData,
        changed: &[MeshInstance],
        reads: &[Read<'_>],
    ) {
        let packet = self.packets.begin();
        packet.views.push(view);
        // Along the view, so everything the camera sees is lit.
        packet.sun =
            DirectionalLight { direction: Vec3::new(0.3, -0.2, -1.0), color: Vec3::ONE, intensity: 1.0 };
        packet.sky = self.sky;
        if let Some((celestial, layers)) = self.layers {
            packet.celestial = celestial;
            packet.sky_layers = layers;
        }
        packet.post = passthrough();
        if let Some(focus) = self.focus {
            packet.post.focus = focus;
        }
        packet.vfx.sprites.extend_from_slice(&self.sprites);
        packet.instances.changed.extend_from_slice(changed);
        let lighting = CharacterLighting::unstyled(packet.sun);
        packet.characters.extend(self.characters.iter().map(|&id| CharacterInstance {
            id,
            lighting,
            face: CharacterFace::default(),
            body: CharacterBody::default(),
            opacity: self.character_opacity,
            drive: MaterialDrive::NONE,
        }));

        let scope = gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        self.renderer.prepare(gpu, self.packets.current());
        let target_view = self.target.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &target_view);
        let targets = self.renderer.record(&mut graph, target).expect("a view and a target");
        let reads: Vec<(TextureId, &Readback)> = reads
            .iter()
            .map(|(pick, readback)| (pick(&targets).expect("present this frame"), *readback))
            .collect();
        if !reads.is_empty() {
            let mut pass = graph.add_pass("read back").side_effect();
            for (texture, _) in &reads {
                pass = pass.read(*texture);
            }
            pass.record(move |ctx| {
                for (texture, readback) in reads {
                    readback.copy(ctx.encoder, ctx.texture(texture));
                }
            });
        }
        self.graph.execute(gpu, graph).expect("a valid graph");
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
    }

    /// Resizes the target, as a window resize does.
    fn resize(&mut self, gpu: &GpuContext, size: (u32, u32)) {
        self.target = target(gpu, size);
    }
}

/// A buffer a texture is copied into, row by row.
struct Readback {
    buffer: wgpu::Buffer,
    size: (u32, u32),
    texel: u32,
    padded: u32,
}

impl Readback {
    fn new(gpu: &GpuContext, size: (u32, u32), texel: u32) -> Self {
        let padded = (size.0 * texel).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(padded * size.1),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { buffer, size, texel, padded }
    }

    fn copy(&self, encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture) {
        let aspect = if texture.format().is_depth_stencil_format() {
            wgpu::TextureAspect::DepthOnly
        } else {
            wgpu::TextureAspect::All
        };
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { aspect, ..texture.as_image_copy() },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.padded),
                    rows_per_image: Some(self.size.1),
                },
            },
            texture.size(),
        );
    }

    /// Each texel's bytes, rows top to bottom.
    fn texels<const N: usize>(&self, gpu: &GpuContext) -> Vec<[u8; N]> {
        assert_eq!(self.texel as usize, N);
        self.buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let texels = {
            let mapped = self.buffer.get_mapped_range(..).expect("mapped");
            let mut texels = Vec::with_capacity((self.size.0 * self.size.1) as usize);
            for row in mapped.chunks_exact(self.padded as usize) {
                texels.extend_from_slice(row[..(self.size.0 * self.texel) as usize].as_chunks::<N>().0);
            }
            texels
        };
        self.buffer.unmap();
        texels
    }
}

fn read_back(gpu: &GpuContext, texture: &wgpu::Texture) -> Vec<[u8; 4]> {
    let readback = Readback::new(gpu, (texture.width(), texture.height()), 4);
    let mut encoder = gpu.device().create_command_encoder(&Default::default());
    readback.copy(&mut encoder, texture);
    gpu.queue().submit([encoder.finish()]);
    readback.texels::<4>(gpu)
}

/// An `Rg16Float` texel's two values.
fn rg16f(texel: &[u8]) -> [f32; 2] {
    [u16::from_le_bytes([texel[0], texel[1]]), u16::from_le_bytes([texel[2], texel[3]])]
        .map(|bits| half::f16::from_bits(bits).to_f32())
}

#[test]
fn velocity_readback_preserves_nan_and_infinity() {
    let [x, y] = rg16f(&[1, 0x7c, 0, 0xfc]);
    assert!(x.is_nan());
    assert_eq!(y, f32::NEG_INFINITY);
}

fn depth(texel: &[u8]) -> f32 {
    f32::from_le_bytes([texel[0], texel[1], texel[2], texel[3]])
}

/// Writes `pixels` as `<name>.png` into `SAPPHIRE_TAA_DUMP`, if set.
fn dump(name: &str, (width, height): (u32, u32), pixels: &[[u8; 4]]) {
    let Some(dir) = std::env::var_os("SAPPHIRE_TAA_DUMP") else { return };
    let path = std::path::Path::new(&dir).join(format!("{name}.png"));
    let file = std::io::BufWriter::new(std::fs::File::create(&path).expect("create"));
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("header");
    writer.write_image_data(pixels.as_flattened()).expect("write");
}

/// How two images differ: the mean and 99th percentile of each pixel's largest channel
/// difference in 8-bit steps, and the count of pixels over `threshold`.
#[derive(Debug)]
struct Difference {
    mean: f64,
    p99: u8,
    over: usize,
}

impl Difference {
    /// Each metric may reach its maximum on a different frame.
    fn include(&mut self, other: Self) {
        self.mean = self.mean.max(other.mean);
        self.p99 = self.p99.max(other.p99);
        self.over = self.over.max(other.over);
    }
}

#[test]
fn temporal_worst_metrics_survive_crossed_maxima() {
    let mut worst = Difference { mean: 0.2, p99: 8, over: 1 };
    worst.include(Difference { mean: 0.01, p99: 2, over: 50 });
    worst.include(Difference { mean: 0.1, p99: 16, over: 2 });
    assert_eq!((worst.mean, worst.p99, worst.over), (0.2, 16, 50));
}

fn difference(a: &[[u8; 4]], b: &[[u8; 4]], threshold: u8) -> Difference {
    assert_eq!(a.len(), b.len());
    assert!(!a.is_empty());
    let mut counts = [0usize; 256];
    let mut sum = 0u64;
    let mut over = 0;
    for (a, b) in a.iter().zip(b) {
        let d = (0..3).map(|c| a[c].abs_diff(b[c])).max().expect("three color channels");
        counts[usize::from(d)] += 1;
        sum += u64::from(d);
        over += usize::from(d > threshold);
    }
    let rank = a.len() * 99 / 100;
    let mut seen = 0;
    let p99 = counts
        .iter()
        .position(|count| {
            seen += count;
            seen > rank
        })
        .expect("the percentile is within the image") as u8;
    Difference { mean: sum as f64 / a.len() as f64, p99, over }
}

#[test]
fn temporal_difference_matches_sorted_pixel_errors() {
    // Uneven lengths exercise percentile boundaries; alpha must remain irrelevant to RGB.
    for length in [1, 2, 99, 100, 101, 1024] {
        let a: Vec<_> = (0..length).map(|i| [(i % 256) as u8, 32, 200, 0]).collect();
        let b: Vec<_> = (0..length).map(|i| [17, (i * 73 % 256) as u8, 0, 255]).collect();
        let mut sorted: Vec<_> = a
            .iter()
            .zip(&b)
            .map(|(a, b)| a[..3].iter().zip(&b[..3]).map(|(a, b)| a.abs_diff(*b)).max().expect("RGB"))
            .collect();
        sorted.sort_unstable();
        for threshold in [0, 32, 200, 255] {
            let actual = difference(&a, &b, threshold);
            assert_eq!(actual.mean, sorted.iter().map(|&d| f64::from(d)).sum::<f64>() / length as f64);
            assert_eq!(actual.p99, sorted[length * 99 / 100]);
            assert_eq!(actual.over, sorted.iter().filter(|&&d| d > threshold).count());
        }
    }
}

/// Pixels within `radius` of an edge of `reference`: where its neighborhood spans more than
/// `contrast` steps. Antialiasing differs there; ghosts and lag show outside it.
fn edge_zone(reference: &[[u8; 4]], (width, height): (u32, u32), radius: i32) -> Vec<bool> {
    const CONTRAST: u8 = 24;
    let at = |x: i32, y: i32| {
        reference[(y.clamp(0, height as i32 - 1) * width as i32 + x.clamp(0, width as i32 - 1)) as usize]
    };
    (0..height as i32)
        .flat_map(|y| (0..width as i32).map(move |x| (x, y)))
        .map(|(x, y)| {
            let center = at(x, y);
            (-radius..=radius).any(|dy| {
                (-radius..=radius)
                    .any(|dx| (0..3).any(|c| at(x + dx, y + dy)[c].abs_diff(center[c]) > CONTRAST))
            })
        })
        .collect()
}

/// The largest difference between `a` and `b` outside `zone`, and how many pixels there differ
/// by more than `threshold`.
fn outside(a: &[[u8; 4]], b: &[[u8; 4]], zone: &[bool], threshold: u8) -> (u8, usize) {
    let differences = a
        .iter()
        .zip(b)
        .zip(zone)
        .filter(|(_, edge)| !**edge)
        .map(|((a, b), _)| (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0));
    differences.fold((0, 0), |(max, over), d| (max.max(d), over + usize::from(d > threshold)))
}

fn linear_to_srgb(value: f32) -> u8 {
    (sapphire_math::color::linear_to_srgb(value) * 255.0).round() as u8
}

/// `pixels` of a target `factor` times `size` in each direction, averaged down to `size` in
/// linear light: with 4× MSAA and a factor of 4, 64 samples a pixel.
fn downsample(pixels: &[[u8; 4]], (width, height): (u32, u32), factor: u32) -> Vec<[u8; 4]> {
    let wide = (width * factor) as usize;
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| {
            let mut sum = [0.0f32; 3];
            for sy in 0..factor {
                for sx in 0..factor {
                    let p = pixels[((y * factor + sy) as usize) * wide + (x * factor + sx) as usize];
                    for c in 0..3 {
                        sum[c] += srgb_to_linear(p[c]);
                    }
                }
            }
            let n = (factor * factor) as f32;
            [linear_to_srgb(sum[0] / n), linear_to_srgb(sum[1] / n), linear_to_srgb(sum[2] / n), 255]
        })
        .collect()
}

fn translate(x: f32, y: f32, scale: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, 0.0)) * Mat4::from_scale(Vec3::splat(scale))
}

#[test]
#[ignore = "needs a GPU"]
fn the_projection_moves_by_the_jitter_sequence() {
    let gpu = gpu();
    let size = (200, 120);
    let mut frames = Frames::taa(&gpu, size);
    // One world unit per 60 pixels at z = 0: a rectangle covering everything left of x = 100.3
    // and above y = 60.3 in pixels.
    let pixels_per_unit = 60.0;
    let edge = |pixels: f32, half: f32| (pixels - half) / pixels_per_unit;
    let right = edge(100.3, 100.0);
    let bottom = -edge(60.3, 60.0);
    let quad =
        upload(&mut frames.renderer, &rectangles(&[[[-10.0, bottom], [right, 10.0]]], &flat([1.0; 3], 0.0)));
    let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
    let readback = Readback::new(&gpu, size, 4);
    let phases = jitter_phases(size.1, size.1);
    for frame in 0..2 * u64::from(phases) {
        let changed = [instance(0, quad, Mat4::IDENTITY)];
        frames.complete(
            &gpu,
            view,
            if frame == 0 { &changed } else { &[] },
            &[(|t| Some(t.depth), &readback)],
        );
        let texels = readback.texels::<4>(&gpu);
        let covered = |x: u32, y: u32| depth(&texels[(y * size.0 + x) as usize]) > 0.0;
        // Pixel p samples p + 0.5 - jitter of the unjittered image: x = 100 is covered when
        // 100.5 - jitter < 100.3, row 60 when 60.5 - jitter < 60.3.
        let [jx, jy] = jitter(frame, phases);
        assert_eq!(covered(100, 30), jx > 0.2, "frame {frame}: x jitter {jx}");
        assert_eq!(covered(99, 30), jx > -0.8, "frame {frame}");
        assert_eq!(covered(30, 60), jy > 0.2, "frame {frame}: y jitter {jy}");
        let stats = frames.renderer.stats().temporal;
        assert_eq!((stats.jitter_index, stats.jitter_phases), ((frame % u64::from(phases)) as u32, phases));
        assert_eq!(stats.jitter(), [jx, jy]);
    }
}

#[test]
#[ignore = "needs a GPU"]
fn velocity_ignores_the_jitter() {
    let gpu = gpu();
    let size = (160, 90);
    let mut frames = Frames::taa(&gpu, size);
    let ball = upload(&mut frames.renderer, &sphere(&flat([0.8; 3], 4.0)));
    let quad = upload(&mut frames.renderer, &rectangles(&[[[-0.3, -0.3], [0.3, 0.3]]], &flat([0.5; 3], 0.0)));
    let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
    let velocity = Readback::new(&gpu, size, 4);
    for frame in 0..10 {
        let changed = [instance(0, ball, translate(-0.5, 0.0, 0.4))];
        frames.complete(&gpu, view, if frame == 0 { &changed } else { &[] }, &[(|t| t.velocity, &velocity)]);
        let texels = velocity.texels::<4>(&gpu);
        // Zero up to the target's smallest step: WARP rounds a few texels to 6e-8, 1e-5 of a pixel.
        assert!(
            texels.iter().flat_map(|texel| rg16f(texel)).all(|axis| axis.abs() < 1e-6),
            "frame {frame}: still geometry moves"
        );
    }
    // A rectangle in the plane z = 0 moving 3 pixels right a frame moves exactly that,
    // whatever the jitter (45 pixels per unit).
    let step = 3.0 / 45.0;
    for frame in 0..10 {
        let at = Mat4::from_translation(Vec3::new(0.5 + step * frame as f32, 0.0, 0.0));
        frames.complete(&gpu, view, &[instance(1, quad, at)], &[(|t| t.velocity, &velocity)]);
        if frame == 0 {
            continue;
        }
        let texels = velocity.texels::<4>(&gpu);
        let center = ((size.1 / 2) * size.0 + size.0 / 2 + 22 + 3 * frame) as usize;
        assert!(texels.iter().flat_map(|texel| rg16f(texel)).all(f32::is_finite));
        let [vx, vy] = rg16f(&texels[center]);
        assert!((vx * size.0 as f32 - 3.0).abs() < 5e-3 && vy.abs() < 1e-6, "frame {frame}: {vx} {vy}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn completing_unobserved_frames_preserves_the_next_image() {
    let gpu = gpu();
    let size = (96, 54);
    let mut read_every_frame = Frames::taa(&gpu, size);
    let mut read_observed_frames = Frames::taa(&gpu, size);
    let mesh = sphere(&flat([0.9, 0.6, 0.3], 5.5));
    let reference_mesh = upload(&mut read_every_frame.renderer, &mesh);
    let observed_mesh = upload(&mut read_observed_frames.renderer, &mesh);
    let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
    for frame in 0..20 {
        let at = translate(frame as f32 * 0.01, 0.0, 0.5);
        let reference = read_every_frame.frame(&gpu, view, &[instance(0, reference_mesh, at)], &[]);
        let changed = [instance(0, observed_mesh, at)];
        if frame % 4 == 3 {
            let observed = read_observed_frames.frame(&gpu, view, &changed, &[]);
            assert_eq!(observed, reference, "frame {frame}");
        } else {
            read_observed_frames.complete(&gpu, view, &changed, &[]);
        }
        let reference = read_every_frame.renderer.stats().temporal;
        let observed = read_observed_frames.renderer.stats().temporal;
        assert_eq!((observed.resets, observed.jitter()), (reference.resets, reference.jitter()));
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_still_scene_converges_to_msaa_and_holds_still() {
    let gpu = gpu();
    let size = (480, 270);
    // An outlined two-tone sphere (the sun from the side splits it) before a comb of bars.
    let material = two_tone([0.9, 0.55, 0.3], 5.5);
    let bars = flat([0.1, 0.15, 0.3], 0.0);
    let draw = |settings: RenderSettings, size: (u32, u32), frames: u32| -> Vec<Vec<[u8; 4]>> {
        let mut renderer = Frames::new(&gpu, settings, size);
        let ball = upload(&mut renderer.renderer, &sphere(&material));
        let comb = upload(&mut renderer.renderer, &comb(9, 0.06, 1.6, &bars));
        let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
        let changed = [
            instance(0, ball, translate(0.0, 0.0, 0.6)),
            instance(1, comb, Mat4::from_translation(Vec3::new(0.0, 0.0, -1.0))),
        ];
        (0..frames)
            .map(|frame| {
                let changed = if frame == 0 { &changed[..] } else { &[] };
                if frame == 0 || frame >= 31 {
                    renderer.frame(&gpu, view, changed, &[])
                } else {
                    renderer.complete(&gpu, view, changed, &[]);
                    Vec::new()
                }
            })
            .collect()
    };
    // The truth: 64 samples a pixel, 4× MSAA at four times the size, averaged down.
    let truth = downsample(&draw(RenderSettings::default(), (size.0 * 4, size.1 * 4), 1)[0], size, 4);
    let msaa = difference(&draw(RenderSettings::default(), size, 1)[0], &truth, 32);
    let taa = draw(taa_settings(), size, 48);
    let first = difference(&taa[0], &truth, 32);
    let converged = difference(&taa[47], &truth, 32);
    dump("still_taa", size, &taa[47]);
    dump("still_truth", size, &truth);
    eprintln!(
        "against 64 samples a pixel: one sample {first:?}, 4× MSAA {msaa:?}, converged TAA {converged:?}"
    );
    // Converged, it is within twice 4× MSAA's distance from the truth (the rest is the filter's
    // shape: a Gaussian against the reference's box), and far closer than one sample. Measured
    // on an M5: one sample 1.25 mean, 2,012 pixels over 32; MSAA 0.32, 193; TAA 0.42, 261.
    assert!(
        converged.mean < msaa.mean * 2.0 && converged.over < msaa.over * 2,
        "{converged:?} against {msaa:?}"
    );
    assert!(converged.mean * 2.0 < first.mean, "{converged:?} against the first frame's {first:?}");
    // After convergence each frame repeats the last within a step or two nearly everywhere: on
    // an M5 the mean change is at most 0.06 steps and at most 127 of 129,600 pixels move by
    // more, where a jitter phase's samples all miss a thin feature's end and its clip box
    // closes on the background.
    let changes: Vec<Difference> =
        (32..48).map(|frame| difference(&taa[frame], &taa[frame - 1], 2)).collect();
    let worst_mean = changes.iter().map(|change| change.mean).fold(0.0, f64::max);
    let worst_over = changes.iter().map(|change| change.over).max().unwrap_or(0);
    eprintln!("frame to frame, converged: mean at most {worst_mean:.3}, at most {worst_over} pixels over 2");
    for (frame, change) in (32..48).zip(&changes) {
        assert!(change.mean < 0.1 && change.over < 260, "frame {frame}: {change:?}");
    }
}

/// Draws a comb of `bars` bars behind a sphere with `taa` and `msaa` alike for `frames`
/// frames, seen by `view(frame)` with the sphere at `ball(frame)`, and returns the last frames.
fn render_both(
    gpu: &GpuContext,
    size: (u32, u32),
    frames: u32,
    (sky, bars): (SkyGradient, u32),
    view: impl Fn(u32) -> CameraData,
    ball: impl Fn(u32) -> Mat4,
) -> (Vec<[u8; 4]>, Vec<[u8; 4]>) {
    let mut taa = Frames::taa(gpu, size);
    let mut msaa = Frames::msaa(gpu, size);
    let sphere_mesh = sphere(&flat([0.5, 0.5, 0.55], 0.0));
    let comb_mesh = comb(bars, 0.84 / bars as f32, 2.0, &flat([0.08, 0.08, 0.1], 0.0));
    let mut last = (Vec::new(), Vec::new());
    for frames_of in [&mut taa, &mut msaa] {
        frames_of.sky = sky;
        let ball_mesh = upload(&mut frames_of.renderer, &sphere_mesh);
        let comb_handle = upload(&mut frames_of.renderer, &comb_mesh);
        let mut pixels = Vec::new();
        for frame in 0..frames {
            let view = ViewData::new(view(frame));
            let comb_at = Mat4::from_translation(Vec3::new(0.0, 0.0, -0.5));
            let changed = [instance(0, ball_mesh, ball(frame)), instance(1, comb_handle, comb_at)];
            if frame + 1 == frames {
                pixels = frames_of.frame(gpu, view, &changed, &[]);
            } else {
                frames_of.complete(gpu, view, &changed, &[]);
            }
        }
        if last.0.is_empty() {
            last.0 = pixels;
        } else {
            last.1 = pixels;
        }
    }
    last
}

#[test]
#[ignore = "needs a GPU"]
fn camera_motion_reprojects_geometry_and_the_sky() {
    let gpu = gpu();
    let size = (480, 270);
    // A sky that darkens steeply above the horizon, so a sky that isn't reprojected from depth
    // lags visibly behind a turning camera.
    let sky = SkyGradient {
        zenith: Vec3::new(0.02, 0.05, 0.3),
        horizon: Vec3::splat(0.9),
        ground: Vec3::splat(0.6),
    };
    // The camera slides across the comb, so the bars move against the sky (parallax), while it
    // turns right and tilts up, so the sky moves as well: about 2.5 and 1.5 pixels a frame.
    let view = |frame: u32| {
        let t = frame as f32;
        let eye = Vec3::new(t * 1.5 / 135.0, 0.2, 3.7);
        let (yaw, pitch) = (-t * 0.003, -0.05 + t * 0.0018);
        let forward = Vec3::new(yaw.sin() * pitch.cos(), pitch.sin(), -yaw.cos() * pitch.cos());
        let fov = 30f32.to_radians();
        CameraData::look_at(eye, eye + forward, Vec3::Y, fov, size.0 as f32 / size.1 as f32, 0.05)
    };
    let (taa, msaa) = render_both(&gpu, size, 24, (sky, 24), view, |_| translate(0.0, 0.3, 0.25));
    dump("camera_taa", size, &taa);
    dump("camera_msaa", size, &msaa);
    let edges = edge_zone(&msaa, size, 1);
    let (worst, over) = outside(&taa, &msaa, &edges, 12);
    let overall = difference(&taa, &msaa, 48);
    eprintln!("camera motion: away from edges max {worst}, {over} over 12; overall {overall:?}");
    // Only the edges' antialiasing differs, softer in motion: no bar ghosts behind the pan. With
    // velocity ignored, 6,050 pixels differed by more than 48 and the 99th percentile by 99.
    assert!(over < 100 && worst < 32, "{over} pixels away from edges differ, by up to {worst}");
    assert!(overall.over < 2000 && overall.p99 < 64, "{overall:?}");
}

#[test]
#[ignore = "needs a GPU"]
fn outlines_keep_their_place_and_darkness_in_motion() {
    let gpu = gpu();
    let size = (960, 540);
    // The default outline, 5.5 px at 1080 rows: 2.75 px here, most of it beyond what a 3 × 3
    // velocity dilation reaches from the silhouette. The hull draws its silhouette's velocity
    // (M1 P1), so the whole line reprojects with the sphere.
    let material = flat([0.9, 0.6, 0.3], 5.5);
    let speed = 4.5 / 270.0;
    let mut taa_frames = Frames::new(&gpu, taa_settings(), size);
    let mut msaa_frames = Frames::new(&gpu, RenderSettings::default(), size);
    let taa_ball = upload(&mut taa_frames.renderer, &sphere(&material));
    let msaa_ball = upload(&mut msaa_frames.renderer, &sphere(&material));
    let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
    // Along the middle row, each edge's outline: its total darkness (against the sky's and the
    // sphere's own brightness, both well above it) and where its darkness centers.
    let row = (size.1 / 2 * size.0) as usize;
    let edge = |pixels: &[[u8; 4]], range: std::ops::Range<usize>| {
        let dark: Vec<(usize, f32)> =
            range.map(|x| (x, (1.0 - f32::from(pixels[row + x][1]) / 188.0).clamp(0.0, 1.0))).collect();
        let total: f32 = dark.iter().map(|(_, d)| d).sum();
        let center = dark.iter().map(|(x, d)| *x as f32 * d).sum::<f32>() / total.max(1e-6);
        (total, center)
    };
    // A single frame's outline depends on where its jitter phase and the sphere's sub-pixel
    // position put the hull's samples, so each side is averaged over one jitter cycle (8
    // frames) after 16 to settle: TAA's darkness, 4× MSAA's, and how far TAA's center is from
    // MSAA's.
    let mut sides = [(0.0f32, 0.0f32, 0.0f32); 2];
    for frame in 0..24 {
        let at = translate(-0.6 + speed * frame as f32, 0.0, 0.5);
        if frame < 16 {
            taa_frames.complete(&gpu, view, &[instance(0, taa_ball, at)], &[]);
            msaa_frames.complete(&gpu, view, &[instance(0, msaa_ball, at)], &[]);
            continue;
        }
        let taa = taa_frames.frame(&gpu, view, &[instance(0, taa_ball, at)], &[]);
        let msaa = msaa_frames.frame(&gpu, view, &[instance(0, msaa_ball, at)], &[]);
        dump("outline_taa", size, &taa);
        dump("outline_msaa", size, &msaa);
        let center = (size.0 as f32 / 2.0 + (-0.6 + speed * frame as f32) * 270.0) as usize;
        let ranges = [center - 160..center - 120, center + 120..center + 160];
        for (side, range) in sides.iter_mut().zip(ranges) {
            let ((taa_total, taa_center), (msaa_total, msaa_center)) =
                (edge(&taa, range.clone()), edge(&msaa, range));
            side.0 += taa_total / 8.0;
            side.1 += msaa_total / 8.0;
            side.2 += (taa_center - msaa_center) / 8.0;
        }
    }
    for (name, (taa_total, msaa_total, offset)) in ["trailing", "leading"].into_iter().zip(sides) {
        eprintln!(
            "{name}: darkness {taa_total:.2} against 4× MSAA's {msaa_total:.2}, {offset:+.2} px from its center"
        );
        assert!(
            taa_total > msaa_total * 0.8 && taa_total < msaa_total * 1.25,
            "{name}: {taa_total} against {msaa_total}"
        );
        assert!(offset.abs() < 1.0, "{name}: {offset} px off");
    }
}

/// Moving lines leave no trail (M1 P1): a character moving 4.5 px a frame under a still camera,
/// and a still one under a camera panning as fast, match 4× MSAA away from its edges after 24
/// frames. A line pixel tries other reprojections than its hull's motion and keeps the one whose
/// history matches best; a wrong pick would leave the line behind.
#[test]
#[ignore = "needs a GPU"]
fn moving_lines_leave_no_trail() {
    let gpu = gpu();
    let size = (960, 540);
    let mesh = character_sphere(&flat([0.9, 0.6, 0.3], 5.5));
    // 270 px a world unit in the plane z = 0.
    let step = 4.5 / 270.0;
    let moving =
        |frame: u32| (camera(size, Vec3::ZERO, 2.0), translate(-0.6 + step * frame as f32, 0.0, 0.5));
    let panning =
        |frame: u32| (camera(size, Vec3::new(-step * frame as f32, 0.0, 0.0), 2.0), translate(0.3, 0.0, 0.5));
    type Scene<'a> = &'a dyn Fn(u32) -> (CameraData, Mat4);
    let scenes: [(&str, Scene<'_>); 2] = [("moving", &moving), ("panning", &panning)];
    for (name, scene) in scenes {
        let mut taa = Frames::taa(&gpu, size);
        let mut msaa = Frames::msaa(&gpu, size);
        let (taa_ball, msaa_ball) = (upload(&mut taa.renderer, &mesh), upload(&mut msaa.renderer, &mesh));
        let (mut taa_pixels, mut msaa_pixels) = (Vec::new(), Vec::new());
        for frame in 0..24 {
            let (view, at) = scene(frame);
            if frame == 23 {
                taa_pixels = taa.frame(&gpu, ViewData::new(view), &[instance(0, taa_ball, at)], &[]);
                msaa_pixels = msaa.frame(&gpu, ViewData::new(view), &[instance(0, msaa_ball, at)], &[]);
            } else {
                taa.complete(&gpu, ViewData::new(view), &[instance(0, taa_ball, at)], &[]);
                msaa.complete(&gpu, ViewData::new(view), &[instance(0, msaa_ball, at)], &[]);
            }
        }
        dump(&format!("trail_{name}_taa"), size, &taa_pixels);
        dump(&format!("trail_{name}_msaa"), size, &msaa_pixels);
        let edges = edge_zone(&msaa_pixels, size, 2);
        let (worst, over) = outside(&taa_pixels, &msaa_pixels, &edges, 12);
        eprintln!("{name}: away from 4× MSAA's edges max {worst}, {over} pixels over 12");
        assert!(over < 20 && worst < 32, "{name}: {over} pixels away from edges differ, by up to {worst}");
    }
}

/// The measurement arm's separate outputs (M6 F6), which keep the responsive mask as a texture: the resolve's
/// arm, so TAAU's under every upscaler.
fn separate_outputs() -> RenderSettings {
    RenderSettings {
        resolve_outputs: ResolveOutputs::Separate,
        temporal_upscaler: TemporalUpscaler::Taau,
        ..taa_settings()
    }
}

/// The responsive mask holds each pixel's reactivity (M1 P1): characters' (half the moving cap,
/// 128) where a character is the nearest surface, lines' (all of it, 255) where an outline hull
/// is, and nothing elsewhere: behind a wall, on other geometry and on the sky. Read from the
/// measurement arm's mask pass, whose values the shipping resolve works out inline (M6 F6: the
/// two draw the same frames, `the_resolve_outputs_draw_the_same_frames_inline_and_separate`).
#[test]
#[ignore = "needs a GPU"]
fn the_responsive_mask_marks_visible_characters_and_lines() {
    let gpu = gpu();
    let size = (240, 135);
    let mut frames = Frames::new(&gpu, separate_outputs(), size);
    let material = flat([0.8; 3], 0.0);
    let character = upload(&mut frames.renderer, &character_sphere(&material));
    frames.characters.push(InstanceId(0));
    let ball = upload(&mut frames.renderer, &sphere(&material));
    let outlined = upload(&mut frames.renderer, &sphere(&flat([0.8; 3], 40.0)));
    let wall = upload(&mut frames.renderer, &rectangles(&[[[-0.6, -1.0], [-0.45, 1.0]]], &material));
    let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
    let mask = Readback::new(&gpu, size, 1);
    let changed = [
        instance(0, character, translate(-0.5, 0.0, 0.35)),
        instance(1, ball, translate(0.5, 0.0, 0.35)),
        // In front of the character's middle.
        instance(2, wall, Mat4::from_translation(Vec3::new(0.0, 0.0, 0.5))),
        // Above the static sphere, its line a few pixels wide.
        instance(3, outlined, translate(0.5, 0.6, 0.2)),
    ];
    frames.complete(&gpu, view, &changed, &[(|t| t.responsive, &mask)]);
    let texels = mask.texels::<1>(&gpu);
    let at = |x: f32, y: f32| {
        let pixel = (size.0 as f32 / 2.0 + x * 67.5, size.1 as f32 / 2.0 - y * 67.5);
        texels[pixel.1 as usize * size.0 as usize + pixel.0 as usize][0]
    };
    // In perspective the wall, nearer the camera, covers x ∈ [-0.69, -0.52] on screen, and the
    // character x ∈ [-0.89, -0.13].
    assert_eq!(at(-0.8, 0.0), 128, "the character, left of the wall");
    assert_eq!(at(-0.35, 0.1), 128, "the character, right of it");
    assert_eq!(at(-0.6, 0.0), 0, "behind the wall");
    assert_eq!(at(0.5, 0.0), 0, "a static sphere");
    assert_eq!(at(0.0, 0.5), 0, "the sky");
    // The outlined sphere's silhouette lies about 0.2 units from its middle on screen; its line
    // just outside it.
    assert_eq!(at(0.5, 0.6), 0, "the outlined sphere");
    assert_eq!(at(0.5 + 0.23, 0.6), 255, "its line");
    let count = |value: u8| texels.iter().filter(|texel| texel[0] == value).count();
    let (characters, lines) = (count(128), count(255));
    assert!(texels.iter().all(|texel| [0, 128, 255].contains(&texel[0])));
    assert!(characters > 1000 && lines > 100, "{characters} character and {lines} line pixels");
}

/// M6 F6: the shipping resolve, which works the responsive mask out inline and writes a display
/// frame for the effects after it, draws every frame to the byte as the frame before F6 does (the
/// measurement arm: the mask's pass, and the effects over a copy), on Desktop-High's and
/// Desktop-Low's settings, with depth of field off and on: a moving character with its lines, a
/// still sphere with its, a wall half hiding them, and effects over all of it on every frame but
/// the first, so the resolve's path changes under a running history. Only the arm runs the mask's
/// pass and draws into a copy; the shipping frame writes the display frame on effect frames
/// without depth of field, and neither otherwise.
#[test]
#[ignore = "needs a GPU"]
fn the_resolve_outputs_draw_the_same_frames_inline_and_separate() {
    let gpu = gpu();
    let size = (160, 90);
    let table = TierTable::shipped();
    let sprite = |at: Vec3, color: Vec3| VfxSprite {
        position: at,
        axis: Vec3::ZERO,
        rotation: 0.0,
        half_width: 0.25,
        half_length: 0.25,
        color,
        alpha: 1.0,
        additive: 1.0,
        soft: 0.05,
        shape: VfxShape::SoftDot,
        light: VfxLight::Emissive,
        sheet: None,
    };
    let mut compared = 0;
    for id in [TierId::DesktopHigh, TierId::DesktopLow] {
        for focus in [false, true] {
            let draw = |outputs: ResolveOutputs| {
                let settings = RenderSettings { resolve_outputs: outputs, ..table.get(id).render_settings() };
                let mut frames = Frames::new(&gpu, settings, size);
                let character =
                    upload(&mut frames.renderer, &character_sphere(&two_tone([0.8, 0.5, 0.4], 30.0)));
                let ball = upload(&mut frames.renderer, &sphere(&flat([0.4, 0.6, 0.8], 30.0)));
                let wall = upload(
                    &mut frames.renderer,
                    &rectangles(&[[[-0.1, -1.0], [0.05, 1.0]]], &flat([0.3; 3], 0.0)),
                );
                frames.characters.push(InstanceId(0));
                frames.focus =
                    focus.then_some(Focus { distance: 2.0, sharp: 0.2, near: 0.5, far: 1.0, blur: 0.02 });
                let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
                let mut pixels = Vec::new();
                let mut names = Vec::new();
                for frame in 0..10u8 {
                    let x = -0.6 + 0.07 * f32::from(frame);
                    let changed = [
                        instance(0, character, translate(x, 0.05 * f32::from(frame % 3), 0.35)),
                        instance(1, ball, translate(0.5, 0.2, 0.3)),
                        instance(2, wall, Mat4::from_translation(Vec3::new(0.0, 0.0, 0.6))),
                    ];
                    frames.sprites = if frame == 0 {
                        Vec::new()
                    } else {
                        vec![
                            sprite(Vec3::new(x, 0.1, 0.8), Vec3::new(0.9, 0.5, 0.2)),
                            sprite(
                                Vec3::new(0.4, -0.3 + 0.03 * f32::from(frame), 0.0),
                                Vec3::new(0.2, 0.4, 0.9),
                            ),
                        ]
                    };
                    pixels.push(frames.frame(&gpu, view, &changed, &[]));
                    let report = frames.report();
                    let ran = |name: &str| report.running().any(|pass| pass.name == name);
                    let made = |name: &str| {
                        report.textures.iter().any(|texture| texture.name == name && texture.slot.is_some())
                    };
                    names.push([
                        ran("responsive mask"),
                        made("responsive mask"),
                        made("vfx color"),
                        made("display"),
                        ran("vfx"),
                    ]);
                }
                assert_eq!(frames.renderer.stats().post.focus, focus, "{id}: depth of field drew");
                (pixels, names)
            };
            let (inline, inline_passes) = draw(ResolveOutputs::Inline);
            let (separate, separate_passes) = draw(ResolveOutputs::Separate);
            for (frame, (a, b)) in inline.iter().zip(&separate).enumerate() {
                let differ = a.iter().zip(b).filter(|(a, b)| a != b).count();
                assert_eq!(differ, 0, "{id}, focus {focus}, frame {frame}: {differ} pixels differ");
                let effects = frame > 0;
                // Mask pass, mask texture, copy, display frame, effects pass.
                assert_eq!(
                    separate_passes[frame],
                    [true, true, effects, false, effects],
                    "{id} {focus} {frame}"
                );
                assert_eq!(
                    inline_passes[frame],
                    [false, false, false, effects && !focus, effects],
                    "{id} {focus} {frame}"
                );
                compared += 1;
            }
        }
    }
    assert_eq!(compared, 40);
}

#[test]
#[ignore = "needs a GPU"]
fn a_nearer_two_sided_surface_replaces_a_fading_surfaces_mask() {
    use sapphire_assets::material::AlphaMode;

    let gpu = gpu();
    let size = (160, 90);
    let mut frames = Frames::new(&gpu, separate_outputs(), size);
    frames.character_opacity = 0.5;
    let rear = upload(&mut frames.renderer, &character_sphere(&flat([0.8; 3], 0.0)));
    frames.characters.push(InstanceId(0));
    let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
    let mask = Readback::new(&gpu, size, 1);
    let responsive = Readback::new(&gpu, size, 1);
    let reads: [Read<'_>; 2] = [(|t| Some(t.outlines), &mask), (|t| t.responsive, &responsive)];
    frames.complete(&gpu, view, &[instance(0, rear, Mat4::from_scale(Vec3::splat(0.4)))], &reads);
    assert!(
        mask.texels::<1>(&gpu).iter().filter(|texel| texel[0] != 0).count() > 100,
        "the fading rear surface writes its code"
    );

    let front_material = AnimeCharacterMaterial { double_sided: true, ..flat([0.4, 0.6, 0.8], 0.0) };
    let front = upload(&mut frames.renderer, &rectangles(&[[[-3.0, -3.0], [3.0, 3.0]]], &front_material));
    frames.complete(&gpu, view, &[instance(1, front, Mat4::from_translation(Vec3::Z))], &reads);
    assert!(
        mask.texels::<1>(&gpu).iter().all(|texel| texel[0] == 0),
        "the nearest ordinary surface clears the rear code"
    );
    assert!(
        responsive.texels::<1>(&gpu).iter().all(|texel| texel[0] == 0),
        "the resolve sees ordinary geometry"
    );

    let cut_material = AnimeCharacterMaterial {
        alpha: AlphaMode::Mask { cutoff: 0.5 },
        base_color: [0.4, 0.6, 0.8, 0.0],
        ..front_material
    };
    let cut = upload(&mut frames.renderer, &rectangles(&[[[-3.0, -3.0], [3.0, 3.0]]], &cut_material));
    frames.complete(&gpu, view, &[instance(1, cut, Mat4::from_translation(Vec3::Z))], &reads);
    assert!(
        mask.texels::<1>(&gpu).iter().filter(|texel| texel[0] != 0).count() > 100,
        "cut-out pixels retain the rear surface's provenance"
    );
}

#[test]
#[ignore = "needs a GPU"]
fn upsampling_restores_the_detail_a_bilinear_upscale_loses() {
    let gpu = gpu();
    let size = (480, 270);
    let material = two_tone([0.9, 0.55, 0.3], 5.5);
    let bars = flat([0.1, 0.15, 0.3], 0.0);
    let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
    let draw = |settings: RenderSettings, scale: f32, frames: u32| {
        let mut renderer = Frames::new(&gpu, settings, size);
        let meshes = [
            upload(&mut renderer.renderer, &sphere(&material)),
            upload(&mut renderer.renderer, &comb(9, 0.06, 1.6, &bars)),
        ];
        renderer.renderer.set_render_scale(scale);
        let changed = [
            instance(0, meshes[0], translate(0.0, 0.0, 0.6)),
            instance(1, meshes[1], Mat4::from_translation(Vec3::new(0.0, 0.0, -1.0))),
        ];
        let mut pixels = Vec::new();
        for frame in 0..frames {
            let changed = if frame == 0 { &changed[..] } else { &[] };
            if frame + 1 == frames {
                pixels = renderer.frame(&gpu, view, changed, &[]);
            } else {
                renderer.complete(&gpu, view, changed, &[]);
            }
        }
        (pixels, renderer)
    };
    let (native, _) = draw(RenderSettings::default(), 1.0, 1);
    for scale in [2.0 / 3.0, 0.5] {
        let (upsampled, frames) = draw(taa_settings(), scale, 48);
        let (bilinear, _) = draw(RenderSettings::default(), scale, 1);
        // The scene renders at the scale; the resolve writes the target's size.
        let scene = scaled_size(size, scale);
        let texture = |name: &str| frames.report().textures.iter().find(|t| t.name == name).map(|t| t.size);
        assert_eq!(texture("scene color"), Some(scene));
        let output = if super::metal_fx(&frames.renderer) { "metal fx output" } else { "resolved" };
        assert_eq!(texture(output), Some(size));
        let stats = frames.renderer.stats().temporal;
        assert_eq!((stats.input_size, stats.output_size), (scene, size));
        assert_eq!(stats.jitter_phases, jitter_phases(scene.1, size.1));
        let taa = difference(&upsampled, &native, 32);
        let old = difference(&bilinear, &native, 32);
        eprintln!("scale {scale:.2}: {} {taa:?}, bilinear {old:?}", stats.upscaler.name());
        dump(&format!("upsampled_{}", (scale * 100.0) as u32), size, &upsampled);
        assert!(
            taa.mean < old.mean * 0.6 && taa.over < old.over * 3 / 4,
            "scale {scale}: {taa:?} against {old:?}"
        );
    }
}

#[test]
#[ignore = "needs a GPU"]
fn history_resets_on_start_resize_and_cut_but_not_on_rescale() {
    let gpu = gpu();
    let mut frames = Frames::taa(&gpu, (160, 90));
    let ball = upload(&mut frames.renderer, &sphere(&flat([0.8, 0.4, 0.2], 5.5)));
    let view = ViewData::new(camera(frames.size(), Vec3::ZERO, 2.0));
    let reset = |frames: &Frames| {
        let stats = frames.renderer.stats().temporal;
        (stats.resets, stats.reset)
    };
    frames.complete(&gpu, view, &[instance(0, ball, translate(0.0, 0.0, 0.5))], &[]);
    assert_eq!(reset(&frames), (1, Some(HistoryReset::Start)));
    for _ in 0..4 {
        frames.complete(&gpu, view, &[], &[]);
        assert_eq!(reset(&frames), (1, None));
    }
    // A render-scale change keeps the history: it is at the output's size. MetalFX's scaler is made for one input
    // size, so under it a step (forced here: it runs only with dynamic resolution off) makes it again and resets.
    let metal_fx = super::metal_fx(&frames.renderer);
    frames.renderer.set_render_scale(0.75);
    frames.complete(&gpu, view, &[], &[]);
    let rescaled = u32::from(metal_fx);
    let rescale = metal_fx.then_some(HistoryReset::Rescale);
    assert_eq!(reset(&frames), (1 + rescaled, rescale), "a new render scale");
    assert_eq!(frames.renderer.stats().temporal.scaler_remakes, rescaled);
    frames.complete(&gpu, ViewData { cut: true, ..view }, &[], &[]);
    assert_eq!(reset(&frames), (2 + rescaled, Some(HistoryReset::Cut)));
    frames.complete(&gpu, view, &[], &[]);
    assert_eq!(reset(&frames), (2 + rescaled, None), "a cut resets one frame");
    frames.resize(&gpu, (200, 100));
    let view = ViewData::new(camera(frames.size(), Vec3::ZERO, 2.0));
    frames.complete(&gpu, view, &[], &[]);
    assert_eq!(reset(&frames), (3 + rescaled, Some(HistoryReset::Resize)));
    // A resize makes MetalFX's scaler again too, but as the resize's reset, not a step's.
    assert_eq!(frames.renderer.stats().temporal.scaler_remakes, rescaled);
    // A renderer made again (device loss, a tier change) starts over.
    let mut again = Frames::taa(&gpu, (200, 100));
    let ball = upload(&mut again.renderer, &sphere(&flat([0.8, 0.4, 0.2], 5.5)));
    again.complete(&gpu, view, &[instance(0, ball, translate(0.0, 0.0, 0.5))], &[]);
    assert_eq!(reset(&again), (1, Some(HistoryReset::Start)));
}

#[test]
#[ignore = "needs a GPU"]
fn a_scalers_first_reset_survives_a_dropped_graph() {
    let gpu = gpu();
    let size = (320, 180);
    let settings = RenderSettings { temporal_upscaler: TemporalUpscaler::MetalFx, ..taa_settings() };
    let mut frames = Frames::new(&gpu, settings, size);
    let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
    frames.complete(&gpu, view, &[], &[]);
    let metal_fx = super::metal_fx(&frames.renderer);
    frames.renderer.set_render_scale(0.75);
    for _ in 0..2 {
        frames.packets.begin().views.push(view);
        frames.renderer.prepare(&gpu, frames.packets.current());
        let target = frames.target.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        let output = graph.import_texture("target", &target);
        frames.renderer.record(&mut graph, output);
        // Drop without submitting.
    }
    frames.complete(&gpu, view, &[], &[]);
    let stats = frames.renderer.stats().temporal;
    assert_eq!(stats.reset, metal_fx.then_some(HistoryReset::Rescale));
    assert_eq!(stats.scaler_remakes, u32::from(metal_fx));
    frames.complete(&gpu, view, &[], &[]);
    assert_eq!(frames.renderer.stats().temporal.reset, None);
}

#[test]
#[ignore = "needs a GPU"]
fn a_render_scale_step_keeps_the_image_steady() {
    let gpu = gpu();
    let size = (480, 270);
    let mut frames = Frames::taa(&gpu, size);
    let ball = upload(&mut frames.renderer, &sphere(&two_tone([0.9, 0.55, 0.3], 5.5)));
    let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
    frames.complete(&gpu, view, &[instance(0, ball, translate(0.0, 0.0, 0.6))], &[]);
    for _ in 1..39 {
        frames.complete(&gpu, view, &[], &[]);
    }
    let converged = frames.frame(&gpu, view, &[], &[]);
    // Dynamic resolution's step: the next frame stays antialiased instead of starting over.
    frames.renderer.set_render_scale(0.85);
    let stepped = frames.frame(&gpu, view, &[], &[]);
    let step = difference(&stepped, &converged, 32);
    frames.renderer.set_render_scale(1.0);
    let cut = frames.frame(&gpu, ViewData { cut: true, ..view }, &[], &[]);
    let restart = difference(&cut, &converged, 32);
    eprintln!("render-scale step {step:?}, reset {restart:?}");
    if super::metal_fx(&frames.renderer) {
        // MetalFX takes one input size: the forced step made its scaler again, which starts over (it runs only with
        // dynamic resolution off, so no shipped frame steps). The figure is the step's cost, reported, not judged.
        assert_eq!(
            frames.renderer.stats().temporal.scaler_remakes,
            1,
            "the step; the step back is the cut's reset"
        );
        return;
    }
    assert!(step.over * 3 < restart.over && step.mean < 0.5, "{step:?} against a reset's {restart:?}");
}

#[test]
#[ignore = "needs a GPU"]
fn mobile_tiers_keep_msaa_in_tile_memory() {
    let gpu = gpu();
    let table = TierTable::shipped();
    for id in [TierId::MobileHigh, TierId::MobileLow] {
        let mut frames = Frames::new(&gpu, table.get(id).render_settings(), (320, 180));
        let ball = upload(&mut frames.renderer, &character_sphere(&flat([0.8; 3], 5.5)));
        let view = ViewData::new(camera(frames.size(), Vec3::ZERO, 2.0));
        frames.complete(&gpu, view, &[instance(0, ball, translate(0.0, 0.0, 0.5))], &[]);
        let report = frames.report();
        for name in ["msaa color", "depth"] {
            let texture = report.textures.iter().find(|texture| texture.name == name).expect(name);
            let desc = texture.transient.expect("a transient");
            assert_eq!(desc.sample_count, 4, "{id} {name}");
            // Cleared and discarded on tile: memoryless on Metal, lazily allocated on Vulkan.
            assert_eq!(
                desc.usage,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TRANSIENT_ATTACHMENT,
                "{id} {name}"
            );
        }
        let running: Vec<&str> = report.running().map(|pass| pass.name).collect();
        for pass in ["taa", "responsive mask"] {
            assert!(!running.contains(&pass), "{id} runs {pass}: {running:?}");
        }
        // The character prepass runs on every tier: the main pass reads it (M1 C5).
        assert!(running.contains(&"character prepass"), "{id}: {running:?}");
        // The scene prepass runs on a phone only for light shafts' depth (Mobile-High's, on their
        // frames, M6 F3), single-sampled beside the main pass's tile memory, and this frame asks for
        // none. Without a grid, the ambient pass is GTAO's alone, which no phone has.
        assert!(table.get(id).ambient_occlusion.gtao.is_none(), "{id}");
        assert!(!running.contains(&"scene prepass"), "{id}: {running:?}");
        assert!(!running.contains(&"ambient"), "{id}: {running:?}");
        assert!(!frames.renderer.stats().temporal.enabled);
    }
}

#[test]
#[ignore = "needs a GPU"]
fn temporal_aa_runs_at_any_size_scale_and_msaa() {
    let gpu = gpu();
    for msaa in [Msaa::Off, Msaa::X4] {
        let settings = RenderSettings { msaa, temporal: true, ..RenderSettings::default() };
        let mut frames = Frames::new(&gpu, settings, (1, 1));
        let ball = upload(&mut frames.renderer, &character_sphere(&flat([0.8; 3], 5.5)));
        let mut first = true;
        for size in [(1, 1), (17, 1000), (641, 361), (2, 3)] {
            frames.resize(&gpu, size);
            for scale in [1.0, 0.5, 0.25] {
                frames.renderer.set_render_scale(scale);
                let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
                let changed = [instance(0, ball, translate(0.0, 0.0, 0.5))];
                frames.complete(&gpu, view, if first { &changed } else { &[] }, &[]);
                first = false;
            }
        }
    }
}

/// Draws `count` frames of a still sphere and returns the last, the first a camera cut if `cut`.
fn draw_sphere(
    gpu: &GpuContext,
    frames: &mut Frames,
    ball: MeshHandle,
    count: u32,
    cut: bool,
) -> Vec<[u8; 4]> {
    let view = ViewData::new(camera(frames.size(), Vec3::ZERO, 2.0));
    let mut pixels = Vec::new();
    for frame in 0..count {
        let view = ViewData { cut: cut && frame == 0, ..view };
        let changed = [instance(0, ball, translate(0.0, 0.0, 0.5))];
        if frame + 1 == count {
            pixels = frames.frame(gpu, view, &changed, &[]);
        } else {
            frames.complete(gpu, view, &changed, &[]);
        }
    }
    pixels
}

/// Hot reload (M1 A8) rebuilds the responsive mask's and the resolve's pipelines from an edited
/// `temporal.wgsl`, keeps them when an edit doesn't build, and goes back exactly.
#[test]
#[ignore = "needs a GPU"]
fn edited_temporal_shaders_rebuild_its_pipelines() {
    let gpu = gpu();
    let size = (157, 90);
    // The resolve's pipelines: TAAU's under every upscaler (MetalFX's inputs pass is the next test's).
    let settings = RenderSettings { temporal_upscaler: TemporalUpscaler::Taau, ..taa_settings() };
    let mut frames = Frames::new(&gpu, settings, size);
    let ball = upload(&mut frames.renderer, &sphere(&flat([0.9, 0.6, 0.3], 5.5)));
    let middle = (size.1 / 2 * size.0 + size.0 / 2) as usize;
    let before = draw_sphere(&gpu, &mut frames, ball, 8, false);

    // The resolve writes blue instead of what it blended.
    let compiled = ShaderSources::compiled_in();
    let edit = |old: &str, new: &str| {
        let text = compiled.get(ShaderFile::Temporal);
        assert_eq!(text.matches(old).count(), 1, "{old:?}");
        let mut sources = compiled.clone();
        sources.set(ShaderFile::Temporal, text.replace(old, new));
        sources
    };
    let mut blue = edit("vec4<f32>(expand(blended), ", "vec4<f32>(vec3<f32>(0.0, 0.0, 1.0), ");
    // A developer's own compute entry can use another workgroup size.
    let file = ShaderFile::Temporal;
    blue.set(file, format!("{}\n@compute @workgroup_size(1) fn probe() {{}}", blue.get(file)));
    let update = frames.renderer.set_shader_sources(&blue).expect("a valid edit");
    assert_eq!(update, ShaderUpdate { programs: 1, pipelines: 2 });
    // Check both halves of every tile, including the partial last row and column.
    let tinted = draw_sphere(&gpu, &mut frames, ball, 8, false);
    assert_eq!(tinted.len(), (size.0 * size.1) as usize);
    for (i, pixel) in tinted.iter().enumerate() {
        assert!(
            pixel[2] > pixel[0].saturating_add(100) && pixel[2] > pixel[1].saturating_add(100),
            "pixel {i}: {pixel:?}"
        );
    }

    // The previous workgroup shape used the same number of invocations but wrote only one
    // pixel per invocation. Reject it as well as a smaller group, even though both are valid WGSL.
    let mut previous = edit("const GROUP_X = 8u;", "const GROUP_X = 16u;");
    let old_shape = previous.get(file).replace("const GROUP_Y = 16u;", "const GROUP_Y = 8u;");
    previous.set(file, old_shape);
    let error = frames.renderer.set_shader_sources(&previous).unwrap_err();
    assert!(matches!(error, ShaderError::Pipeline { .. }), "{error}");
    let small = edit("const GROUP_X = 8u;", "const GROUP_X = 4u;");
    let error = frames.renderer.set_shader_sources(&small).unwrap_err();
    assert!(matches!(error, ShaderError::Pipeline { .. }), "{error}");
    assert!(frames.renderer.shader_sources() == &blue, "the incompatible edit replaced the resolve");

    // A resolve renamed validates but builds no pipeline: the renderer keeps what it has.
    let renamed = edit("fn cs_temporal_resolve(", "fn cs_renamed(");
    let error = frames.renderer.set_shader_sources(&renamed).unwrap_err();
    assert!(matches!(error, ShaderError::Pipeline { .. }), "{error}");
    assert_eq!(draw_sphere(&gpu, &mut frames, ball, 8, false)[middle], tinted[middle]);

    // Back to the compiled-in resolve: after a cut on the same jitter phase, the frames repeat
    // the first ones exactly.
    let update = frames.renderer.set_shader_sources(&compiled).expect("compiled in");
    assert_eq!(update, ShaderUpdate { programs: 1, pipelines: 2 });
    assert!(draw_sphere(&gpu, &mut frames, ball, 8, true) == before, "the frames differ from the first ones");
}

/// The light in `pixels`, summed in linear RGB.
fn total_light(pixels: &[[u8; 4]]) -> f32 {
    pixels.iter().map(|pixel| (0..3).map(|c| srgb_to_linear(pixel[c])).sum::<f32>()).sum()
}

/// The night sky under temporal AA (M1 W2's stars and moon, which write no velocity and so
/// reproject from depth at infinity). Held still, the stars keep their light from frame to frame
/// under the jitter: no shimmer. With the camera turning, the stars and the moon's disc keep
/// their light and their place against 4× MSAA's: no smears and no trails.
#[test]
#[ignore = "needs a GPU"]
fn stars_and_the_moon_hold_still_and_follow_a_turning_camera() {
    let gpu = gpu();
    let size = (320, 180);
    let fov = 60f32.to_radians();
    let forward = Vec3::new(0.2, 0.6, -1.0).normalize();
    // The moon in view, right of the center.
    let moon = Quat::from_rotation_y(-0.25) * forward;
    let night = (
        Celestial {
            moon: DirectionalLight { direction: -moon, color: Vec3::ONE, intensity: 0.1 },
            ..Celestial::default()
        },
        SkyLayers {
            stars: 1.0,
            moon: SkyDisc { color: Vec3::ONE, intensity: 2.0, glow: Vec3::ZERO, glow_radius: 0.0 },
            ..SkyLayers::default()
        },
    );
    let dark =
        SkyGradient { zenith: Vec3::splat(0.002), horizon: Vec3::splat(0.004), ground: Vec3::splat(0.002) };
    let aspect = size.0 as f32 / size.1 as f32;
    let view = |yaw: f32| {
        let direction = Quat::from_rotation_y(yaw) * forward;
        ViewData::new(CameraData::look_at(Vec3::ZERO, direction, Vec3::Y, fov, aspect, 0.05))
    };
    let mut taa = Frames::taa(&gpu, size);
    let mut msaa = Frames::msaa(&gpu, size);
    for frames in [&mut taa, &mut msaa] {
        frames.sky = dark;
        frames.layers = Some(night);
    }

    // How far `taa` is from `msaa` moved `dx` pixels right: the summed square difference of their
    // linear light, inside a 10-pixel margin. Smallest at the shift that lines their stars up.
    let mismatch = |taa: &[[u8; 4]], msaa: &[[u8; 4]], dx: i32| {
        let light = |pixel: &[u8; 4]| (0..3).map(|c| srgb_to_linear(pixel[c])).sum::<f32>();
        let (width, height) = (size.0 as i32, size.1 as i32);
        let mut sum = 0.0f32;
        for y in 10..height - 10 {
            for x in 10..width - 10 {
                let d = light(&taa[(y * width + x) as usize]) - light(&msaa[(y * width + x + dx) as usize]);
                sum += d * d;
            }
        }
        sum
    };

    // Held still: over two jitter cycles after convergence, the frame's light holds within 1%
    // and pixels change by a step or two at most, at the same light as 4× MSAA's.
    let still_msaa = msaa.frame(&gpu, view(0.0), &[], &[]);
    let reference = total_light(&still_msaa);
    let mut last = Vec::new();
    let (mut lowest, mut highest, mut worst) = (f32::MAX, 0.0f32, Difference { mean: 0.0, p99: 0, over: 0 });
    for frame in 0..40 {
        let pixels = taa.frame(&gpu, view(0.0), &[], &[]);
        if frame >= 24 {
            let light = total_light(&pixels);
            (lowest, highest) = (lowest.min(light), highest.max(light));
            let change = difference(&pixels, &last, 4);
            worst.include(change);
        }
        last = pixels;
    }
    dump("stars_still_taa", size, &last);
    let still_mismatch = mismatch(&last, &still_msaa, 0);
    eprintln!(
        "still: light {lowest:.1}–{highest:.1} against 4× MSAA's {reference:.1}, mismatch {still_mismatch:.0}; \
         frame to frame at worst {worst:?}"
    );
    assert!(reference > 10.0, "a sky of stars and a moon: {reference}");
    assert!(highest / lowest < 1.01, "the light flickers: {lowest} to {highest}");
    assert!((lowest / reference - 1.0).abs() < 0.05, "{lowest} against {reference}");
    assert!(worst.mean < 0.1 && worst.over < 40, "{worst:?}");

    // Turning by 1.3 pixels a frame: the sky's light matches 4× MSAA's within 5%, and its stars
    // sit where MSAA's do, closer than a third of what misplacing them by a pixel costs: no lag,
    // and no smear along the motion (the history's resampling softens them a little: three times
    // the still mismatch on an M5). Without the sky's reprojection the stars lose two thirds of
    // their light.
    let pixel = fov / size.1 as f32;
    let (mut taa_pixels, mut msaa_pixels) = (Vec::new(), Vec::new());
    for frame in 0..24 {
        let at = view(-(frame as f32) * 1.3 * pixel);
        taa_pixels = taa.frame(&gpu, at, &[], &[]);
        msaa_pixels = msaa.frame(&gpu, at, &[], &[]);
    }
    dump("stars_turning_taa", size, &taa_pixels);
    dump("stars_turning_msaa", size, &msaa_pixels);
    let (taa_light, msaa_light) = (total_light(&taa_pixels), total_light(&msaa_pixels));
    let [left, here, right] = [-1, 0, 1].map(|dx| mismatch(&taa_pixels, &msaa_pixels, dx));
    eprintln!(
        "turning: light {taa_light:.1} against 4× MSAA's {msaa_light:.1}; mismatch {here:.0} ({left:.0} a pixel \
         left, {right:.0} right)"
    );
    assert!((taa_light / msaa_light - 1.0).abs() < 0.05, "{taa_light} against {msaa_light}");
    assert!(here * 3.0 < left.min(right), "the stars lag or smear: {left}, {here}, {right}");
}

/// MetalFX's temporal scaler in the resolve's place (M6 W17a), asked for whatever the run's upscaler: where the
/// device has it, the frame draws its inputs pass and scales below wgpu, with no resolve, no history pair and one
/// pipeline of temporal AA's, and its output is the frame's size; elsewhere TAAU runs, and the stats say why.
#[test]
#[ignore = "needs a GPU"]
fn metal_fx_scales_in_the_resolves_place_or_falls_back_to_taau() {
    let gpu = gpu();
    let size = (320, 180);
    let settings = RenderSettings { temporal_upscaler: TemporalUpscaler::MetalFx, ..taa_settings() };
    let mut frames = Frames::new(&gpu, settings, size);
    frames.renderer.set_render_scale(2.0 / 3.0);
    let ball = upload(&mut frames.renderer, &character_sphere(&flat([0.8, 0.4, 0.2], 5.5)));
    let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
    frames.complete(&gpu, view, &[instance(0, ball, translate(0.0, 0.0, 0.5))], &[]);
    frames.complete(&gpu, view, &[], &[]);
    let report = frames.report();
    let running: Vec<&str> = report.running().map(|pass| pass.name).collect();
    let texture = |name: &str| report.textures.iter().find(|t| t.name == name).map(|t| t.size);
    let stats = frames.renderer.stats().temporal;
    if !gpu.caps().metal_fx.temporal {
        assert_eq!(
            (stats.upscaler, stats.fallback),
            (TemporalUpscaler::Taau, Some(UpscalerFallback::NoMetalFx))
        );
        assert!(running.contains(&"taa"), "{running:?}");
        return;
    }
    assert_eq!((stats.upscaler, stats.fallback), (TemporalUpscaler::MetalFx, None));
    for pass in [sapphire_render::temporal::INPUTS_PASS, sapphire_render::temporal::METAL_FX_PASS] {
        assert!(running.contains(&pass), "{pass}: {running:?}");
    }
    for pass in ["taa", "responsive mask"] {
        assert!(!running.contains(&pass), "{pass}: {running:?}");
    }
    assert_eq!(texture("metal fx output"), Some(size));
    assert_eq!(texture("resolved"), None);
    assert_eq!(stats.input_size, scaled_size(size, 2.0 / 3.0));
    assert!(
        stats.scaler.bytes > 0 && stats.scaler.creation > std::time::Duration::ZERO,
        "{:?}",
        stats.scaler
    );
    eprintln!("MetalFX's scaler at {:?} to {size:?}: {:?}", stats.input_size, stats.scaler);
}

/// The first frame after a resize starts clean (M6 W17a: MetalFX's output is made again and cleared, its scaler
/// reset; TAAU's history reset): it differs from a renderer made at that size only where the jitter's phase moves
/// an edge, with nothing of the old size's frame left in it.
#[test]
#[ignore = "needs a GPU"]
fn the_first_frame_after_a_resize_is_clean() {
    let gpu = gpu();
    let material = two_tone([0.9, 0.55, 0.3], 5.5);
    let mut resized = Frames::taa(&gpu, (200, 120));
    let ball = upload(&mut resized.renderer, &sphere(&material));
    let view = ViewData::new(camera(resized.size(), Vec3::new(0.3, 0.0, 0.0), 2.0));
    resized.complete(&gpu, view, &[instance(0, ball, translate(0.0, 0.0, 0.5))], &[]);
    for _ in 0..12 {
        resized.complete(&gpu, view, &[], &[]);
    }
    let size = (320, 180);
    resized.resize(&gpu, size);
    let view = ViewData::new(camera(size, Vec3::ZERO, 2.0));
    let after = resized.frame(&gpu, view, &[], &[]);
    assert_eq!(resized.renderer.stats().temporal.reset, Some(HistoryReset::Resize));
    let mut made = Frames::taa(&gpu, size);
    let ball = upload(&mut made.renderer, &sphere(&material));
    let fresh = made.frame(&gpu, view, &[instance(0, ball, translate(0.0, 0.0, 0.5))], &[]);
    let resize = difference(&after, &fresh, 32);
    eprintln!("the first frame after a resize against a new renderer's first: {resize:?}");
    let pixels = (size.0 * size.1) as usize;
    assert!(resize.mean < 1.0 && resize.over * 100 < pixels, "{resize:?}");
}
