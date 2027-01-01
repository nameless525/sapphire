//! Foliage tests that need a GPU (M1 W6): the wind moving cards in the main pass and the scene
//! prepass alike, as the CPU mirror says, with velocity that follows it; alpha-to-coverage under
//! MSAA where the tiers ask for it and a sharp alpha test elsewhere; shadow casters that cut cards
//! out; the scene prepass cutting cards out exactly as the main pass does; the frame's fog over
//! foliage as over the world (M1 W3); the meshes foliage refuses; the counters; and the weather on it (M6 G4:
//! snow on what faces up, wet darkening, nothing on a bare frame, Mobile-Low's snow alone and the weathered
//! pipelines built where a load declares them). Run with
//! `cargo test -p sapphire_render --test gpu foliage:: -- --ignored`.
//!
//! Scenes have a black sky, no ambient light and post that shows linear values as they are, so a
//! drawn pixel is lit and the sky stays black.

use glam::{Mat4, Vec3};
use half::f16;
use sapphire_assets::AssetId;
use sapphire_assets::material::{
    AlphaMode, AnimeCharacterMaterial, DistanceStylization, EnvironmentMaterial, FoliageGradient,
    FoliageMaterial, FoliagePalette, Material, MaterialDocument, Terminator, Translucency,
    Wind as WindResponse, tint_index,
};
use sapphire_assets::mesh::{
    FoliageVertex, Lod, MaterialSlot, Mesh, MorphDelta, MorphTarget, PositionFormat, Submesh,
    VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags,
};
use sapphire_assets::texture::{Swizzle, Texture, TextureDesc, TextureFormat};
use sapphire_render::foliage::wind_offset;
use sapphire_render::graph::{FrameGraph, GraphExecutor, TextureId};
use sapphire_render::quality::TierTable;
use sapphire_render::snow_press::PressTexel;
use sapphire_render::terrain::{TerrainLook, TerrainSettings, TerrainShape, TerrainTile, TerrainTiles};
use sapphire_render::texture::GpuTexture;
use sapphire_render::{
    AmbientLight, BloomParams, CameraData, CharacterBody, CharacterFace, CharacterInstance,
    CharacterLighting, ColorGrade, DirectionalLight, FieldChunk, FieldImpostor, FieldInstance, FieldKind,
    FieldPreview, FieldSettings, FieldVertex, Fog, FogLayer, FoliageFade, FoliageSettings, FramePacketRing,
    GrassTrailSettings, HeightFog, InstanceId, LightKind, LocalLight, MainDepth, MaterialDrive,
    MaterialHandle, MeshHandle, MeshInstance, Msaa, PostParams, PrepassTargets, RenderError, RenderSettings,
    Renderer, ShadowSettings, SkyGradient, ToneCurve, ViewData, Vignette, Weather, Wind, WindField,
    WindVolume,
};
use sapphire_render::{CoverSurfaceSettings, FoliageWeather, LocalAir};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};
use sapphire_testkit::flashes::{FlashAnalyser, MOST_TRANSITIONS};
use sapphire_testkit::golden::Image;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Image side in pixels.
const SIDE: u32 = 128;
/// The card map's ID, bound to each test's texture.
pub(super) const CARD: &str = "5b0e9c1d-7a2f-4e3b-9c4d-1e2f3a4b5c6d";

fn id(text: &str) -> AssetId {
    text.parse().expect("a valid asset ID")
}

/// Post-processing that shows linear values below about 0.98 as they are.
fn passthrough() -> PostParams {
    PostParams {
        exposure: 0.0,
        bloom: BloomParams { intensity: 0.0, ..BloomParams::default() },
        tone_curve: ToneCurve {
            linear_start: 0.001,
            linear_length: 0.99,
            black_tightness: 1.0,
            ..ToneCurve::default()
        },
        grade_a: ColorGrade::NEUTRAL,
        grade_b: ColorGrade::NEUTRAL,
        grade_blend: 0.0,
        filter_strength: 1.0,
        vignette: Vignette { intensity: 0.0, ..Vignette::default() },
        ..PostParams::default()
    }
}

fn srgb_to_linear(value: u8) -> f32 {
    let c = f32::from(value) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// A flat foliage material: `grey`, lit plainly by the key light (no wrap, a hard terminator),
/// with no canopy occlusion, gradient, translucency or distance fade, and `wind`'s response.
pub(super) fn flat(grey: f32, alpha_cutoff: f32, wind: WindResponse) -> FoliageMaterial {
    FoliageMaterial {
        base_color: [grey, grey, grey, 1.0],
        base_color_map: Some(id(CARD)),
        alpha_cutoff,
        wrap: 0.0,
        terminator_width: 0.0,
        terminator_growth: 0.0,
        shadow_tint: [1.0; 3],
        canopy_occlusion: 0.0,
        translucency: Translucency { strength: 0.0, ..Translucency::default() },
        gradient: FoliageGradient { root: [1.0; 3], tip: [1.0; 3] },
        wind,
        distance: DistanceStylization { start: 0.0, end: 0.0, desaturation: 0.0 },
        ..FoliageMaterial::default()
    }
}

/// No response to the wind.
pub(super) const STILL: WindResponse =
    WindResponse { sway: 0.0, bend: 0.0, flutter: 0.0, flutter_frequency: 1.0 };

fn vertex(position: Vec3, normal: Vec3, uv: [f32; 2]) -> Vertex {
    Vertex {
        position: position.to_array(),
        normal: normal.to_array(),
        outline_normal: normal.to_array(),
        uv,
        color: VERTEX_COLOR_NEUTRAL,
        flags: VertexFlags::NONE,
    }
}

/// A square centered at `center` facing `normal`, `half` from its center to each edge, `u` along
/// `across` and `v` down `normal × across`.
pub(super) fn square(center: Vec3, normal: Vec3, across: Vec3, half: f32) -> (Vec<Vertex>, Vec<u32>) {
    let up = normal.cross(across);
    let corner = |s: f32, t: f32| {
        let uv = [(s + 1.0) * 0.5, (1.0 - t) * 0.5];
        vertex(center + (across * s + up * t) * half, normal, uv)
    };
    (vec![corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)], vec![0, 1, 2, 0, 2, 3])
}

/// A mesh of `parts`, each its own submesh drawing its own material slot, with f32 positions,
/// and `foliage` as every vertex's foliage data when given.
pub(super) fn mesh(parts: Vec<(Vec<Vertex>, Vec<u32>)>, foliage: Option<FoliageVertex>) -> Mesh {
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    let placeholder = Material::from_document(&AnimeCharacterMaterial::default(), &swizzles).expect("valid");
    let (mut vertices, mut indices, mut submeshes, mut slots) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (part, (part_vertices, part_indices)) in parts.into_iter().enumerate() {
        let first = vertices.len() as u32;
        submeshes.push(Submesh {
            first_index: indices.len() as u32,
            index_count: part_indices.len() as u32,
            material: part as u32,
        });
        indices.extend(part_indices.into_iter().map(|index| first + index));
        vertices.extend(part_vertices);
        slots.push(MaterialSlot::embedded(format!("part {part}"), placeholder.clone()));
    }
    let mut mesh = Mesh::from_vertices(&vertices, indices, submeshes, slots, PositionFormat::Float32);
    if let Some(data) = foliage {
        mesh.streams = mesh.streams.clone().with_foliage(&vec![data; vertices.len()]);
    }
    mesh
}

/// Foliage data as the stream stores it: quantized, then read back as the shaders read it.
pub(super) fn stored(data: FoliageVertex) -> FoliageVertex {
    FoliageVertex::decode(data.encode())
}

/// An RGBA16 float texture of linear data, `side` × `side`, per `texel(u, v)` at each texel's
/// center.
fn half_texture(gpu: &GpuContext, side: u32, texel: impl Fn(f32, f32) -> [f32; 4]) -> GpuTexture {
    let texels: Vec<[u16; 4]> = (0..side)
        .flat_map(|y| (0..side).map(move |x| (x, y)))
        .map(|(x, y)| {
            let (u, v) = ((x as f32 + 0.5) / side as f32, (y as f32 + 0.5) / side as f32);
            texel(u, v).map(|c| f16::from_f32(c).to_bits())
        })
        .collect();
    let desc = TextureDesc {
        format: TextureFormat::Rgba16Float,
        width: side,
        height: side,
        mip_level_count: 1,
        swizzle: Swizzle::IDENTITY,
    };
    let bytes: &[u8] = bytemuck::cast_slice(&texels);
    GpuTexture::upload(gpu, &Texture { desc, levels: vec![bytes] }, "card").expect("texture")
}

/// Cooks `document` against the textures it names, bound by ID, as the pipeline would.
fn cook<D: MaterialDocument>(document: &D, textures: &[(&str, &GpuTexture)]) -> Vec<u8> {
    let swizzles: Vec<Swizzle> = document
        .textures()
        .iter()
        .map(|slot| {
            slot.and_then(|asked| textures.iter().find(|(name, _)| id(name) == asked))
                .map_or(Swizzle::IDENTITY, |(_, texture)| texture.swizzle())
        })
        .collect();
    Material::from_document(document, &swizzles).expect("valid").to_cooked().expect("cook").to_vec()
}

/// One rendered frame, as sRGB bytes per pixel.
struct Frame {
    pixels: Vec<[u8; 4]>,
    camera: CameraData,
}

impl Frame {
    fn linear(&self, x: u32, y: u32) -> Vec3 {
        let pixel = self.pixels[(y * SIDE + x) as usize];
        Vec3::new(srgb_to_linear(pixel[0]), srgb_to_linear(pixel[1]), srgb_to_linear(pixel[2]))
    }

    /// Whether anything was drawn at `(x, y)` over the black sky.
    fn drawn(&self, x: u32, y: u32) -> bool {
        self.pixels[(y * SIDE + x) as usize][..3] != [0, 0, 0]
    }

    /// The world-space ray through pixel `(x, y)`'s center: the eye and a unit direction.
    fn rays(&self) -> impl Fn(u32, u32) -> (Vec3, Vec3) + '_ {
        let inverse = (self.camera.proj * self.camera.view).inverse();
        move |x, y| {
            let ndc_x = (x as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0;
            let ndc_y = 1.0 - (y as f32 + 0.5) / SIDE as f32 * 2.0;
            let far = inverse.project_point3(Vec3::new(ndc_x, ndc_y, 0.5));
            (self.camera.position, (far - self.camera.position).normalize())
        }
    }

    /// The pixel `point` projects into.
    fn pixel_of(&self, point: Vec3) -> (u32, u32) {
        let uv = self.uv_of(point);
        ((uv.0 * SIDE as f32) as u32, (uv.1 * SIDE as f32) as u32)
    }

    /// Where `point` projects, in texture coordinates (x right, y down), unjittered.
    fn uv_of(&self, point: Vec3) -> (f32, f32) {
        let ndc = (self.camera.proj * self.camera.view).project_point3(point);
        ((ndc.x + 1.0) * 0.5, (1.0 - ndc.y) * 0.5)
    }

    /// The smallest rectangle of pixels holding every drawn one: `(min x, min y, max x, max y)`.
    fn drawn_bounds(&self) -> (u32, u32, u32, u32) {
        let mut bounds = (SIDE, SIDE, 0, 0);
        for y in 0..SIDE {
            for x in 0..SIDE {
                if self.drawn(x, y) {
                    bounds = (bounds.0.min(x), bounds.1.min(y), bounds.2.max(x), bounds.3.max(y));
                }
            }
        }
        bounds
    }
}

/// A renderer and everything a test frame needs.
struct Harness {
    /// Shared, as a tier change builds on it.
    gpu: std::sync::Arc<GpuContext>,
    renderer: Renderer,
    graph: GraphExecutor,
    packets: FramePacketRing,
    target: wgpu::Texture,
    camera: CameraData,
    sun: DirectionalLight,
    shadow_tint: Vec3,
    sky: SkyGradient,
    fog: Fog,
    volume: Option<sapphire_look::fog::FogVolume>,
    underwater: Option<sapphire_render::Underwater>,
    wind: WindField,
    time_seconds: f64,
    probe_keys: sapphire_render::ProbeKeys,
    added: Vec<MeshInstance>,
    next_id: u64,
    /// Copied into every packet (M6 G2d's spot and local lights).
    lights: Vec<LocalLight>,
    /// Copied into every packet (M6 V12's cloud shadows): no storm by default.
    storm: sapphire_render::StormSky,
    /// Characters' bodies, copied into every packet (M6 W15b's trail).
    bodies: Vec<CharacterBody>,
    /// What falls, copied into every packet (M6 V8a's snowfall).
    precipitation: sapphire_render::PrecipitationFrame,
    /// The frame's weather (M6 G4).
    weather: Weather,
    /// How the view fades foliage near its eye.
    foliage_fade: FoliageFade,
}

impl Harness {
    fn new(settings: RenderSettings) -> Self {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let renderer = Renderer::new(&gpu, FORMAT, settings).expect("renderer");
        let target = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Self {
            gpu: std::sync::Arc::new(gpu),
            renderer,
            graph: GraphExecutor::new(),
            packets: FramePacketRing::new(),
            target,
            camera: CameraData::look_at(Vec3::new(0.0, 0.0, 2.0), Vec3::ZERO, Vec3::Y, 0.9, 1.0, 0.05),
            sun: DirectionalLight { direction: Vec3::NEG_Z, color: Vec3::ONE, intensity: 1.0 },
            shadow_tint: Vec3::ZERO,
            sky: SkyGradient { zenith: Vec3::ZERO, horizon: Vec3::ZERO, ground: Vec3::ZERO },
            fog: Fog::default(),
            volume: None,
            underwater: None,
            wind: WindField::default(),
            time_seconds: 0.0,
            probe_keys: Default::default(),
            added: Vec::new(),
            next_id: 0,
            lights: Vec::new(),
            storm: sapphire_render::StormSky::default(),
            bodies: Vec::new(),
            precipitation: sapphire_render::PrecipitationFrame::default(),
            weather: Weather::DRY,
            foliage_fade: FoliageFade::NONE,
        }
    }

    /// Without MSAA or temporal AA, so every pixel is shaded once at its center.
    fn exact() -> Self {
        Self::new(RenderSettings {
            msaa: Msaa::Off,
            temporal: false,
            scene_velocity: true,
            ..RenderSettings::default()
        })
    }

    /// Cooks `document` against the textures it names and uploads it.
    fn material<D: MaterialDocument>(
        &mut self,
        document: &D,
        textures: &[(&str, &GpuTexture)],
    ) -> MaterialHandle {
        let bytes = cook(document, textures);
        let lookup = |asked: AssetId| textures.iter().find(|(name, _)| id(name) == asked).map(|(_, t)| *t);
        self.renderer.upload_material(Material::read(&bytes).expect("read"), lookup).expect("upload")
    }

    /// Uploads `mesh`, its slots drawn with `materials`, or says why the renderer won't.
    fn try_mesh(&mut self, mesh: &Mesh, materials: &[MaterialHandle]) -> Result<MeshHandle, RenderError> {
        let bytes = mesh.to_cooked().expect("cook");
        self.renderer.upload_mesh(Mesh::read(&bytes).expect("a valid mesh"), materials)
    }

    fn mesh(&mut self, mesh: &Mesh, materials: &[MaterialHandle]) -> MeshHandle {
        self.try_mesh(mesh, materials).expect("upload")
    }

    /// Adds an instance of `mesh` with the next frame.
    fn add(&mut self, mesh: MeshHandle, transform: Mat4) -> InstanceId {
        let id = InstanceId(self.next_id);
        self.next_id += 1;
        self.added.push(MeshInstance { id, mesh, transform });
        id
    }

    fn render(&mut self) -> Frame {
        self.render_reading(&[])
    }

    /// Prepares one frame of the scene.
    fn prepare(&mut self) {
        let packet = self.packets.begin();
        packet.views.push(ViewData { foliage_fade: self.foliage_fade, ..ViewData::new(self.camera) });
        packet.time_seconds = self.time_seconds;
        packet.probe_keys = self.probe_keys;
        packet.wind = self.wind;
        packet.sun = self.sun;
        packet.sky = self.sky;
        packet.fog = self.fog;
        packet.fog_volumes.extend(self.volume);
        packet.underwater = self.underwater;
        packet.storm = self.storm;
        packet.ambient = AmbientLight { sky: Vec3::ZERO, ground: Vec3::ZERO, intensity: 0.0 };
        packet.shadow_tint = self.shadow_tint;
        packet.post = passthrough();
        packet.instances.changed.append(&mut self.added);
        packet.lights.extend_from_slice(&self.lights);
        packet.precipitation = self.precipitation.clone();
        for (id, &body) in self.bodies.iter().enumerate() {
            packet.characters.push(CharacterInstance {
                id: InstanceId(1_000_000 + id as u64),
                lighting: CharacterLighting::unstyled(self.sun),
                face: CharacterFace::default(),
                body,
                opacity: 1.0,
                drive: MaterialDrive::NONE,
            });
        }
        packet.weather = self.weather;
        self.renderer.prepare(&self.gpu, self.packets.current());
    }

    /// Prepares one frame and loses it: recorded into a graph dropped unexecuted.
    fn lose(&mut self) {
        self.prepare();
        let view = self.target.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        self.renderer.record(&mut graph, target).expect("a view and a target");
    }

    /// Draws one frame, also copying the prepass targets `reads` picks into their readbacks.
    /// Fails on any validation error.
    fn render_reading(&mut self, reads: &[Read<'_>]) -> Frame {
        let scope = self.gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        self.prepare();
        let view = self.target.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        let targets = self.renderer.record(&mut graph, target).expect("a view and a target");
        let reads: Vec<(TextureId, &Readback)> =
            reads.iter().map(|(pick, readback)| (pick(&targets), *readback)).collect();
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
        self.graph.execute(&self.gpu, graph).expect("a valid graph");
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
        let target = Readback::new(&self.gpu, (SIDE, SIDE), 4);
        let mut encoder = self.gpu.device().create_command_encoder(&Default::default());
        target.copy(&mut encoder, &self.target);
        self.gpu.queue().submit([encoder.finish()]);
        let pixels = target.texels(&self.gpu);
        Frame { pixels, camera: self.camera }
    }
}

/// A prepass target to read back after a frame, and where to.
type Read<'a> = (fn(&PrepassTargets) -> TextureId, &'a Readback);

/// A buffer a four-byte texture is copied into, row by row.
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
    fn texels(&self, gpu: &GpuContext) -> Vec<[u8; 4]> {
        assert_eq!(self.texel, 4);
        self.buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let texels = {
            let mapped = self.buffer.get_mapped_range(..).expect("mapped");
            let mut texels = Vec::with_capacity((self.size.0 * self.size.1) as usize);
            for row in mapped.chunks_exact(self.padded as usize) {
                texels.extend_from_slice(row[..(self.size.0 * self.texel) as usize].as_chunks::<4>().0);
            }
            texels
        };
        self.buffer.unmap();
        texels
    }
}

/// An `Rg16Float` texel's two values.
fn rg16f(texel: &[u8]) -> [f32; 2] {
    [u16::from_le_bytes([texel[0], texel[1]]), u16::from_le_bytes([texel[2], texel[3]])]
        .map(|bits| f16::from_bits(bits).to_f32())
}

fn depth(texel: &[u8]) -> f32 {
    f32::from_le_bytes([texel[0], texel[1], texel[2], texel[3]])
}

/// A card map whose alpha is `alpha(u, v)`, white.
pub(super) fn card_map(gpu: &GpuContext, alpha: impl Fn(f32, f32) -> f32) -> GpuTexture {
    half_texture(gpu, 64, |u, v| [1.0, 1.0, 1.0, alpha(u, v)])
}

/// RC-4: a frame whose graph is lost isn't the last frame drawn, so velocity goes on comparing the
/// wind with the last frame that ran.
#[test]
#[ignore = "needs a GPU"]
fn velocity_compares_with_the_wind_of_the_last_frame_that_ran() {
    let response = WindResponse { sway: 0.4, ..STILL };
    let data =
        stored(FoliageVertex { sway: 1.0, bend: 0.0, flutter: 0.0, phase: 0.0, gradient: 1.0, hang: 0.0 });
    let run = |lost: bool| {
        let mut harness = Harness::exact();
        harness.wind = Wind { direction: Vec3::X, strength: 1.0, gustiness: 0.0 }.into();
        harness.camera = CameraData::look_at(
            Vec3::new(0.0, 4.5, 0.0),
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::NEG_Z,
            0.9,
            1.0,
            0.05,
        );
        let map = card_map(&harness.gpu, |_, _| 1.0);
        let material = harness.material(&flat(0.5, 0.0, response), &[(CARD, &map)]);
        let card = mesh(vec![square(Vec3::new(0.0, 2.0, 0.0), Vec3::Y, Vec3::X, 0.5)], Some(data));
        let card = harness.mesh(&card, &[material]);
        harness.add(card, Mat4::IDENTITY);
        harness.time_seconds = 10.0;
        harness.render();
        harness.time_seconds = 10.4;
        if lost {
            harness.prepare();
            let view = harness.target.create_view(&Default::default());
            let mut graph = FrameGraph::new();
            let target = graph.import_texture("target", &view);
            harness.renderer.record(&mut graph, target).expect("a view and a target");
        }
        let velocities = Readback::new(&harness.gpu, (SIDE, SIDE), 4);
        let reads: [Read<'_>; 1] = [(|t| t.velocity.expect("asked for"), &velocities)];
        harness.render_reading(&reads);
        velocities.texels(&harness.gpu)
    };
    let whole = run(false);
    assert!(whole.iter().any(|texel| rg16f(texel) != [0.0, 0.0]), "the wind moved the card");
    assert_eq!(run(true), whole);
}

/// M6 G11: a vine's foot 2.4 m below its root swings in the breeze and drops as a pendulum of that length, where the
/// shader draws it and where `wind_offset` says, and so does one of half the length drawn at twice the scale; the
/// same vertex with no depth stored drops as it did before, by far more.
#[test]
#[ignore = "needs a GPU"]
fn a_hanging_card_droops_by_its_depth_below_its_hang_point() {
    let response = WindResponse { sway: 0.0, bend: 0.3, flutter: 0.0, flutter_frequency: 1.0 };
    let wind = WindField::new(Wind { direction: Vec3::X, strength: 1.0, gustiness: 0.0 });
    let foot = Vec3::new(0.0, -2.4, 0.0);
    let mut drops = Vec::new();
    for (depth, scale) in [(0.0, 1.0), (2.4, 1.0), (1.2, 2.0)] {
        let hang = depth / sapphire_assets::mesh::HANG_SPAN;
        let data =
            stored(FoliageVertex { sway: 0.0, bend: 1.0, flutter: 0.0, phase: 0.0, gradient: 1.0, hang });
        // As the instance's scale has it, where `wind_offset` is given its world's position.
        let scaled = FoliageVertex { hang: data.hang * scale, ..data };
        let mut harness = Harness::exact();
        harness.wind = wind;
        harness.camera = CameraData::look_at(foot + Vec3::new(0.0, 0.0, 2.0), foot, Vec3::Y, 0.9, 1.0, 0.05);
        let map = card_map(&harness.gpu, |_, _| 1.0);
        let material = harness.material(&flat(0.5, 0.0, response), &[(CARD, &map)]);
        let card = mesh(vec![square(foot / scale, Vec3::Z, Vec3::X, 0.4 / scale)], Some(data));
        let card = harness.mesh(&card, &[material]);
        harness.add(card, Mat4::from_scale(Vec3::splat(scale)));
        // The branch's swing is a wave about zero: the time of a second it swings farthest.
        let settings = RenderSettings::default();
        let offset = |time: f64| wind_offset(&wind, time, &settings, &response, &scaled, foot, Vec3::ZERO);
        let time = (0..200)
            .map(|step| f64::from(step) * 0.05)
            .max_by(|&a, &b| offset(a).x.abs().total_cmp(&offset(b).x.abs()))
            .expect("some");
        harness.time_seconds = time;
        let now = offset(time);
        let frame = harness.render();
        let edges =
            [foot - Vec3::Y * 0.4, foot + Vec3::Y * 0.4].map(|at| frame.uv_of(at + now).1 * SIDE as f32);
        let drawn = frame.drawn_bounds();
        let near = |pixel: u32, edge: f32| (pixel as f32 + 0.5 - edge).abs() <= 1.0;
        assert!(
            near(drawn.1, edges[0].min(edges[1])) && near(drawn.3, edges[0].max(edges[1])),
            "hanging {depth} at {scale}: drawn over {drawn:?}, the wind says {edges:?} ({now})"
        );
        drops.push((now.x.abs(), now.y));
    }
    let [(swing, before), (same, dropped), (larger, twice)] = drops[..] else { unreachable!() };
    assert_eq!((swing, swing), (same, larger), "the same swing whichever way");
    assert!((twice - dropped).abs() < 1e-3, "twice the scale hangs twice as deep: {twice} against {dropped}");
    let bob = before + (5.0 * swing * swing).min(swing);
    let pendulum = 2.4 - (2.4 * 2.4 - swing * swing).sqrt();
    assert!(swing > 0.1, "it swings: {swing}");
    assert!((bob - dropped - pendulum).abs() < 1e-3, "it drops {} against {pendulum}", bob - dropped);
}

#[test]
#[ignore = "needs a GPU"]
fn wind_moves_cards_in_every_pass_and_their_velocity_follows() {
    // A level card 2 m above its plant's root, swaying as a whole (sway weight 1), seen from above
    // with the sun overhead. Without gusts the wind moves every vertex alike; so does a draught
    // (M6 Y1) wide enough to blow the whole card at its full speed, across the wind, on a tier
    // that takes local air, at each vertex or at the plant's root (M6 Y1c, which samples only the
    // volumes holding the root).
    let response = WindResponse { sway: 0.4, ..STILL };
    let data =
        stored(FoliageVertex { sway: 1.0, bend: 0.0, flutter: 0.0, phase: 0.0, gradient: 1.0, hang: 0.0 });
    let breeze = WindField::new(Wind { direction: Vec3::X, strength: 1.0, gustiness: 0.0 });
    let mut draught = breeze;
    draught.push(WindVolume::directional(Vec3::new(0.0, 2.0, 0.0), 10.0, Vec3::Z * 1.5).with_falloff(0.25));
    let (start, end) = (10.0, 10.4);
    for (levels, local_air, wind) in [
        (3, LocalAir::Off, breeze),
        (0, LocalAir::Off, breeze),
        (3, LocalAir::Vertex, draught),
        (3, LocalAir::Root, draught),
    ] {
        let foliage = FoliageSettings { wind_levels: levels, local_air, ..FoliageSettings::default() };
        let settings = RenderSettings {
            msaa: Msaa::Off,
            temporal: false,
            scene_velocity: true,
            foliage,
            ..RenderSettings::default()
        };
        let mut harness = Harness::new(settings);
        harness.sun.direction = Vec3::NEG_Y;
        harness.wind = wind;
        harness.camera = CameraData::look_at(
            Vec3::new(0.0, 4.5, 0.0),
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::NEG_Z,
            0.9,
            1.0,
            0.05,
        );
        let map = card_map(&harness.gpu, |_, _| 1.0);
        let material = harness.material(&flat(0.5, 0.0, response), &[(CARD, &map)]);
        let card = mesh(vec![square(Vec3::new(0.0, 2.0, 0.0), Vec3::Y, Vec3::X, 0.5)], Some(data));
        let card = harness.mesh(&card, &[material]);
        harness.add(card, Mat4::IDENTITY);

        harness.time_seconds = start;
        harness.render();
        harness.time_seconds = end;
        let readback = || Readback::new(&harness.gpu, (SIDE, SIDE), 4);
        let (depths, velocities) = (readback(), readback());
        let reads: [Read<'_>; 2] =
            [(|t| t.depth, &depths), (|t| t.velocity.expect("asked for"), &velocities)];
        let frame = harness.render_reading(&reads);
        let (depths, velocities) = (depths.texels(&harness.gpu), velocities.texels(&harness.gpu));

        let settings = RenderSettings { foliage, ..RenderSettings::default() };
        let offset = |time: f64| {
            wind_offset(&wind, time, &settings, &response, &data, Vec3::new(0.0, 2.0, 0.0), Vec3::ZERO)
        };
        let (now, before) = (offset(end), offset(start));
        if levels == 0 {
            assert_eq!((now, before), (Vec3::ZERO, Vec3::ZERO), "no levels, no wind");
        } else {
            assert!(now.x > 0.05 && now.distance(before) > 0.04, "a breeze moves it: {before} to {now}");
        }
        if local_air != LocalAir::Off {
            assert!(now.z > 0.05, "the draught blows it across the wind: {now}");
        } else {
            assert_eq!(now.z, 0.0, "the breeze alone moves it downwind: {now}");
        }

        // The main pass draws the card where the wind took it: its corners' pixels, moved.
        let corners =
            [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)].map(|(x, z)| Vec3::new(x, 2.0, z) + now);
        let pixels =
            corners.map(|corner| frame.uv_of(corner)).map(|(u, v)| (u * SIDE as f32, v * SIDE as f32));
        let expected = (
            pixels.iter().map(|p| p.0).fold(f32::MAX, f32::min),
            pixels.iter().map(|p| p.1).fold(f32::MAX, f32::min),
            pixels.iter().map(|p| p.0).fold(f32::MIN, f32::max),
            pixels.iter().map(|p| p.1).fold(f32::MIN, f32::max),
        );
        let drawn = frame.drawn_bounds();
        let near = |pixel: u32, edge: f32| (pixel as f32 + 0.5 - edge).abs() <= 1.0;
        assert!(
            near(drawn.0, expected.0)
                && near(drawn.1, expected.1)
                && near(drawn.2, expected.2)
                && near(drawn.3, expected.3),
            "{levels} levels, {local_air:?}: drawn over {drawn:?}, the wind says {expected:?}"
        );

        // The scene prepass holds it there, and its velocity is the wind's motion since the last
        // frame: the surface under the middle pixel was the wind's difference away.
        let center = Vec3::new(0.0, 2.0, 0.0) + now;
        let (x, y) = frame.pixel_of(center);
        let index = (y * SIDE + x) as usize;
        assert!(depth(&depths[index]) > 0.0, "in the prepass");
        let (u, v) = frame.uv_of(center);
        let (u0, v0) = frame.uv_of(center - (now - before));
        let velocity = rg16f(&velocities[index]);
        let expected = [u - u0, v - v0];
        if levels > 0 {
            assert!(expected[0].abs() * SIDE as f32 > 2.0, "the test moves the card {expected:?}");
        }
        assert!(
            (velocity[0] - expected[0]).abs() < 0.002 && (velocity[1] - expected[1]).abs() < 0.002,
            "{levels} levels, {local_air:?}: velocity {velocity:?}, the wind's motion {expected:?}"
        );
    }
}

/// Pixels between the card's lit tone and the black sky: partly covered ones.
fn partial_pixels(frame: &Frame, full: f32) -> usize {
    let mut partial = 0;
    for y in 0..SIDE {
        for x in 0..SIDE {
            let value = frame.linear(x, y).x;
            if value > 0.15 * full && value < 0.85 * full {
                partial += 1;
            }
        }
    }
    partial
}

/// A card filling the view, its alpha crossing the cutoff along a slanted line through the
/// middle: the only edge in the frame is the alpha test's. Returns the frame and the card's tone.
fn slanted_edge(settings: RenderSettings) -> (Frame, f32) {
    let mut harness = Harness::new(settings);
    let map = card_map(&harness.gpu, |u, v| 0.8 * u + 0.4 * v - 0.1);
    let grey = 0.5;
    let material = harness.material(&flat(grey, 0.5, STILL), &[(CARD, &map)]);
    let data =
        stored(FoliageVertex { sway: 0.0, bend: 0.0, flutter: 0.0, phase: 0.0, gradient: 1.0, hang: 0.0 });
    let card = mesh(vec![square(Vec3::ZERO, Vec3::Z, Vec3::X, 2.0)], Some(data));
    let card = harness.mesh(&card, &[material]);
    harness.add(card, Mat4::IDENTITY);
    let frame = harness.render();
    (frame, grey)
}

#[test]
#[ignore = "needs a GPU"]
fn alpha_to_coverage_softens_card_edges_under_msaa_where_tiers_ask() {
    // Every tier as it draws cards (its MSAA and foliage settings; temporal AA, which would
    // soften every edge, off).
    let table = TierTable::shipped();
    for tier in table.tiers() {
        let settings = RenderSettings {
            msaa: tier.antialiasing.msaa,
            foliage: tier.foliage,
            temporal: false,
            ..RenderSettings::default()
        };
        let (frame, grey) = slanted_edge(settings);
        let covers = tier.antialiasing.msaa != Msaa::Off && tier.foliage.alpha_to_coverage;
        let partial = partial_pixels(&frame, grey);
        if covers {
            assert!(partial > 40, "{:?}: alpha-to-coverage leaves a soft edge, {partial} pixels", tier.id);
        } else {
            assert_eq!(partial, 0, "{:?}: a sharp alpha test", tier.id);
        }
        // Covered pixels are the card's tone, uncovered ones the sky.
        let covered = frame.linear(SIDE - 4, SIDE - 4);
        assert!((covered.x - grey).abs() < 0.02, "{:?}: {covered}", tier.id);
        assert_eq!(frame.linear(3, 3), Vec3::ZERO, "{:?}", tier.id);
    }
    // MSAA without alpha-to-coverage tests alpha per pixel, as without MSAA.
    let foliage = FoliageSettings { alpha_to_coverage: false, ..FoliageSettings::default() };
    for (msaa, foliage, soft) in [(Msaa::X4, foliage, false), (Msaa::X4, FoliageSettings::default(), true)] {
        let settings = RenderSettings { msaa, foliage, temporal: false, ..RenderSettings::default() };
        let (frame, grey) = slanted_edge(settings);
        assert_eq!(partial_pixels(&frame, grey) > 40, soft, "{msaa:?} {foliage:?}");
    }
}

/// An upright card in the plane x = 0, from the ground to 1 m up and across z in -0.5..0.5, its
/// map's `u` along +z, standing on ground that takes shadows, with the sun 45° up toward +x: the
/// card's shadow falls on x in -1..0. Seen from above the shadow, the card edge-on beside it.
fn card_shadow(alpha_cutoff: f32) -> Harness {
    let settings = RenderSettings {
        msaa: Msaa::Off,
        temporal: false,
        shadows: Some(ShadowSettings::default()),
        ..RenderSettings::default()
    };
    let mut harness = Harness::new(settings);
    harness.sun.direction = -Vec3::new(1.0, 1.0, 0.0).normalize();
    harness.shadow_tint = Vec3::splat(0.2);
    harness.camera = CameraData::look_at(
        Vec3::new(-0.5, 2.5, 0.0),
        Vec3::new(-0.5, 0.0, 0.0),
        Vec3::NEG_Z,
        0.9,
        1.0,
        0.05,
    );
    // Leaves on the half of the card toward +z; the other half's alpha is 0.
    let map = card_map(&harness.gpu, |u, _| if u > 0.5 { 1.0 } else { 0.0 });
    let leaves = harness.material(&flat(0.5, alpha_cutoff, STILL), &[(CARD, &map)]);
    let data =
        stored(FoliageVertex { sway: 0.0, bend: 0.0, flutter: 0.0, phase: 0.0, gradient: 1.0, hang: 0.0 });
    let card = mesh(vec![square(Vec3::new(0.0, 0.5, 0.0), Vec3::X, Vec3::Z, 0.5)], Some(data));
    let card = harness.mesh(&card, &[leaves]);
    harness.add(card, Mat4::IDENTITY);
    let ground = EnvironmentMaterial {
        base_color: [0.6, 0.6, 0.6, 1.0],
        specular_clamp: 0.0,
        wrap: 0.0,
        terminator: Terminator { width: 0.0, growth: 0.0, band: None },
        distance: DistanceStylization { start: 0.0, end: 0.0, desaturation: 0.0 },
        ..EnvironmentMaterial::default()
    };
    let ground = harness.material(&ground, &[]);
    let floor = mesh(vec![square(Vec3::ZERO, Vec3::Y, Vec3::X, 3.0)], None);
    let floor = harness.mesh(&floor, &[ground]);
    harness.add(floor, Mat4::IDENTITY);
    harness
}

#[test]
#[ignore = "needs a GPU"]
fn a_masked_card_can_switch_its_shadow_off_and_on() {
    let mut harness = card_shadow(0.5);
    let on = *harness.renderer.settings();
    let shadow = |frame: Frame| {
        let (x, y) = frame.pixel_of(Vec3::new(-0.5, 0.0, 0.25));
        frame.linear(x, y).x
    };
    let shaded = shadow(harness.render());
    for settings in [RenderSettings { shadows: None, ..on }, on] {
        let mut build = harness.renderer.build_tier(&harness.gpu, settings).expect("builds");
        for _ in 0..600 {
            if build.is_ready() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        harness.renderer.take_tier(build, None).expect("taken");
        let light = shadow(harness.render());
        if settings.shadows.is_none() {
            assert!(light > shaded + 0.1, "without shadows the ground receives the sun");
        } else {
            assert!((light - shaded).abs() < 0.02, "the card casts again");
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn shadow_casters_cut_cards_out() {
    let lit_and_shaded = |frame: &Frame| {
        let brightness = |z: f32| {
            let (x, y) = frame.pixel_of(Vec3::new(-0.5, 0.0, z));
            frame.linear(x, y).x
        };
        (brightness(-0.25), brightness(0.25), brightness(0.9))
    };
    // Alpha-tested, the leaves' half casts and the clear half lets the sun through.
    let (clear, leaves, beside) = lit_and_shaded(&card_shadow(0.5).render());
    assert!(beside > 0.3, "the ground beside the shadow is lit: {beside}");
    assert!((clear - beside).abs() < 0.02, "the sun through the clear half: {clear} against {beside}");
    assert!(leaves < 0.4 * beside, "the leaves' shadow: {leaves} against {beside}");
    // Opaque (a cutoff of 0, as bark), the whole card casts.
    let (clear, leaves, beside) = lit_and_shaded(&card_shadow(0.0).render());
    assert!(clear < 0.4 * beside && leaves < 0.4 * beside, "{clear}, {leaves} against {beside}");
}

#[test]
#[ignore = "needs a GPU"]
fn the_scene_prepass_cuts_cards_out_as_the_main_pass_does() {
    // A checkered card fluttering in the wind, seen face on: the prepass's depth holds exactly the
    // pixels the main pass draws, the wind's displacement and the holes alike.
    let mut harness = Harness::exact();
    harness.wind = Wind { direction: Vec3::new(1.0, 0.0, 0.4), strength: 1.5, gustiness: 0.5 }.into();
    harness.time_seconds = 37.25;
    let map =
        card_map(&harness.gpu, |u, v| f32::from(((u * 6.0) as u32 + (v * 6.0) as u32).is_multiple_of(2)));
    let response = WindResponse { sway: 0.05, bend: 0.08, flutter: 0.04, flutter_frequency: 2.0 };
    let material = harness.material(&flat(0.5, 0.5, response), &[(CARD, &map)]);
    let data =
        stored(FoliageVertex { sway: 0.6, bend: 0.8, flutter: 1.0, phase: 0.3, gradient: 0.7, hang: 0.0 });
    let card = mesh(vec![square(Vec3::ZERO, Vec3::Z, Vec3::X, 0.6)], Some(data));
    let card = harness.mesh(&card, &[material]);
    harness.add(card, Mat4::IDENTITY);
    harness.render();
    harness.time_seconds += 1.0 / 60.0;
    let mut cut = |fade: FoliageFade| {
        harness.foliage_fade = fade;
        let depths = Readback::new(&harness.gpu, (SIDE, SIDE), 4);
        let reads: [Read<'_>; 1] = [(|t| t.depth, &depths)];
        let frame = harness.render_reading(&reads);
        let depths = depths.texels(&harness.gpu);
        let (mut drawn, mut mismatched) = (0, 0);
        for y in 0..SIDE {
            for x in 0..SIDE {
                let covered = depth(&depths[(y * SIDE + x) as usize]) > 0.0;
                drawn += usize::from(frame.drawn(x, y));
                mismatched += usize::from(covered != frame.drawn(x, y));
            }
        }
        assert_eq!(mismatched, 0, "the prepass and the main pass cover the same pixels: {fade:?}");
        drawn
    };
    let whole = cut(FoliageFade::NONE);
    let card_pixels = (SIDE * SIDE) as usize;
    assert!(whole > card_pixels / 8 && whole < card_pixels / 2, "half the card's squares: {whole} pixels");
    // The card is two metres before the eye: halfway through one fade, past the end of another, and beyond a third.
    let half = cut(FoliageFade { whole: 3.0, gone: 1.0 });
    let share = half as f32 / whole as f32;
    assert!((share - 0.5).abs() < 0.08, "half its pixels: {share}");
    assert_eq!(cut(FoliageFade { whole: 4.0, gone: 2.5 }), 0, "gone");
    assert_eq!(cut(FoliageFade { whole: 1.5, gone: 0.5 }), whole, "whole");
}

/// Under MSAA a leaf near the eye fades by its samples, with alpha-to-coverage and without: half gone, it lets half the
/// light behind it through.
#[test]
#[ignore = "needs a GPU"]
fn a_card_near_the_eye_fades_by_its_samples_under_msaa() {
    for alpha_to_coverage in [true, false] {
        let mut harness = Harness::new(RenderSettings {
            msaa: Msaa::X4,
            temporal: false,
            foliage: FoliageSettings { alpha_to_coverage, ..FoliageSettings::default() },
            ..RenderSettings::default()
        });
        // Something behind it, so a hole shows what's there rather than black.
        harness.sky = SkyGradient { zenith: Vec3::X, horizon: Vec3::X, ground: Vec3::X };
        let map = card_map(&harness.gpu, |_, _| 1.0);
        let material = harness.material(&flat(0.5, 0.5, WindResponse::default()), &[(CARD, &map)]);
        let still = stored(FoliageVertex::default());
        let card = mesh(vec![square(Vec3::ZERO, Vec3::Z, Vec3::X, 2.0)], Some(still));
        let card = harness.mesh(&card, &[material]);
        harness.add(card, Mat4::IDENTITY);
        let mut red_and_green = |fade: FoliageFade| {
            harness.foliage_fade = fade;
            let frame = harness.render();
            let mid = SIDE / 4..3 * SIDE / 4;
            let sum: Vec3 = mid
                .clone()
                .flat_map(|y| mid.clone().map(move |x| (x, y)))
                .map(|(x, y)| frame.linear(x, y))
                .sum();
            let mean = sum / (mid.len() * mid.len()) as f32;
            (mean.x, mean.y)
        };
        let (_, leaf) = red_and_green(FoliageFade::NONE);
        let (red, through) = red_and_green(FoliageFade { whole: 3.0, gone: 1.0 });
        assert!(leaf > 0.05, "{leaf}");
        assert!((through / leaf - 0.5).abs() < 0.08, "coverage {alpha_to_coverage}: {through} of {leaf}");
        assert!(red > 0.4, "coverage {alpha_to_coverage}: the sky shows through, {red}");
        let (red, gone) = red_and_green(FoliageFade { whole: 4.0, gone: 2.5 });
        assert!(gone < 0.01 && red > 0.9, "coverage {alpha_to_coverage}: {red}, {gone}");
    }
}

/// Leaves swept past the eye are flashes by WCAG 2.3.1 wherever a camera backs into a crown, and faded near it are
/// none: a card the size of the ward's largest, four times across the view in a second, at three depths.
#[test]
#[ignore = "needs a GPU"]
fn leaves_sweeping_past_the_eye_flash_unless_they_fade_near_it() {
    let transitions = |fade: FoliageFade, away: f32| {
        let mut harness = Harness::exact();
        harness.foliage_fade = fade;
        let map = card_map(&harness.gpu, |_, _| 1.0);
        let material = harness.material(&flat(0.9, 0.5, WindResponse::default()), &[(CARD, &map)]);
        let still = stored(FoliageVertex::default());
        let card = mesh(vec![square(Vec3::ZERO, Vec3::Z, Vec3::X, 0.375)], Some(still));
        let card = harness.mesh(&card, &[material]);
        harness.add(card, Mat4::IDENTITY);
        let mut analyser = FlashAnalyser::new(SIDE, SIDE, 60).expect("a size it takes");
        for frame in 0..90 {
            let aside = 1.6 * (std::f32::consts::TAU * 2.0 * frame as f32 / 60.0).cos();
            let eye = Vec3::new(aside, 0.0, away);
            harness.camera = CameraData::look_at(eye, eye - Vec3::Z, Vec3::Y, 0.75, 1.0, 0.05);
            let rgba = harness.render().pixels.concat();
            analyser.push(&Image { width: SIDE, height: SIDE, rgba }).expect("a frame its size");
        }
        analyser.report(None).expect("a second and a half").general.rate
    };
    // What a fight's view fades leaves by.
    let fade = FoliageFade { whole: 4.0, gone: 1.5 };
    for away in [1.0, 1.5, 2.0] {
        let whole = transitions(FoliageFade::NONE, away);
        assert!(whole > MOST_TRANSITIONS, "{away} m: {whole} transitions a second");
        assert_eq!(transitions(fade, away), 0, "{away} m");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn the_frame_s_fog_covers_foliage_as_the_world() {
    // A wall of leaves 12 m away, lit head on, through every layer of fog and the key light's
    // inscatter: each pixel is the leaves' lit tone seen through the CPU model's fog (`Fog::ray`).
    let mut harness = Harness::exact();
    harness.sky = SkyGradient {
        zenith: Vec3::new(0.2, 0.3, 0.6),
        horizon: Vec3::new(0.5, 0.55, 0.6),
        ground: Vec3::new(0.3, 0.3, 0.3),
    };
    harness.fog = Fog {
        near: FogLayer { color: Vec3::new(0.6, 0.5, 0.4), density: 0.02, start: 3.0 },
        far: FogLayer { color: Vec3::new(0.9, 0.95, 1.0), density: 0.01, start: 6.0 },
        height: HeightFog { color: Vec3::new(0.4, 0.5, 0.6), density: 0.04, falloff: 0.25, base: 0.0 },
        sun_inscatter: Vec3::new(0.15, 0.1, 0.05),
        characters: 0.25,
    };
    harness.sun.direction = -Vec3::new(0.1, 0.2, 1.0).normalize();
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.5, 0.0), Vec3::new(0.0, 1.5, -12.0), Vec3::Y, 0.9, 1.0, 0.05);
    let map = card_map(&harness.gpu, |_, _| 1.0);
    let grey = 0.4;
    let leaves = harness.material(&flat(grey, 0.0, STILL), &[(CARD, &map)]);
    let data =
        stored(FoliageVertex { sway: 0.0, bend: 0.0, flutter: 0.0, phase: 0.0, gradient: 1.0, hang: 0.0 });
    let wall = mesh(vec![square(Vec3::new(0.0, 1.5, -12.0), Vec3::Z, Vec3::X, 8.0)], Some(data));
    let wall = harness.mesh(&wall, &[leaves]);
    harness.add(wall, Mat4::IDENTITY);
    let frame = harness.render();
    let toward_key = (-harness.sun.direction).normalize();
    // Lit head on by a white key light, without wrap or terminator: the tone is `grey × N·L`.
    let lit = grey * Vec3::Z.dot(toward_key);
    let mut worst = (0.0f32, (0, 0));
    let ray = frame.rays();
    for y in 0..SIDE {
        for x in 0..SIDE {
            let (eye, dir) = ray(x, y);
            let distance = (eye.z + 12.0) / -dir.z;
            let expected = harness
                .fog
                .ray(eye, dir, distance, 1.0, harness.sky.horizon, toward_key)
                .apply(Vec3::splat(lit));
            let error = (frame.linear(x, y) - expected).abs().max_element();
            if error > worst.0 {
                worst = (error, (x, y));
            }
        }
    }
    assert!(worst.0 < 0.02, "{} off the fog model at {:?}", worst.0, worst.1);
    let center = frame.linear(SIDE / 2, SIDE / 2);
    assert!((center - Vec3::splat(lit)).abs().max_element() > 0.05, "the fog shows: {center} against {lit}");
}

#[test]
#[ignore = "needs a GPU"]
fn foliage_needs_its_stream_on_a_static_mesh_and_is_counted() {
    let mut harness = Harness::exact();
    let map = card_map(&harness.gpu, |_, _| 1.0);
    let leaves = harness.material(&flat(0.5, 0.5, STILL), &[(CARD, &map)]);
    let bark = harness.material(&flat(0.3, 0.0, STILL), &[(CARD, &map)]);
    let quad = || square(Vec3::ZERO, Vec3::Z, Vec3::X, 0.3);
    // No foliage stream: refused, naming the bake.
    let bare = mesh(vec![quad()], None);
    assert!(matches!(harness.try_mesh(&bare, &[leaves]), Err(RenderError::NoFoliageStream)));
    // Morphed: foliage draws on static meshes alone.
    let data =
        stored(FoliageVertex { sway: 0.0, bend: 0.0, flutter: 0.0, phase: 0.0, gradient: 1.0, hang: 0.0 });
    let mut morphed = mesh(vec![quad()], Some(data));
    morphed.morph_targets =
        vec![MorphTarget { name: "still".into(), default_weight: 0.0, first_delta: 0, delta_count: 1 }];
    morphed.morph_deltas = vec![MorphDelta::new(0, [0.0; 3], [0.0; 3])];
    assert!(matches!(harness.try_mesh(&morphed, &[leaves]), Err(RenderError::DeformedFoliage)));

    // A plant of bark and leaves, twice, beside a mesh of other families: each foliage draw and
    // instance counted.
    let plant = mesh(vec![quad(), square(Vec3::new(0.0, 0.5, 0.0), Vec3::Z, Vec3::X, 0.3)], Some(data));
    let plant = harness.mesh(&plant, &[bark, leaves]);
    harness.add(plant, Mat4::from_translation(Vec3::new(-0.5, 0.0, 0.0)));
    harness.add(plant, Mat4::from_translation(Vec3::new(0.5, 0.0, 0.0)));
    let ground = harness.material(&EnvironmentMaterial::default(), &[]);
    let floor =
        harness.mesh(&mesh(vec![square(Vec3::new(0.0, -0.5, 0.0), Vec3::Y, Vec3::X, 1.0)], None), &[ground]);
    harness.add(floor, Mat4::IDENTITY);
    harness.render();
    let stats = harness.renderer.stats();
    assert_eq!((stats.foliage_draws, stats.foliage_instances), (4, 2), "{stats:?}");
    assert!(stats.foliage_pipelines >= 2, "opaque and alpha-tested surfaces: {stats:?}");

    // Even a non-foliage base needs the stream while an override draws leaves. Both a direct
    // rewrite and a batch adoption must fail before replacing any record.
    let plain = harness.material(&AnimeCharacterMaterial::default(), &[]);
    let base = harness.mesh(&mesh(vec![quad()], Some(data)), &[plain]);
    let variant = harness
        .renderer
        .upload_mesh_variant(base, &[(0, sapphire_render::VariantSlot::Material(leaves))])
        .unwrap();
    let bytes = bare.to_cooked().unwrap();
    assert!(matches!(
        harness.renderer.update_mesh(base, Mesh::read(&bytes).unwrap(), |_| None),
        Err(RenderError::NoFoliageStream)
    ));
    let first = harness.mesh(&mesh(vec![quad()], Some(data)), &[plain]);
    let second = harness.mesh(&bare, &[plain]);
    let replacement = harness.mesh(&morphed, &[plain]);
    assert!(matches!(
        harness.renderer.adopt_meshes(&[(first, second), (base, replacement)]),
        Err(RenderError::DeformedFoliage)
    ));
    harness
        .renderer
        .upload_mesh_variant(first, &[(0, sapphire_render::VariantSlot::Material(leaves))])
        .expect("first mesh still has its stream");
    harness.add(variant, Mat4::IDENTITY);
    harness.render();
    assert_eq!(harness.renderer.stats().foliage_draws, 5);
}

/// A plant of bark and alpha-tested leaves, two upright cards, still in the wind.
fn plant(harness: &mut Harness) -> MeshHandle {
    plant_swaying(harness, 0.0)
}

/// [`plant`] in the wind (M6 W15a), as a blade is cooked: each card's foot still, and its top
/// swaying by `sway` and fluttering as far, its two top corners in their own phases, so a card
/// shrunk to its root before the wind would still have an area after it. Still at 0.
fn plant_swaying(harness: &mut Harness, sway: f32) -> MeshHandle {
    plant_of(harness, sway, &[])
}

/// [`plant_swaying`] whose leaves hold a second palette of `tints` (M6 G4b), none if empty; its bark holds only
/// the first, white.
fn plant_of(harness: &mut Harness, sway: f32, tints: &[[f32; 3]]) -> MeshHandle {
    let map = card_map(&harness.gpu, |u, v| if (u - 0.5).abs() + (v - 0.5).abs() < 0.45 { 1.0 } else { 0.0 });
    let response = WindResponse { sway, flutter: sway, ..STILL };
    let mut palettes = vec![FoliagePalette::default()];
    if !tints.is_empty() {
        palettes.push(FoliagePalette { name: "varied".into(), tints: tints.to_vec() });
    }
    let leaves = harness.material(&FoliageMaterial { palettes, ..flat(0.5, 0.5, response) }, &[(CARD, &map)]);
    let bark = harness.material(&flat(0.3, 0.0, response), &[(CARD, &map)]);
    // A card's corners are its foot's two, then its top's (`square`).
    let top = if sway > 0.0 { 1.0 } else { 0.0 };
    let data = [(0.0, 0.0), (0.0, 0.0), (top, 0.0), (top, 0.4 * top)].map(|(weight, phase)| {
        stored(FoliageVertex { sway: weight, bend: 0.0, flutter: weight, phase, gradient: 0.6, hang: 0.0 })
    });
    let trunk = square(
        Vec3::new(0.0, 0.25, 0.0),
        Vec3::new(0.3, 0.0, 1.0).normalize(),
        Vec3::Y.cross(Vec3::new(0.3, 0.0, 1.0).normalize()),
        0.25,
    );
    let crown = square(Vec3::new(0.0, 0.6, 0.0), Vec3::new(-0.2, 0.1, 1.0).normalize(), Vec3::X, 0.3);
    let mut plant = mesh(vec![trunk, crown], None);
    plant.streams = plant.streams.clone().with_foliage(&[data, data].concat());
    harness.mesh(&plant, &[bark, leaves])
}

/// Two plants on lit ground taking their shadows, seen from the front and above, with the sun
/// low from the left. `field` places them as field plants (one chunk) of a kind casting shadows
/// or not, else as entities: each scaled 2 about its root (scale byte 255) and unturned (yaw byte
/// 0). Without `planted`, the ground alone (the field's kinds set, no plants).
fn plants_on_ground(field: Option<bool>, planted: bool) -> (Frame, sapphire_render::RenderStats) {
    plants_on_ground_in_ring(field, planted, FieldSettings::default().grass_ring, None)
}

/// [`plants_on_ground`] with the field's grass ring `ring` metres about the eye (M6 W15a), in calm
/// air, or swaying in `wind`: a kind that casts no shadow is the ring's grass, as a zone's grass
/// kinds are.
fn plants_on_ground_in_ring(
    field: Option<bool>,
    planted: bool,
    ring: u32,
    wind: Option<WindField>,
) -> (Frame, sapphire_render::RenderStats) {
    let sway = if wind.is_some() { 0.4 } else { 0.0 };
    plants_on_ground_in(
        field,
        planted,
        ring,
        (wind.unwrap_or_default(), sway),
        GrassTrailSettings::default(),
        1.0,
    )
}

/// [`plants_on_ground_in_ring`] in `air`, the plants swaying by its share, with grass's interaction buffer
/// (M6 W15b) as `trail` says, and the eye `far` times as far from the plants, seeing them as large.
fn plants_on_ground_in(
    field: Option<bool>,
    planted: bool,
    ring: u32,
    (wind, sway): (WindField, f32),
    trail: GrassTrailSettings,
    far: f32,
) -> (Frame, sapphire_render::RenderStats) {
    let settings = RenderSettings {
        msaa: Msaa::Off,
        temporal: false,
        shadows: Some(ShadowSettings::default()),
        foliage_field: FieldSettings { grass_ring: ring, ..FieldSettings::default() },
        grass_trail: trail,
        ..RenderSettings::default()
    };
    let mut harness = Harness::new(settings);
    harness.wind = wind;
    harness.sun.direction = -Vec3::new(-1.0, 0.8, 0.3).normalize();
    harness.shadow_tint = Vec3::splat(0.2);
    let (target, eye) = (Vec3::new(0.0, 0.4, 0.0), Vec3::new(0.0, 1.6, 3.2));
    let fov = 2.0 * (0.45f32.tan() / far).atan();
    harness.camera = CameraData::look_at(target + (eye - target) * far, target, Vec3::Y, fov, 1.0, 0.05);
    let plant = plant_swaying(&mut harness, sway);
    let roots = [Vec3::new(-0.6, 0.0, 0.0), Vec3::new(0.5, 0.0, -0.4)];
    let roots = if planted { &roots[..] } else { &[] };
    match field {
        Some(casts_shadows) if !planted => {
            let kind = FieldKind {
                mesh: plant,
                casts_shadows,
                ring_grass: !casts_shadows,
                impostor: None,
                vine: false,
                palettes: 0,
            };
            harness.renderer.set_field_kinds(&[kind]).expect("kinds");
        }
        Some(casts_shadows) => {
            let kind = FieldKind {
                mesh: plant,
                casts_shadows,
                ring_grass: !casts_shadows,
                impostor: None,
                vine: false,
                palettes: 0,
            };
            harness.renderer.set_field_kinds(&[kind]).expect("kinds");
            let plants: Vec<FieldInstance> =
                roots.iter().map(|&root| FieldInstance::new(root, 0, 255, 0, 0)).collect();
            let chunk = FieldChunk {
                kind: 0,
                roots_min: roots[0].min(roots[1]),
                roots_max: roots[0].max(roots[1]),
                instances: &plants,
                far: false,
            };
            harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
        }
        None => {
            for &root in roots {
                harness.add(
                    plant,
                    Mat4::from_scale_rotation_translation(Vec3::splat(2.0), glam::Quat::IDENTITY, root),
                );
            }
        }
    }
    let ground = EnvironmentMaterial {
        base_color: [0.6, 0.6, 0.6, 1.0],
        specular_clamp: 0.0,
        wrap: 0.0,
        terminator: Terminator { width: 0.0, growth: 0.0, band: None },
        distance: DistanceStylization { start: 0.0, end: 0.0, desaturation: 0.0 },
        ..EnvironmentMaterial::default()
    };
    let ground = harness.material(&ground, &[]);
    let floor = harness.mesh(&mesh(vec![square(Vec3::ZERO, Vec3::Y, Vec3::X, 3.0)], None), &[ground]);
    harness.add(floor, Mat4::IDENTITY);
    // The second frame, after the first's shadow maps and cached cascades.
    harness.render();
    let frame = harness.render();
    (frame, harness.renderer.stats())
}

#[test]
#[ignore = "needs a GPU"]
fn a_field_plant_draws_the_pixels_of_an_entity_of_its_mesh() {
    let (entities, stats) = plants_on_ground(None, true);
    assert_eq!(stats.foliage_field.draws, 0, "{:?}", stats.foliage_field);
    let (field, stats) = plants_on_ground(Some(true), true);
    let counters = stats.foliage_field;
    assert_eq!((counters.chunks_drawn, counters.plants_by_level[0]), (1, 2), "{counters:?}");
    assert_eq!(counters.draws, 2, "bark and leaves, one draw each: {counters:?}");
    assert!(counters.caster_draws >= 2, "both cast into a cascade: {counters:?}");
    for (name, pass) in stats.passes.passes() {
        assert_eq!(pass.considered, pass.mesh_instances() + pass.culled(), "{name}");
    }
    assert_eq!(stats.foliage_instances, 0, "no entity of foliage: {stats:?}");
    // The plants, their shadows on the ground, and the ground: the same pixels.
    let drawn = (0..SIDE * SIDE).filter(|&i| entities.drawn(i % SIDE, i / SIDE)).count();
    assert!(drawn > (SIDE * SIDE / 2) as usize, "{drawn} pixels drawn");
    let differing: Vec<u32> =
        (0..SIDE * SIDE).filter(|&i| entities.pixels[i as usize] != field.pixels[i as usize]).collect();
    assert!(
        differing.is_empty(),
        "{} pixels differ, first at {:?}",
        differing.len(),
        differing.first().map(|i| (i % SIDE, i / SIDE))
    );
}

/// Two field plants (M6 G4b) side by side before the eye, at -0.6 and 0.6 m along X, their tint bytes `bytes`, of
/// a kind naming its materials' palette `palette`: the leaves' second is red, then green, and the bark has only
/// its first, white.
fn palette_plants(palette: u8, bytes: [u8; 2]) -> Frame {
    let mut harness = Harness::exact();
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 0.6, 3.0), Vec3::new(0.0, 0.6, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    let plant = plant_of(&mut harness, 0.0, &[[1.0, 0.25, 0.25], [0.25, 1.0, 0.25]]);
    let kind = FieldKind {
        mesh: plant,
        casts_shadows: false,
        ring_grass: false,
        impostor: None,
        vine: false,
        // Both slots, the bark's (0) and the leaves' (1), at `palette`, as a renderer given a palette the bark
        // lacks never is (the cook gives it 0): its count of none draws its first all the same.
        palettes: u32::from(palette) | u32::from(palette) << 2,
    };
    harness.renderer.set_field_kinds(&[kind]).expect("kinds");
    let roots = [Vec3::new(-0.6, 0.0, 0.0), Vec3::new(0.6, 0.0, 0.0)];
    let plants = [0, 1].map(|plant| FieldInstance::new(roots[plant], 0, 127, bytes[plant], 0));
    let chunk =
        FieldChunk { kind: 0, roots_min: roots[0], roots_max: roots[1], instances: &plants, far: false };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    harness.render();
    harness.render()
}

#[test]
#[ignore = "needs a GPU"]
fn a_field_plant_takes_its_palettes_tint_by_its_byte() {
    // M6 G4b: a palette of two tints takes tint `byte × 2 / 256`, so bytes 127 and 128 fall either side of the
    // split, on the CPU and on the GPU alike: the left plant's leaves red, the right one's green, its bark white
    // in both. The first palette, white, draws as a kind of no palette; a palette the material lacks, its first.
    assert_eq!((tint_index(127, 2), tint_index(128, 2)), (0, 1));
    let white = palette_plants(0, [127, 128]);
    let tinted = palette_plants(1, [127, 128]);
    let lacking = palette_plants(2, [127, 128]);
    assert_eq!(lacking.pixels, white.pixels, "a palette the leaves lack draws their first");
    let (mut red, mut green, mut kept) = ([0; 2], [0; 2], 0);
    for i in 0..SIDE * SIDE {
        let (x, y) = (i % SIDE, i / SIDE);
        let (before, after) = (white.linear(x, y), tinted.linear(x, y));
        if before.max_element() < 0.02 {
            continue;
        }
        let side = usize::from(x >= SIDE / 2);
        if after.y < 0.5 * before.y && after.x > 0.8 * before.x {
            red[side] += 1;
        } else if after.x < 0.5 * before.x && after.y > 0.8 * before.y {
            green[side] += 1;
        } else if (after - before).abs().max_element() < 0.01 {
            kept += 1;
        }
    }
    assert!(red[0] > 20 && green[1] > 20, "red leaves {red:?}, green leaves {green:?}");
    assert_eq!((red[1], green[0]), (0, 0), "red leaves {red:?}, green leaves {green:?}");
    assert!(kept > 20, "the bark keeps its colour: {kept} pixels");
}

#[test]
#[ignore = "needs a GPU"]
fn grass_shrinks_into_the_ground_toward_the_rings_edge() {
    // M6 W15a: the plants stand 3.3 and 3.6 m from the eye across the ground. A kind of the ring's
    // grass inside the ring short of its last 8 m draws whole; with the ring at 2 m its plants
    // stand past the edge and draw nothing, the ground as bare, in calm air and in a breeze alike
    // (the shrink comes after the wind, so the wind leaves no sliver); at 11 m they stand in the
    // last band, shrunk toward their roots. A kind not of the ring stands whole at any ring.
    let pixels = |frame: &Frame| frame.pixels.clone();
    let calm = None;
    let breeze = Some(WindField::new(Wind { direction: Vec3::X, strength: 1.0, gustiness: 0.0 }));
    let (bare, _) = plants_on_ground_in_ring(Some(false), false, 60, calm);
    let (whole, _) = plants_on_ground_in_ring(Some(false), true, 60, calm);
    let (past, _) = plants_on_ground_in_ring(Some(false), true, 2, calm);
    let (band, _) = plants_on_ground_in_ring(Some(false), true, 11, calm);
    assert_ne!(pixels(&whole), pixels(&bare), "grass inside the ring draws");
    assert_eq!(pixels(&past), pixels(&bare), "grass past the ring's edge draws nothing");
    let differ = |a: &Frame, b: &Frame| a.pixels.iter().zip(&b.pixels).filter(|(a, b)| a != b).count();
    let (drawn, shrunk) = (differ(&whole, &bare), differ(&band, &bare));
    assert!(shrunk > 0 && shrunk < drawn, "shrunk grass covers less: {shrunk} of {drawn} pixels");
    let (bare_in_breeze, _) = plants_on_ground_in_ring(Some(false), false, 60, breeze);
    let (whole_in_breeze, _) = plants_on_ground_in_ring(Some(false), true, 60, breeze);
    let (past_in_breeze, _) = plants_on_ground_in_ring(Some(false), true, 2, breeze);
    assert_ne!(pixels(&whole_in_breeze), pixels(&whole), "the breeze moves the grass");
    assert_eq!(pixels(&past_in_breeze), pixels(&bare_in_breeze), "past the ring, the breeze leaves nothing");
    let (casting, _) = plants_on_ground_in_ring(Some(true), true, 60, calm);
    let (casting_past, _) = plants_on_ground_in_ring(Some(true), true, 2, calm);
    assert_eq!(pixels(&casting_past), pixels(&casting), "a kind not of the ring never fades");
}

/// Flat red ground (M6 G4b): four cells of 32 m at 1 m about the origin, at 0 m, every sample of its one layer, a
/// red texel, under a white tint.
fn red_ground() -> TerrainTiles {
    painted_ground(0, TerrainLook::plain(&[[230, 60, 60]]))
}

/// [`red_ground`]'s flat cells with every sample of layer `layer` of `look`, under a white tint.
fn painted_ground(layer: u32, look: TerrainLook) -> TerrainTiles {
    let shape = TerrainShape {
        first: [-1, -1],
        cells: [2, 2],
        cell_size: 32.0,
        spacing: 1.0,
        height_min: -16.0,
        height_max: 48.0,
    };
    let samples = (shape.side() * shape.side()) as usize;
    let level = (16.0 / 64.0 * 65535.0f64).round() as u16;
    let tile = TerrainTile {
        heights: vec![level; samples],
        control: vec![layer; samples],
        tint: vec![[255; 4]; samples],
    };
    TerrainTiles { shape, tiles: vec![tile; 4], look }
}

/// [`plants_on_ground`]'s two plants, unshadowed, standing on [`red_ground`] as field plants of the grass ring
/// `ring` metres about the eye (`ring_grass`) or of a kind not of the ring beside a kind of the ring placing none,
/// with the ring's edge drawn or not (M6 G4b): the second frame.
fn plants_on_red_ground(ring_grass: bool, ring: u32, edge: bool) -> Frame {
    plants_on(red_ground(), None, ring_grass, ring, edge)
}

/// [`plants_on_red_ground`]'s plants on `ground`, its arrays holding `held` layers (the tier's, else all).
fn plants_on(ground: TerrainTiles, held: Option<u32>, ring_grass: bool, ring: u32, edge: bool) -> Frame {
    let defaults = RenderSettings::default();
    let settings = RenderSettings {
        msaa: Msaa::Off,
        temporal: false,
        shadows: None,
        foliage_field: FieldSettings { grass_ring: ring, grass_edge: edge, ..FieldSettings::default() },
        terrain: TerrainSettings { layers: held.unwrap_or(defaults.terrain.layers), ..defaults.terrain },
        ..defaults
    };
    let mut harness = Harness::new(settings);
    harness.sun.direction = -Vec3::new(-1.0, 0.8, 0.3).normalize();
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    harness.renderer.set_terrain(Some(ground)).expect("the ground");
    let plant = plant(&mut harness);
    let kind =
        FieldKind { mesh: plant, casts_shadows: false, ring_grass, impostor: None, vine: false, palettes: 0 };
    // Beside a kind not of the ring, the ring's grass as a second kind placing nothing, so the field's surfaces are
    // built with the edge all the same and the plants drawn are the other kind's.
    let grass = FieldKind { ring_grass: true, ..kind.clone() };
    let kinds = if ring_grass { vec![kind] } else { vec![kind, grass] };
    harness.renderer.set_field_kinds(&kinds).expect("kinds");
    assert_eq!(harness.renderer.field_draws_grass_edge(), edge, "the edge is built where the tier draws it");
    let roots = [Vec3::new(-0.6, 0.0, 0.0), Vec3::new(0.5, 0.0, -0.4)];
    let plants = roots.map(|root| FieldInstance::new(root, 0, 255, 0, 0));
    let chunk = FieldChunk {
        kind: 0,
        roots_min: roots[0].min(roots[1]),
        roots_max: roots[0].max(roots[1]),
        instances: &plants,
        far: false,
    };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    harness.render();
    // The chunk takes its ground once (M6 G4d), on the first frame, where it is the ring's grass, the edge drawn and
    // the chunk reaching the ring's last band: its farthest root, under 4 m from the eye, does on the 5 and 8 m rings
    // and doesn't on the 60 m ring, whose band begins past 51 m.
    let taken = |harness: &Harness| harness.renderer.stats().foliage_field.grounds_taken;
    let banded = ring <= 8;
    assert_eq!(taken(&harness), u32::from(ring_grass && edge && banded), "the first frame takes the ground");
    let frame = harness.render();
    assert_eq!(taken(&harness), 0, "the second takes none");
    frame
}

#[test]
#[ignore = "needs a GPU"]
fn grass_takes_the_grounds_colour_toward_the_rings_edge() {
    // M6 G4b: the plants stand 3.3 and 3.6 m from the eye across red ground. Short of the ring's last band (a ring
    // of 60 m), the edge moves nothing: its frames are the frames without it, to the byte. With the ring at 8 m they
    // stand about halfway into the band (shares 0.59 and 0.55), and at 5 m most of the way to its edge (0.22 and
    // 0.17): each pixel of theirs that moves grows redder toward the ground, the more so nearer the edge. A kind
    // not of the ring never moves, though the edge is built beside the ring's grass.
    assert_eq!(
        plants_on_red_ground(true, 60, true).pixels,
        plants_on_red_ground(true, 60, false).pixels,
        "short of the band"
    );
    assert_eq!(
        plants_on_red_ground(false, 5, true).pixels,
        plants_on_red_ground(false, 5, false).pixels,
        "a kind not of the ring"
    );
    let redness = |pixel: Vec3| pixel.x / pixel.y.max(1e-3);
    let mut means = Vec::new();
    for ring in [8, 5] {
        let (kept, edged) = (plants_on_red_ground(true, ring, false), plants_on_red_ground(true, ring, true));
        let mut moved = Vec::new();
        for i in 0..SIDE * SIDE {
            let (x, y) = (i % SIDE, i / SIDE);
            if kept.pixels[i as usize] != edged.pixels[i as usize] {
                moved.push((kept.linear(x, y), edged.linear(x, y)));
            }
        }
        assert!(moved.len() > 20, "ring {ring}: {} pixels move", moved.len());
        let redder = moved.iter().filter(|(before, after)| redness(*after) > redness(*before)).count();
        assert!(redder * 10 >= moved.len() * 9, "ring {ring}: {redder} of {} grow redder", moved.len());
        means.push(moved.iter().map(|(_, after)| redness(*after)).sum::<f32>() / moved.len() as f32);
    }
    assert!(means[1] > means[0], "redder nearer the edge: {means:?}");
}

/// A chunk of the ring's grass across ground whose colour over it depends on the coarse map's level, `coarse_level`.
fn ring_on_striped_ground(coarse_level: u32) -> Harness {
    let defaults = RenderSettings::default();
    let mut harness = Harness::new(RenderSettings {
        msaa: Msaa::Off,
        temporal: false,
        shadows: None,
        foliage_field: FieldSettings { grass_ring: 5, grass_edge: true, ..FieldSettings::default() },
        terrain: TerrainSettings { coarse_level, ..defaults.terrain },
        ..defaults
    });
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    // Red, but for two columns 2 m each side of the middle, which every other sample falls on and every fourth misses.
    let mut ground = red_ground();
    let side = ground.shape.side() as usize;
    for (index, tile) in ground.tiles.iter_mut().enumerate() {
        let column = if index % 2 == 0 { side - 3 } else { 2 };
        tile.tint.iter_mut().skip(column).step_by(side).for_each(|tint| *tint = [0, 0, 255, 255]);
    }
    harness.renderer.set_terrain(Some(ground)).expect("the ground");
    let mesh = plant(&mut harness);
    let kind =
        FieldKind { mesh, casts_shadows: false, ring_grass: true, impostor: None, vine: false, palettes: 0 };
    harness.renderer.set_field_kinds(&[kind]).expect("kinds");
    let plants = [-3.0, -0.5, 0.5, 3.0].map(|x| FieldInstance::new(Vec3::X * x, 0, 255, 0, 0));
    let (roots_min, roots_max) = (Vec3::X * -3.0, Vec3::X * 3.0);
    let chunk = FieldChunk { kind: 0, roots_min, roots_max, instances: &plants, far: false };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    harness
}

/// A live tier change lays the terrain out again, on another coarse map, so the ring's grass takes its ground's colour
/// again: before, it kept the last tier's.
#[test]
#[ignore = "needs a GPU"]
fn the_rings_edge_takes_a_new_tiers_ground() {
    let mut fresh = ring_on_striped_ground(2);
    fresh.render();
    let mut changed = ring_on_striped_ground(1);
    changed.render();
    assert_ne!(changed.render().pixels, fresh.render().pixels, "the levels read other ground");
    let mut build = changed.renderer.build_tier(&changed.gpu, *fresh.renderer.settings()).expect("builds");
    for _ in 0..600 {
        if build.is_ready() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    changed.renderer.take_tier(build, None).expect("taken");
    let first = changed.render();
    let fresh = fresh.render();
    let moved = first.pixels.iter().zip(&fresh.pixels).filter(|(first, fresh)| first != fresh).count();
    assert_eq!(moved, 0, "of {} pixels", fresh.pixels.len());
    assert_eq!(changed.renderer.stats().foliage_field.grounds_taken, 1);
}

#[test]
#[ignore = "needs a GPU"]
fn the_field_builds_the_edge_only_once_its_kinds_hold_grass() {
    // M6 G4b: the field's surfaces are built without the grass ring's edge until kinds holding grass (or a load
    // declaring it) come, where the tier draws the edge; from then on it stays, as the trail's read does, so later
    // kinds without grass build nothing again. The tier's switch off builds none.
    let kinds = |harness: &mut Harness, ring_grass: bool| {
        let plant = plant(harness);
        let kind = FieldKind {
            mesh: plant,
            casts_shadows: false,
            ring_grass,
            impostor: None,
            vine: false,
            palettes: 0,
        };
        harness.renderer.set_field_kinds(&[kind]).expect("kinds");
        harness.render();
        harness.renderer.field_draws_grass_edge()
    };
    let field = |edge: bool| RenderSettings {
        foliage_field: FieldSettings { grass_edge: edge, ..FieldSettings::default() },
        ..RenderSettings::default()
    };
    let mut harness = Harness::new(field(true));
    assert!(!kinds(&mut harness, false), "no grass, no edge");
    assert!(kinds(&mut harness, true), "grass, the edge");
    let builds = |harness: &Harness| harness.renderer.stats().pipelines.first_use_builds;
    let before = builds(&harness);
    assert!(kinds(&mut harness, false), "kept past grass, as the trail's read is");
    assert_eq!(builds(&harness), before, "so kinds without grass build nothing again");
    let mut off = Harness::new(field(false));
    assert!(!kinds(&mut off, true), "the tier's switch off builds no edge");
}

#[test]
#[ignore = "needs a GPU"]
fn the_edge_reads_a_layer_past_the_tiers_arrays_as_its_stand_in() {
    // M6 G4b: ground painted with the sixth of six layers, red, whose stand-in (a tier holding four, as Mobile-Low
    // does) is the first, green. Holding all six, the ring's edge moves the blades toward red; holding four, toward
    // green, as terrain draws that ground (`terrain_drawn`), never past the four-layer array.
    let mut colors = [[128, 128, 128]; 6];
    colors[0] = [60, 200, 60];
    colors[5] = [230, 60, 60];
    let ground = || painted_ground(5, TerrainLook::plain(&colors));
    let redness = |pixel: Vec3| pixel.x / pixel.y.max(1e-3);
    for (held, redder) in [(None, true), (Some(4), false)] {
        let kept = plants_on(ground(), held, true, 5, false);
        let edged = plants_on(ground(), held, true, 5, true);
        let mut moved = 0;
        let mut toward = 0;
        for i in 0..SIDE * SIDE {
            let (x, y) = (i % SIDE, i / SIDE);
            if kept.pixels[i as usize] != edged.pixels[i as usize] {
                moved += 1;
                let (before, after) = (redness(kept.linear(x, y)), redness(edged.linear(x, y)));
                toward += usize::from((after > before) == redder);
            }
        }
        assert!(moved > 20, "holding {held:?}: {moved} pixels move");
        assert!(
            toward * 10 >= moved * 9,
            "holding {held:?}: {toward} of {moved} move toward the drawn layer"
        );
    }
}

#[test]
#[ignore = "needs a GPU"]
fn grass_lies_down_in_a_blast_and_reads_rest_off_its_buffer() {
    // M6 W15b: the ring's grass, swaying in a breeze, with a burst 2 m behind it on the ground, which writes a
    // flatten ring into grass's interaction buffer. The same breeze and burst blow on the grass with the trail
    // off, so what the trail adds is the difference: with nothing written the grass reads rest, exactly the
    // pixels of no trail; inside the blast's ring it lies away from it; and seen from 32 m (ten times as far,
    // as large), the plants and the blast lie outside the 32 m buffer about the eye and read rest.
    let breeze = WindField::new(Wind { direction: Vec3::X, strength: 1.0, gustiness: 0.0 });
    let mut blast = breeze;
    blast.push(WindVolume::burst(Vec3::new(0.0, 0.0, -2.0), 4.0, 10.0));
    let (on, off) = (GrassTrailSettings::default(), GrassTrailSettings::OFF);
    let grass = |air: WindField, trail: GrassTrailSettings, far: f32| {
        let (frame, stats) = plants_on_ground_in(Some(false), true, 60, (air, 0.4), trail, far);
        (frame.pixels, stats)
    };
    let (rest, stats) = grass(breeze, on, 1.0);
    assert_eq!(stats.grass_trail.bytes, 2 * 4 * 256 * 256, "{:?}", stats.grass_trail);
    assert_eq!(
        (stats.grass_trail.refills, stats.grass_trail.blast_writes),
        (1, 0),
        "{:?}",
        stats.grass_trail
    );
    assert_eq!(rest, grass(breeze, off, 1.0).0, "nothing written reads rest");
    let (blown, stats) = grass(blast, on, 1.0);
    assert_eq!(stats.grass_trail.blast_writes, 1, "{:?}", stats.grass_trail);
    let unblown = grass(blast, off, 1.0).0;
    let differ = blown.iter().zip(&unblown).filter(|(a, b)| a != b).count();
    assert!(differ > 0, "the blast's ring lays the grass down");
    let (far, stats) = grass(blast, on, 10.0);
    assert_eq!(
        stats.grass_trail.blast_writes, 0,
        "a blast off the buffer writes nothing: {:?}",
        stats.grass_trail
    );
    assert_eq!(far, grass(blast, off, 10.0).0, "grass off the buffer reads rest");
    // Where it lands: a smaller burst whose ring meets the left plant (0.78 m off) and misses the right one
    // (1.17 m off), so the trail is read at each plant's own root. The left plant lies away from it, leftward and
    // back; the right of the image, the right plant and the ground beyond it, stays as without the trail.
    let mut near_left = breeze;
    near_left.push(WindVolume::burst(Vec3::new(-0.1, 0.0, 0.6), 1.1, 10.0));
    let (pushed, unpushed) = (grass(near_left, on, 1.0).0, grass(near_left, off, 1.0).0);
    let differing: Vec<u32> =
        (0..SIDE * SIDE).filter(|&i| pushed[i as usize] != unpushed[i as usize]).map(|i| i % SIDE).collect();
    let (left, right) = (SIDE * 7 / 16, SIDE * 5 / 8);
    assert!(differing.iter().any(|&x| x < left), "the left plant lies down");
    assert!(differing.iter().all(|&x| x < right), "the right plant reads rest: {differing:?}");
    // A kind not of the ring reads no trail: its pipelines are built without it.
    let (casting, stats) = plants_on_ground_in(Some(true), true, 60, (blast, 0.4), on, 1.0);
    let (casting_off, _) = plants_on_ground_in(Some(true), true, 60, (blast, 0.4), off, 1.0);
    assert_eq!(stats.grass_trail.bytes, 0, "no grass, no buffer: {:?}", stats.grass_trail);
    assert_eq!(casting.pixels, casting_off.pixels, "trees and cover never read the trail");
}

/// A key that warms foliage's pipelines in [`PositionFormat::Float32`], as a zone's plants declare them.
fn foliage_key() -> sapphire_assets::PipelineKey {
    sapphire_assets::PipelineKey {
        family: sapphire_assets::material::MaterialFamily::Foliage,
        flags: sapphire_assets::material::MaterialFlags::empty(),
        format: PositionFormat::Float32,
        reflection: false,
    }
}

/// The plants of [`plants_on_ground_in`] in calm air, with velocity, as the field's grass (`field`) or as
/// entities of a load that declared grass's interaction buffer (M6 W15b, with `declare`), a character's body at
/// each of `walk`'s places, one a frame, frame `i` at `10 + i / 30` seconds; the frame at `lose` (an index into
/// `walk`) is prepared and lost. The last frame drawn, its velocity and the counters.
fn trail_walk(
    field: bool,
    declare: bool,
    trail: GrassTrailSettings,
    walk: &[(u32, Vec3)],
    lose: Option<usize>,
) -> (Frame, Vec<[u8; 4]>, sapphire_render::RenderStats) {
    trail_trip(field, declare, trail, walk, lose, None)
}

/// [`trail_walk`], and with `trip` (an index into `walk`) the field's kinds set and its cell placed again before
/// that frame, as a zone trip that lands the eye where it was does.
fn trail_trip(
    field: bool,
    declare: bool,
    trail: GrassTrailSettings,
    walk: &[(u32, Vec3)],
    lose: Option<usize>,
    trip: Option<usize>,
) -> (Frame, Vec<[u8; 4]>, sapphire_render::RenderStats) {
    let settings = RenderSettings {
        msaa: Msaa::Off,
        temporal: false,
        scene_velocity: true,
        shadows: Some(ShadowSettings::default()),
        grass_trail: trail,
        ..RenderSettings::default()
    };
    let mut harness = Harness::new(settings);
    harness.sun.direction = -Vec3::new(-1.0, 0.8, 0.3).normalize();
    harness.shadow_tint = Vec3::splat(0.2);
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    if declare {
        let inventory = sapphire_render::PipelineInventory {
            meshes: [foliage_key()].into_iter().collect(),
            foliage_field: true,
            grass_trail: true,
            ..sapphire_render::PipelineInventory::default()
        };
        harness.renderer.prewarm(&inventory);
    }
    let plant = plant(&mut harness);
    let roots = [Vec3::new(-0.6, 0.0, 0.0), Vec3::new(0.5, 0.0, -0.4)];
    let kind = FieldKind {
        mesh: plant,
        casts_shadows: false,
        ring_grass: true,
        impostor: None,
        vine: false,
        palettes: 0,
    };
    let plants: Vec<FieldInstance> =
        roots.iter().map(|&root| FieldInstance::new(root, 0, 255, 0, 0)).collect();
    let set_field = |renderer: &mut Renderer| {
        renderer.set_field_kinds(std::slice::from_ref(&kind)).expect("kinds");
        let chunk = FieldChunk {
            kind: 0,
            roots_min: roots[0].min(roots[1]),
            roots_max: roots[0].max(roots[1]),
            instances: &plants,
            far: false,
        };
        renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    };
    if field {
        set_field(&mut harness.renderer);
    } else {
        for root in roots {
            harness.add(
                plant,
                Mat4::from_scale_rotation_translation(Vec3::splat(2.0), glam::Quat::IDENTITY, root),
            );
        }
    }
    let ground = EnvironmentMaterial {
        base_color: [0.6, 0.6, 0.6, 1.0],
        specular_clamp: 0.0,
        wrap: 0.0,
        terminator: Terminator { width: 0.0, growth: 0.0, band: None },
        distance: DistanceStylization { start: 0.0, end: 0.0, desaturation: 0.0 },
        ..EnvironmentMaterial::default()
    };
    let ground = harness.material(&ground, &[]);
    let floor = harness.mesh(&mesh(vec![square(Vec3::ZERO, Vec3::Y, Vec3::X, 3.0)], None), &[ground]);
    harness.add(floor, Mat4::IDENTITY);
    let velocities = Readback::new(&harness.gpu, (SIDE, SIDE), 4);
    let mut last = None;
    for (index, &(frame, place)) in walk.iter().enumerate() {
        harness.time_seconds = 10.0 + f64::from(frame) / 30.0;
        harness.bodies = vec![CharacterBody::capsule(place, place + Vec3::Y * 1.4, 0.3)];
        if field && Some(index) == trip {
            set_field(&mut harness.renderer);
        }
        if Some(index) == lose {
            harness.lose();
            continue;
        }
        let reads: [Read<'_>; 1] = [(|t| t.velocity.expect("asked for"), &velocities)];
        last = Some(harness.render_reading(&reads));
    }
    (last.expect("a frame drawn"), velocities.texels(&harness.gpu), harness.renderer.stats())
}

/// M6 W15b, a fix after its review: a frame prepared and lost (a lost surface, `--draw-every`, a capture streaming
/// textures) leaves no trace in grass's interaction buffer: a body walking through the field's grass at 6 m/s, one
/// frame lost on the way with the body off its path by the right plant (as that frame's place, it would sweep the next
/// frame's footprint over that plant), draws the last frame and its velocity exactly as the same walk that never
/// prepared that frame. And the buffer's first frame gives its plants no velocity: nothing it reads is last frame's.
#[test]
#[ignore = "needs a GPU"]
fn a_lost_frame_leaves_no_trace_in_the_trail_and_its_first_frame_no_velocity() {
    let (on, off) = (GrassTrailSettings::default(), GrassTrailSettings::OFF);
    let mut walk: Vec<(u32, Vec3)> =
        (0..7).map(|i| (i, Vec3::new(-1.2 + 0.2 * i as f32, 0.0, 0.3))).collect();
    walk[3].1 = Vec3::new(0.3, 0.0, -0.2);
    let skipped: Vec<(u32, Vec3)> = walk.iter().copied().filter(|&(i, _)| i != 3).collect();
    let (lost, lost_velocity, stats) = trail_walk(true, false, on, &walk, Some(3));
    assert_eq!((stats.grass_trail.refills, stats.grass_trail.body_writes), (1, 1), "{:?}", stats.grass_trail);
    let (never, never_velocity, _) = trail_walk(true, false, on, &skipped, None);
    assert_eq!(lost.pixels, never.pixels, "the lost frame's footprint and clock left nothing");
    assert_eq!(lost_velocity, never_velocity, "velocity compares with the last frame that ran");
    let (unpushed, _, _) = trail_walk(true, false, off, &skipped, None);
    assert_ne!(never.pixels, unpushed.pixels, "the walk pushes the grass");
    // A body standing by the left plant, on the buffer's first frame: pushed, and still.
    let stand = [(0, Vec3::new(-0.6, 0.0, 0.35))];
    let (first, first_velocity, _) = trail_walk(true, false, on, &stand, None);
    let (unpushed, unpushed_velocity, _) = trail_walk(true, false, off, &stand, None);
    assert_ne!(first.pixels, unpushed.pixels, "the first frame pushes");
    // Read as numbers: a still pixel may hold either zero's sign, and WARP rounds a pushed plant's still velocity
    // to the smallest half float (2^-24) beside zero (line 43's CI). A velocity read from last frame's buffer
    // would be a whole frame's motion, many orders of magnitude over these two steps.
    const STILL: f32 = 2.0 / 16_777_216.0;
    let read = |texels: &[[u8; 4]]| texels.iter().map(|texel| rg16f(texel)).collect::<Vec<_>>();
    let (first, unpushed) = (read(&first_velocity), read(&unpushed_velocity));
    let moved: Vec<(usize, [f32; 2], [f32; 2])> = first
        .iter()
        .zip(&unpushed)
        .enumerate()
        .filter(|(_, (a, b))| (a[0] - b[0]).abs() > STILL || (a[1] - b[1]).abs() > STILL)
        .map(|(index, (a, b))| (index, *a, *b))
        .collect();
    assert!(
        moved.is_empty(),
        "and moves nothing: {} texels moved, the first {:?}",
        moved.len(),
        moved.first()
    );
}

/// M6 W15b, a fix after its review: a zone trip starts grass's interaction buffer over. A body walks through the
/// field's grass, then the field's kinds are set again (a trip whose eye lands where the last zone's was) and the body
/// stands well away: the frame draws exactly as a renderer's first frame with the body there, none of the walk's lane
/// left; without the trip, the lane still bends the grass.
#[test]
#[ignore = "needs a GPU"]
fn a_zone_trip_starts_the_trail_clean() {
    let on = GrassTrailSettings::default();
    let away = Vec3::new(2.5, 0.0, 2.5);
    let mut walk: Vec<(u32, Vec3)> =
        (0..5).map(|i| (i, Vec3::new(-1.0 + 0.2 * i as f32, 0.0, 0.1))).collect();
    walk.push((5, away));
    let (tripped, _, _) = trail_trip(true, false, on, &walk, None, Some(5));
    let (fresh, _, _) = trail_walk(true, false, on, &[(5, away)], None);
    assert_eq!(tripped.pixels, fresh.pixels, "the trip left no lane");
    let (stayed, _, _) = trail_walk(true, false, on, &walk, None);
    assert_ne!(stayed.pixels, fresh.pixels, "without a trip the lane stays");
}

/// M6 W15b, a fix after its review: entity foliage (the nature zone's meadow and clearing tufts) reads grass's
/// interaction buffer where a load declares it: a body in front of the right plant bends it, and its shadow, which
/// falls to the right, and leaves the left one as without the trail; undeclared, entities read nothing, and draw the
/// pixels of no trail.
#[test]
#[ignore = "needs a GPU"]
fn entity_foliage_bends_in_the_trail_a_load_declares() {
    let (on, off) = (GrassTrailSettings::default(), GrassTrailSettings::OFF);
    let stand = [(0, Vec3::new(0.5, 0.0, -0.05)), (1, Vec3::new(0.5, 0.0, -0.05))];
    let (pushed, _, stats) = trail_walk(false, true, on, &stand, None);
    assert_eq!((stats.grass_trail.refills, stats.grass_trail.body_writes), (1, 1), "{:?}", stats.grass_trail);
    let (unpushed, _, _) = trail_walk(false, true, off, &stand, None);
    let differing: Vec<u32> = (0..SIDE * SIDE)
        .filter(|&i| pushed.pixels[i as usize] != unpushed.pixels[i as usize])
        .map(|i| i % SIDE)
        .collect();
    assert!(differing.iter().any(|&x| x >= SIDE / 2), "the right plant bends");
    assert!(
        differing.iter().all(|&x| x >= SIDE * 7 / 16),
        "the left plant reads rest: {:?}",
        differing.iter().filter(|&&x| x < SIDE * 7 / 16).collect::<Vec<_>>()
    );
    let (undeclared, _, stats) = trail_walk(false, false, on, &stand, None);
    assert_eq!(stats.grass_trail.refills, 0, "{:?}", stats.grass_trail);
    assert_eq!(undeclared.pixels, unpushed.pixels, "undeclared, entities read no trail");
}

/// M6 W15b, a fix after its review: a load that declares grass's interaction buffer builds foliage's pipelines reading
/// it, and kinds without grass set after it (trees and cover alone) leave it so: nothing is built again, on the load's
/// thread or the frame's, and the trail goes on drawing for the entities that read it.
#[test]
#[ignore = "needs a GPU"]
fn kinds_without_grass_leave_a_declared_trail_as_it_is() {
    let mut harness = Harness::new(RenderSettings::default());
    let inventory = sapphire_render::PipelineInventory {
        meshes: [foliage_key()].into_iter().collect(),
        foliage_field: true,
        grass_trail: true,
        ..sapphire_render::PipelineInventory::default()
    };
    harness.renderer.prewarm(&inventory);
    let plant = plant(&mut harness);
    let builds = |harness: &Harness| harness.renderer.stats().pipelines.first_use_builds;
    let before = builds(&harness);
    let kind = FieldKind {
        mesh: plant,
        casts_shadows: true,
        ring_grass: false,
        impostor: None,
        vine: false,
        palettes: 0,
    };
    harness.renderer.set_field_kinds(&[kind]).expect("kinds");
    assert_eq!(builds(&harness), before, "kinds without grass build nothing again");
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    harness.add(plant, Mat4::IDENTITY);
    harness.bodies = vec![CharacterBody::capsule(Vec3::ZERO, Vec3::Y * 1.4, 0.3)];
    harness.render();
    harness.render();
    let stats = harness.renderer.stats();
    assert_eq!(stats.pipelines.first_use_builds, before, "nor does a frame: {:?}", stats.pipelines);
    assert_eq!((stats.grass_trail.refills, stats.grass_trail.body_writes), (1, 1), "{:?}", stats.grass_trail);
}

#[test]
#[ignore = "needs a GPU"]
fn kinds_that_cast_no_shadow_leave_the_ground_lit() {
    // Grass's kind casts no shadow on any tier: where casting plants' shadows fall, the ground
    // under plants of a kind that casts none is as bright as with no plants at all.
    let (casting, _) = plants_on_ground(Some(true), true);
    let (grass, stats) = plants_on_ground(Some(false), true);
    let (bare, _) = plants_on_ground(Some(false), false);
    assert_eq!(stats.foliage_field.caster_draws, 0, "{:?}", stats.foliage_field);
    assert!(stats.foliage_field.casters_left_out >= 1, "{:?}", stats.foliage_field);
    // The casting plants' shadows: pixels under half as bright as the same pixels under grass.
    let pixels = || (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y)));
    let shadowed: Vec<(u32, u32)> =
        pixels().filter(|&(x, y)| casting.linear(x, y).x < 0.5 * grass.linear(x, y).x).collect();
    assert!(shadowed.len() > 100, "casting plants shade the ground: {} pixels", shadowed.len());
    let lit = shadowed
        .iter()
        .filter(|&&(x, y)| (grass.linear(x, y) - bare.linear(x, y)).abs().max_element() < 0.01);
    let lit = lit.count();
    // The rest are the far plant's own cards, which the near one shades when it casts.
    assert!(lit * 5 >= shadowed.len() * 4, "grass leaves {lit} of {} lit as bare ground", shadowed.len());
}

#[test]
#[ignore = "needs a GPU"]
fn a_field_chunk_out_of_view_draws_nothing() {
    let mut harness = Harness::exact();
    let plant = plant(&mut harness);
    harness
        .renderer
        .set_field_kinds(&[FieldKind {
            mesh: plant,
            casts_shadows: true,
            ring_grass: false,
            impostor: None,
            vine: false,
            palettes: 0,
        }])
        .expect("kinds");
    // A chunk behind the camera at z = 2, looking down -z.
    let behind = [FieldInstance::new(Vec3::new(0.0, -0.4, 4.0), 0, 0, 0, 0)];
    let at = Vec3::from(behind[0].position);
    harness
        .renderer
        .place_field_cell(
            [0, 0],
            &[FieldChunk { kind: 0, roots_min: at, roots_max: at, instances: &behind, far: false }],
        )
        .expect("a cell");
    let frame = harness.render();
    let counters = harness.renderer.stats().foliage_field;
    assert_eq!((counters.chunks_tested, counters.chunks_culled, counters.draws), (1, 1, 0), "{counters:?}");
    assert!(frame.pixels.iter().all(|pixel| pixel[..3] == [0, 0, 0]), "nothing drawn");
    // Moved in front of the camera, it draws.
    let ahead = [FieldInstance::new(Vec3::new(0.0, -0.4, 0.0), 0, 0, 0, 0)];
    let at = Vec3::from(ahead[0].position);
    harness
        .renderer
        .place_field_cell(
            [0, 0],
            &[FieldChunk { kind: 0, roots_min: at, roots_max: at, instances: &ahead, far: false }],
        )
        .expect("a cell");
    let frame = harness.render();
    let counters = harness.renderer.stats().foliage_field;
    assert_eq!((counters.chunks_drawn, counters.draws), (1, 2), "{counters:?}");
    assert!(frame.pixels.iter().any(|pixel| pixel[..3] != [0, 0, 0]), "the plant drawn");
}

#[test]
#[ignore = "needs a GPU"]
fn field_plants_in_a_breeze_draw_the_fresh_held_cascades_every_frame() {
    use sapphire_render::CascadeCache;
    // Held, as every tier ships: a still camera keeps the cascades' maps, but plants the wind moves
    // change the fresh ones every frame, as a windy instance does. Field plants alone, no instance,
    // so no cascade is skipped as empty either. Far trees (M6 W16c) cast nothing, so a field of them
    // alone keeps the maps however the wind moves them.
    let drawn = |response: WindResponse, far: bool| -> Vec<u32> {
        let shadows = ShadowSettings { cache: CascadeCache::Held, ..ShadowSettings::default() };
        let settings = RenderSettings {
            msaa: Msaa::Off,
            temporal: false,
            shadows: Some(shadows),
            ..RenderSettings::default()
        };
        let mut harness = Harness::new(settings);
        harness.wind = WindField::new(Wind { direction: Vec3::X, strength: 1.0, gustiness: 0.0 });
        harness.sun.direction = -Vec3::new(-1.0, 0.8, 0.3).normalize();
        harness.camera =
            CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
        let map =
            card_map(&harness.gpu, |u, v| if (u - 0.5).abs() + (v - 0.5).abs() < 0.45 { 1.0 } else { 0.0 });
        let leaves = harness.material(&flat(0.5, 0.5, response), &[(CARD, &map)]);
        let data = stored(FoliageVertex {
            sway: 1.0,
            bend: 0.0,
            flutter: 0.0,
            phase: 0.0,
            gradient: 0.6,
            hang: 0.0,
        });
        let crown = square(Vec3::new(0.0, 0.6, 0.0), Vec3::new(-0.2, 0.1, 1.0).normalize(), Vec3::X, 0.3);
        let plant = harness.mesh(&mesh(vec![crown], Some(data)), &[leaves]);
        harness
            .renderer
            .set_field_kinds(&[FieldKind {
                mesh: plant,
                casts_shadows: true,
                ring_grass: false,
                impostor: None,
                vine: false,
                palettes: 0,
            }])
            .expect("kinds");
        let roots = [Vec3::new(-0.6, 0.0, 0.0), Vec3::new(0.5, 0.0, -0.4)];
        let plants: Vec<FieldInstance> =
            roots.iter().map(|&root| FieldInstance::new(root, 0, 255, 0, 0)).collect();
        let (roots_min, roots_max) = (roots[0].min(roots[1]), roots[0].max(roots[1]));
        let chunk = FieldChunk { kind: 0, roots_min, roots_max, instances: &plants, far };
        harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
        (0..6)
            .map(|_| {
                harness.time_seconds += 0.1;
                harness.render();
                harness.renderer.stats().shadows.cascades_drawn
            })
            .collect()
    };
    let still = drawn(STILL, false);
    assert_eq!(still[4..], [0, 0], "still plants: the held maps stay drawn: {still:?}");
    let swaying = drawn(WindResponse { sway: 0.4, ..STILL }, false);
    assert!(swaying.iter().all(|&drawn| drawn >= 2), "the two fresh cascades every frame: {swaying:?}");
    let far = drawn(WindResponse { sway: 0.4, ..STILL }, true);
    assert_eq!(far[4..], [0, 0], "swaying far trees: the held maps stay drawn: {far:?}");
}

/// M6 W28c: a field chunk's change of level leaves stale only the kept maps it reaches, and the maps it leaves
/// hold what drawing them again would. Two renderers walk the same view 1.9 m back from a pair of still plants,
/// whose chunk (its roots' box and their reach, 3.3 m) passes its first switch (1 m), while another pair 67 m
/// ahead passes its second (69 m): one restales every cascade at each change (`cast_masks` off, as before), one
/// only those the change reaches. Under the same fits (held, the cached ones the whole walk) their maps agree
/// texel for texel every frame, and the second draws fewer cached cascades again.
#[test]
#[ignore = "needs a GPU"]
fn a_field_chunks_change_of_level_draws_again_only_the_kept_maps_it_reaches() {
    use sapphire_render::CascadeCache;
    /// Each frame's cached cascades drawn again, cascades the field restaled, and every cascade's fit and map.
    type Walked = Vec<(u32, u32, Vec<([f32; 8], Vec<f32>)>)>;
    let walk = |cast_masks: bool| -> Walked {
        let shadows = ShadowSettings {
            resolution: 1024,
            spots: 0,
            cache: CascadeCache::Held,
            ..ShadowSettings::default()
        };
        let mut settings = RenderSettings {
            msaa: Msaa::Off,
            temporal: false,
            shadows: Some(shadows),
            ..RenderSettings::default()
        };
        settings.foliage_field.level_distances = [1, 69, 100];
        settings.foliage_field.cast_masks = cast_masks;
        let mut harness = Harness::new(settings);
        harness.sun.direction = -Vec3::new(-1.0, 0.8, 0.3).normalize();
        let map = card_map(&harness.gpu, |_, _| 1.0);
        let leaf = harness.material(&flat(0.5, 0.0, STILL), &[(CARD, &map)]);
        let data = stored(FoliageVertex {
            sway: 0.0,
            bend: 0.0,
            flutter: 0.0,
            phase: 0.0,
            gradient: 0.6,
            hang: 0.0,
        });
        // Three levels, each a smaller card, so a map drawn at another level holds other depths.
        let facing = Vec3::new(-0.2, 0.1, 1.0).normalize();
        let cards = [0.6, 0.45, 0.3].map(|half| square(Vec3::new(0.0, 0.8, 0.0), facing, Vec3::X, half));
        let mut built = mesh(cards.to_vec(), Some(data));
        let (parts, vertex_count) = (built.lods[0].submeshes.clone(), built.lods[0].vertex_count);
        built.lods = (parts.iter().enumerate())
            .map(|(level, &part)| Lod {
                vertex_count,
                error: 0.01 * level as f32,
                submeshes: vec![Submesh { material: 0, ..part }],
            })
            .collect();
        let plant = harness.mesh(&built, &[leaf, leaf, leaf]);
        let kind = FieldKind {
            mesh: plant,
            casts_shadows: true,
            ring_grass: false,
            impostor: None,
            vine: false,
            palettes: 0,
        };
        harness.renderer.set_field_kinds(&[kind]).expect("kinds");
        for (cell, z) in [(0, 0.0), (1, -67.0)] {
            let roots = [Vec3::new(-1.5, 0.0, z), Vec3::new(1.5, 0.0, z)];
            let plants: Vec<FieldInstance> =
                roots.iter().map(|&root| FieldInstance::new(root, 0, 255, 0, 0)).collect();
            let chunk = FieldChunk {
                kind: 0,
                roots_min: roots[0],
                roots_max: roots[1],
                instances: &plants,
                far: false,
            };
            harness.renderer.place_field_cell([cell, 0], &[chunk]).expect("a cell");
        }
        (0..48)
            .map(|frame| {
                let z = 3.6 + 0.06 * (frame.clamp(8, 40) - 8) as f32;
                harness.camera = CameraData::look_at(
                    Vec3::new(0.0, 1.6, z),
                    Vec3::new(0.0, 0.8, z - 24.0),
                    Vec3::Y,
                    0.9,
                    1.0,
                    0.05,
                );
                harness.time_seconds += 1.0 / 60.0;
                harness.render();
                let stats = harness.renderer.stats().shadows;
                (stats.cached_redrawn, stats.field_restaled, harness.renderer.shadow_cascades())
            })
            .collect()
    };
    let (every, reached) = (walk(false), walk(true));
    let (mut compared, mut restaled, mut redrawn) = (0, [0; 2], [0; 2]);
    for (frame, (every, reached)) in every.iter().zip(&reached).enumerate() {
        for (index, (every, reached)) in every.2.iter().zip(&reached.2).enumerate() {
            assert_eq!(every.0, reached.0, "frame {frame}, cascade {index}: one view, one fit");
            let same = every.1.iter().zip(&reached.1).all(|(a, b)| a.to_bits() == b.to_bits());
            assert!(same, "frame {frame}, cascade {index}: the maps differ");
            compared += 1;
        }
        restaled = [restaled[0] + every.1, restaled[1] + reached.1];
        redrawn = [redrawn[0] + every.0, redrawn[1] + reached.0];
    }
    assert_eq!(compared, 48 * 4);
    // Each pair's chunk changes level once: every cascade restaled twice without the masks (8), and with them
    // the near pair's fresh cascade and the far pair's cached one (2).
    assert_eq!(restaled, [8, 2], "restaled, every and reached");
    assert!(redrawn[1] < redrawn[0], "cached cascades drawn again, every and reached: {redrawn:?}");
}

/// M6 W28e: the field's lean vertex work draws every pass as the work as shipped does here. Two renderers, one with
/// the work as shipped ([`FieldVertex::SHIPPED`]), one with the tiers' ([`FieldVertex::LEAN`]), walk a body through a
/// field of grass and of bushes that cast, 441 chunks in turn of the two kinds (so each kind's draws search hundreds
/// of runs, through their tables), plants of every scale swaying in a breeze, seen from 20 m with the field running
/// past the view's sides, beyond the trail's square there: the main pass's pixels, the prepass's velocity and every
/// cascade's map agree bit for bit every frame, while the lean renderer finds runs through tables and reads the
/// trail's buffer only inside its square.
#[test]
#[ignore = "needs a GPU"]
fn the_fields_lean_vertex_work_draws_every_pass_as_shipped() {
    type Walked = Vec<(Vec<[u8; 4]>, Vec<[u8; 4]>, Vec<([f32; 8], Vec<f32>)>)>;
    let walk = |vertex: FieldVertex| -> (Walked, sapphire_render::FieldStats) {
        let shadows = ShadowSettings { resolution: 1024, spots: 0, ..ShadowSettings::default() };
        let settings = RenderSettings {
            msaa: Msaa::Off,
            temporal: false,
            scene_velocity: true,
            shadows: Some(shadows),
            foliage_field: FieldSettings { vertex, ..FieldSettings::default() },
            ..RenderSettings::default()
        };
        let mut harness = Harness::new(settings);
        harness.wind = WindField::new(Wind { direction: Vec3::X, strength: 1.0, gustiness: 0.0 });
        harness.sun.direction = -Vec3::new(-1.0, 0.8, 0.3).normalize();
        harness.shadow_tint = Vec3::splat(0.2);
        harness.camera = CameraData::look_at(
            Vec3::new(0.0, 3.0, 20.0),
            Vec3::new(0.0, 0.0, -6.0),
            Vec3::Y,
            0.9,
            1.0,
            0.05,
        );
        let plant = plant_swaying(&mut harness, 0.1);
        let kind = |grass: bool| FieldKind {
            mesh: plant,
            casts_shadows: !grass,
            ring_grass: grass,
            impostor: None,
            vine: false,
            palettes: 0,
        };
        harness.renderer.set_field_kinds(&[kind(true), kind(false)]).expect("kinds");
        let rows: Vec<(u32, Vec<FieldInstance>)> = (0..21 * 21)
            .map(|at: i32| {
                let (i, j) = (at % 21, at / 21);
                let root = Vec3::new(-20.0 + 2.0 * i as f32, 0.0, -30.0 + 2.0 * j as f32);
                let scale = |k: i32| [0, 128, 255, 255][((i * 37 + j * 11 + k) % 4) as usize];
                let plants = [0, 1].map(|k| {
                    let place = root + Vec3::new(0.7 * k as f32, 0.0, 0.3 * k as f32);
                    FieldInstance::new(place, (i * 29 + k * 90) as u8, scale(k), 0, 0)
                });
                ((at % 2) as u32, plants.to_vec())
            })
            .collect();
        let chunks: Vec<FieldChunk<'_>> = rows
            .iter()
            .map(|(kind, plants)| FieldChunk {
                kind: *kind,
                roots_min: Vec3::from(plants[0].position).min(Vec3::from(plants[1].position)),
                roots_max: Vec3::from(plants[0].position).max(Vec3::from(plants[1].position)),
                instances: plants,
                far: false,
            })
            .collect();
        harness.renderer.place_field_cell([0, 0], &chunks).expect("a cell");
        let ground = EnvironmentMaterial {
            base_color: [0.6, 0.6, 0.6, 1.0],
            specular_clamp: 0.0,
            wrap: 0.0,
            terminator: Terminator { width: 0.0, growth: 0.0, band: None },
            distance: DistanceStylization { start: 0.0, end: 0.0, desaturation: 0.0 },
            ..EnvironmentMaterial::default()
        };
        let ground = harness.material(&ground, &[]);
        let floor = harness
            .mesh(&mesh(vec![square(Vec3::new(0.0, 0.0, -10.0), Vec3::Y, Vec3::X, 30.0)], None), &[ground]);
        harness.add(floor, Mat4::IDENTITY);
        let velocities = Readback::new(&harness.gpu, (SIDE, SIDE), 4);
        let walked = (0..6)
            .map(|frame| {
                harness.time_seconds = 10.0 + f64::from(frame) / 30.0;
                let place = Vec3::new(-1.0 + 0.2 * frame as f32, 0.0, 6.0);
                harness.bodies = vec![CharacterBody::capsule(place, place + Vec3::Y * 1.4, 0.3)];
                let reads: [Read<'_>; 1] = [(|t| t.velocity.expect("asked for"), &velocities)];
                let drawn = harness.render_reading(&reads);
                (drawn.pixels, velocities.texels(&harness.gpu), harness.renderer.shadow_cascades())
            })
            .collect();
        (walked, harness.renderer.stats().foliage_field)
    };
    let ((shipped, as_shipped), (lean, leaned)) = (walk(FieldVertex::SHIPPED), walk(FieldVertex::LEAN));
    for (frame, (shipped, lean)) in shipped.iter().zip(&lean).enumerate() {
        assert!(shipped.0 == lean.0, "frame {frame}: the main pass's pixels differ");
        assert!(shipped.1 == lean.1, "frame {frame}: the velocity differs");
        assert_eq!(shipped.2.len(), lean.2.len());
        for (index, (shipped, lean)) in shipped.2.iter().zip(&lean.2).enumerate() {
            assert_eq!(shipped.0, lean.0, "frame {frame}, cascade {index}: one view, one fit");
            let same = shipped.1.iter().zip(&lean.1).all(|(a, b)| a.to_bits() == b.to_bits());
            assert!(same, "frame {frame}, cascade {index}: the maps differ");
        }
    }
    let drawn = shipped.last().expect("frames").0.iter().filter(|pixel| pixel[..3] != [0, 0, 0]).count();
    assert!(drawn > (SIDE * SIDE / 4) as usize, "the field drawn: {drawn} pixels");
    assert_eq!(as_shipped.run_tables, 0, "{as_shipped:?}");
    assert!(leaned.run_tables > 0, "{leaned:?}");
    assert_eq!((leaned.chunks_drawn, leaned.draws), (as_shipped.chunks_drawn, as_shipped.draws));
    assert_eq!(leaned.caster_draws, as_shipped.caster_draws);
}

/// An octahedron of radii `radii` about `center`, wound outward: a closed low hull.
fn octahedron(center: Vec3, radii: Vec3) -> (Vec<Vertex>, Vec<u32>) {
    let directions = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z];
    let vertices = directions.iter().map(|&d| vertex(center + d * radii, d, [0.5, 0.5])).collect();
    // (+x or -x, +y or -y, +z or -z) per face, wound outward.
    let indices = vec![0, 2, 4, 0, 5, 2, 0, 4, 3, 0, 3, 5, 1, 4, 2, 1, 2, 5, 1, 3, 4, 1, 5, 3];
    (vertices, indices)
}

/// A crown of nine alpha-tested cards (diamonds on their map) about 0.6 m up, and, with `proxy`, an
/// octahedron round them as its canopy proxy (M6 G3), in the leaves' slot.
fn crown(harness: &mut Harness, proxy: bool) -> MeshHandle {
    let map = card_map(&harness.gpu, |u, v| if (u - 0.5).abs() + (v - 0.5).abs() < 0.45 { 1.0 } else { 0.0 });
    let leaves = harness.material(&flat(0.5, 0.5, STILL), &[(CARD, &map)]);
    let data =
        stored(FoliageVertex { sway: 0.0, bend: 0.0, flutter: 0.0, phase: 0.0, gradient: 0.6, hang: 0.0 });
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for index in 0..9 {
        let (i, j) = ((index % 3) as f32 - 1.0, (index / 3) as f32 - 1.0);
        let normal = Vec3::new(0.3 * i, 0.4, 1.0).normalize();
        let (card, card_indices) = square(Vec3::new(0.2 * i, 0.6 + 0.15 * j, 0.1 * j), normal, Vec3::X, 0.16);
        let first = vertices.len() as u32;
        vertices.extend(card);
        indices.extend(card_indices.into_iter().map(|at| first + at));
    }
    let hull = octahedron(Vec3::new(0.0, 0.6, 0.0), Vec3::new(0.36, 0.3, 0.2));
    let mut built = mesh(vec![(vertices, indices), hull], Some(data));
    let hull = built.lods[0].submeshes.pop().expect("the hull's part");
    if proxy {
        built.proxy = Some(Submesh { material: 0, ..hull });
    }
    harness.mesh(&built, &[leaves, leaves])
}

/// The crown of [`crown`] (with its proxy) as two field plants on lit ground, the sun low from the
/// left, the field casting proxies or not, into the cascades whose slices begin `distance` metres off or
/// farther: the frame and its stats, at the second frame.
fn crown_shadows(proxies: bool, distance: u32) -> (Frame, sapphire_render::RenderStats) {
    let mut settings = RenderSettings {
        msaa: Msaa::Off,
        temporal: false,
        shadows: Some(ShadowSettings::default()),
        ..RenderSettings::default()
    };
    settings.foliage_field.proxies = proxies;
    settings.foliage_field.proxy_distance = distance;
    let mut harness = Harness::new(settings);
    harness.sun.direction = -Vec3::new(-1.0, 0.8, 0.3).normalize();
    harness.shadow_tint = Vec3::splat(0.2);
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    let crown = crown(&mut harness, true);
    harness
        .renderer
        .set_field_kinds(&[FieldKind {
            mesh: crown,
            casts_shadows: true,
            ring_grass: false,
            impostor: None,
            vine: false,
            palettes: 0,
        }])
        .expect("kinds");
    let roots = [Vec3::new(-0.6, 0.0, 0.0), Vec3::new(0.5, 0.0, -0.4)];
    let plants: Vec<FieldInstance> =
        roots.iter().map(|&root| FieldInstance::new(root, 0, 255, 0, 0)).collect();
    let chunk = FieldChunk {
        kind: 0,
        roots_min: roots[0].min(roots[1]),
        roots_max: roots[0].max(roots[1]),
        instances: &plants,
        far: false,
    };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    let ground = EnvironmentMaterial {
        base_color: [0.6, 0.6, 0.6, 1.0],
        specular_clamp: 0.0,
        wrap: 0.0,
        terminator: Terminator { width: 0.0, growth: 0.0, band: None },
        distance: DistanceStylization { start: 0.0, end: 0.0, desaturation: 0.0 },
        ..EnvironmentMaterial::default()
    };
    let ground = harness.material(&ground, &[]);
    let floor = harness.mesh(&mesh(vec![square(Vec3::ZERO, Vec3::Y, Vec3::X, 3.0)], None), &[ground]);
    harness.add(floor, Mat4::IDENTITY);
    harness.render();
    let frame = harness.render();
    (frame, harness.renderer.stats())
}

#[test]
#[ignore = "needs a GPU"]
fn a_canopy_proxy_casts_the_cards_shadow_within_the_bound_on_lit_ground() {
    let (cards, stats) = crown_shadows(false, 0);
    let counters = stats.foliage_field;
    assert!(
        counters.proxy_casters == 0 && counters.card_casters >= 2,
        "proxies off, cards cast: {counters:?}"
    );
    // Into every cascade, as G3 built them: this ground is a few metres off, nearer than the tiers cast them.
    let (proxies, stats) = crown_shadows(true, 0);
    let counters = stats.foliage_field;
    assert!(counters.proxy_casters >= 2 && counters.card_casters == 0, "{counters:?}");
    // The main view draws the cards either way; only the shadows differ.
    let differing = cards.pixels.iter().zip(&proxies.pixels).filter(|(a, b)| a != b).count();
    assert!(differing > 0, "the proxy casts in the cards' place");
    // Shadowed ground: pixels under half the lit ground's brightness, where nothing else is drawn.
    let lit = cards.linear(SIDE - 4, SIDE - 4).x;
    let shadowed = |frame: &Frame| -> Vec<bool> {
        (0..SIDE * SIDE).map(|i| frame.linear(i % SIDE, i / SIDE).x < 0.5 * lit).collect()
    };
    let (by_cards, by_proxies) = (shadowed(&cards), shadowed(&proxies));
    let count = |set: &[bool]| set.iter().filter(|&&s| s).count();
    let both = by_cards.iter().zip(&by_proxies).filter(|&(&a, &b)| a && b).count();
    let either = by_cards.iter().zip(&by_proxies).filter(|&(&a, &b)| a || b).count();
    let (card_count, proxy_count) = (count(&by_cards), count(&by_proxies));
    eprintln!("shadowed by cards {card_count}, by proxies {proxy_count}, both {both}, either {either}");
    assert!(card_count > 100, "the cards cast: {card_count}");
    // A soft blob where the cards' diamonds are: four fifths of either shadow is both (0.87 measured on
    // Metal), and the proxy's no more than 30% larger or 10% smaller (1.10).
    assert!(both * 10 >= either * 8, "overlap {both} of {either}");
    let ratio = proxy_count as f32 / card_count as f32;
    assert!((0.9..=1.3).contains(&ratio), "the proxy's shadow {ratio}× the cards'");

    // The tiers' distance (M6 line 51): the cascades this ground reads begin nearer than it, so they cast the
    // cards, and the ground is shadowed as by the cards.
    let (tiers, stats) = crown_shadows(true, sapphire_render::foliage_field::PROXY_DISTANCE);
    assert!(stats.foliage_field.card_casters >= 2, "{:?}", stats.foliage_field);
    let by_tiers = shadowed(&tiers);
    let alike = by_tiers.iter().zip(&by_cards).filter(|(a, b)| a == b).count();
    assert!(
        alike * 1000 >= by_cards.len() * 999,
        "{alike} of {} pixels shadowed as by the cards",
        by_cards.len()
    );
}

/// An upright card 2 m tall in the plane x = 0 as a field plant (or, not `field`, as an entity), alpha-tested to a
/// diamond, with `data` as its wind weights under `response` in a steady wind, its shadow cast toward -x by a sun
/// 45° up, seen from `height` straight above the shadow (so its receivers are that far away) through a lens
/// framing 5 m across. The frames at two times a third of a second apart.
fn swaying_card_shadow(
    height: f32,
    data: FoliageVertex,
    response: WindResponse,
    field: bool,
) -> (Frame, Frame) {
    let shadows = ShadowSettings { cached_cascades: 0, ..ShadowSettings::default() };
    let settings = RenderSettings {
        msaa: Msaa::Off,
        temporal: false,
        shadows: Some(shadows),
        ..RenderSettings::default()
    };
    let mut harness = Harness::new(settings);
    harness.wind = WindField::new(Wind { direction: Vec3::Z, strength: 1.0, gustiness: 0.0 });
    harness.sun.direction = -Vec3::new(1.0, 1.0, 0.0).normalize();
    harness.shadow_tint = Vec3::splat(0.2);
    let fov = 2.0 * (2.5 / height).atan();
    harness.camera = CameraData::look_at(
        Vec3::new(-1.0, height, 0.0),
        Vec3::new(-1.0, 0.0, 0.0),
        Vec3::NEG_Z,
        fov,
        1.0,
        0.05,
    );
    let map = card_map(&harness.gpu, |u, v| if (u - 0.5).abs() + (v - 0.5).abs() < 0.45 { 1.0 } else { 0.0 });
    let leaves = harness.material(&flat(0.5, 0.5, response), &[(CARD, &map)]);
    let card = mesh(vec![square(Vec3::new(0.0, 1.0, 0.0), Vec3::X, Vec3::Z, 1.0)], Some(stored(data)));
    let card = harness.mesh(&card, &[leaves]);
    if field {
        // A field plant at its root, scale byte 128 (1.003): the field's casters drop flutter.
        harness
            .renderer
            .set_field_kinds(&[FieldKind {
                mesh: card,
                casts_shadows: true,
                ring_grass: false,
                impostor: None,
                vine: false,
                palettes: 0,
            }])
            .expect("kinds");
        let plant = [FieldInstance::new(Vec3::ZERO, 0, 128, 0, 0)];
        let chunk = FieldChunk {
            kind: 0,
            roots_min: Vec3::ZERO,
            roots_max: Vec3::ZERO,
            instances: &plant,
            far: false,
        };
        harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    } else {
        // An entity's caster keeps flutter in every cascade.
        harness.add(card, Mat4::IDENTITY);
    }
    let ground = EnvironmentMaterial {
        base_color: [0.6, 0.6, 0.6, 1.0],
        specular_clamp: 0.0,
        wrap: 0.0,
        terminator: Terminator { width: 0.0, growth: 0.0, band: None },
        distance: DistanceStylization { start: 0.0, end: 0.0, desaturation: 0.0 },
        ..EnvironmentMaterial::default()
    };
    let ground = harness.material(&ground, &[]);
    let floor = harness.mesh(&mesh(vec![square(Vec3::ZERO, Vec3::Y, Vec3::X, 6.0)], None), &[ground]);
    harness.add(floor, Mat4::IDENTITY);
    harness.time_seconds = 3.0;
    harness.render();
    let first = harness.render();
    harness.time_seconds += 0.33;
    let second = harness.render();
    (first, second)
}

/// Pixels whose ground lies at x below -0.5, away from the card itself: only its shadow there.
fn shadow_pixels_differ(first: &Frame, second: &Frame) -> usize {
    (0..SIDE * SIDE)
        .filter(|&i| {
            let (x, y) = (i % SIDE, i / SIDE);
            let (eye, ray) = first.rays()(x, y);
            let ground = eye + ray * (-eye.y / ray.y);
            ground.x < -0.5 && first.pixels[i as usize] != second.pixels[i as usize]
        })
        .count()
}

#[test]
#[ignore = "needs a GPU"]
fn a_caster_past_the_first_cascade_sways_and_bends_but_does_not_flutter() {
    let flutter = FoliageVertex { sway: 0.0, bend: 0.0, flutter: 1.0, phase: 0.3, gradient: 0.6, hang: 0.0 };
    let sway = FoliageVertex { sway: 1.0, bend: 0.0, flutter: 0.0, phase: 0.3, gradient: 0.6, hang: 0.0 };
    let fluttering = WindResponse { flutter: 0.15, flutter_frequency: 2.0, ..STILL };
    let swaying = WindResponse { sway: 0.3, ..STILL };
    // Near (the first cascade): the shadow flutters.
    let (a, b) = swaying_card_shadow(2.5, flutter, fluttering, true);
    assert!(shadow_pixels_differ(&a, &b) > 20, "the first cascade keeps flutter");
    // Far (past the first cascade): the same card as an entity, whose caster keeps flutter, shows the flutter
    // would move the far shadow; the field's drops it, but sway still moves it.
    let (a, b) = swaying_card_shadow(40.0, flutter, fluttering, false);
    let control = shadow_pixels_differ(&a, &b);
    assert!(control > 20, "the far cascade can show flutter: {control}");
    let (a, b) = swaying_card_shadow(40.0, flutter, fluttering, true);
    assert_eq!(shadow_pixels_differ(&a, &b), 0, "past the first cascade a field caster drops flutter");
    let (a, b) = swaying_card_shadow(40.0, sway, swaying, true);
    assert!(shadow_pixels_differ(&a, &b) > 20, "and keeps its sway");
}

/// A load that declares the field (M6 G2b, `PipelineInventory::foliage_field`) has built its pipelines for the
/// foliage formats its keys name on the warm-up's threads, its `Field` step's, before a zone sets its kinds, so
/// setting them builds nothing on the frame's thread; one that doesn't builds them there, each a first use.
#[test]
#[ignore = "needs a GPU"]
fn a_field_the_inventory_declares_is_built_before_its_kinds_are_set() {
    use sapphire_assets::PipelineKey;
    use sapphire_assets::material::{MaterialFamily, MaterialFlags};
    use sapphire_render::PipelineInventory;
    let key = PipelineKey {
        family: MaterialFamily::Foliage,
        flags: MaterialFlags::empty(),
        format: PositionFormat::Float32,
        reflection: false,
    };
    // And on a renderer whose main pass tests `Equal` against the scene prepass's depth (M6 W28a): the field's twins
    // and the impostor's, and the impostor's prepass piece, warmed alike.
    let equal = RenderSettings {
        msaa: Msaa::Off,
        temporal: true,
        main_depth: MainDepth::FromPrepass,
        ..RenderSettings::default()
    };
    let mut fields = Vec::new();
    for settings in [RenderSettings::default(), equal] {
        let (mut warmed, mut on_frame) = ([0; 2], [0; 2]);
        let mut field = 0;
        for declared in [true, false] {
            let mut harness = Harness::new(settings);
            let inventory = PipelineInventory {
                meshes: [key].into_iter().collect(),
                foliage_field: declared,
                ..PipelineInventory::default()
            };
            harness.renderer.prewarm(&inventory);
            let pipelines = harness.renderer.stats().pipelines;
            warmed[usize::from(declared)] = pipelines.warmed_off_frame;
            // What the prewarm built on the frame's thread: `warm_in`'s fallback, had the warm-up's step been dropped.
            on_frame[usize::from(declared)] = pipelines.prewarmed - pipelines.warmed_off_frame;
            let plant = plant(&mut harness);
            let before = harness.renderer.stats().pipelines.first_use_builds;
            let impostor = Some(disc_atlas(&harness.gpu, 0.16));
            harness
                .renderer
                .set_field_kinds(&[FieldKind {
                    mesh: plant,
                    casts_shadows: true,
                    ring_grass: false,
                    impostor,
                    vine: false,
                    palettes: 0,
                }])
                .expect("kinds");
            let built = harness.renderer.stats().pipelines.first_use_builds - before;
            if declared {
                assert_eq!(built, 0, "the inventory built the field's pipelines");
                field = harness.renderer.stats().foliage_field.pipelines;
            } else {
                assert!(built > 0, "undeclared, the field builds on the frame's thread");
            }
        }
        // Off the frame: the warm-up's step built and adopted every one, and its frame-thread fallback built none.
        assert!(field > 0);
        assert_eq!(
            warmed[1] - warmed[0],
            field,
            "the field's pipelines, each built on the warm-up's threads"
        );
        assert_eq!(
            on_frame[1], on_frame[0],
            "the field's step adopted, not dropped and built again on the thread"
        );
        fields.push(field);
    }
    let ties = Harness::exact().gpu.caps().depth32float_stencil8;
    // The scene prepass's pieces the temporal AA reads, each coverage's; and where the main pass may test `Equal`,
    // each coverage's `Equal` twin and the impostor's, and the impostor's prepass piece (M6 W28a: built only there).
    let expected = if ties { 2 + 2 + 1 + 1 } else { 2 };
    assert_eq!(fields[1] - fields[0], expected, "the twins and the prepass's pieces: {fields:?}");
}

/// A load that declares grass (M6 W15b, `PipelineInventory::grass_trail`) builds its field's pipelines once, on the
/// warm-up's threads, with the grass ring's edge (M6 G4b), with the trail's read and without it: the
/// edge is the field's alone, so a field step not matched to it was dropped and built again on the frame's thread.
/// So too after a load whose field held no grass, and with a storm and a probe grid in the same load, whose constants
/// turn the field's generation as the edge does.
#[test]
#[ignore = "needs a GPU"]
fn a_load_declaring_grass_builds_its_field_once_off_the_frame() {
    use sapphire_render::PipelineInventory;
    let load = |field: bool, grass: bool| PipelineInventory {
        meshes: [foliage_key()].into_iter().collect(),
        foliage_field: field,
        grass_trail: grass,
        ..PipelineInventory::default()
    };
    let shadows = ShadowSettings { clouds: true, ..ShadowSettings::default() };
    for grass_trail in [GrassTrailSettings::default(), GrassTrailSettings::OFF] {
        for arrival in ["grass", "a bare field, then grass", "grass with a storm and a probe grid"] {
            // The pipelines this thread builds: the same with the field as without it.
            let on_frame = [false, true].map(|field| {
                let mut harness = Harness::new(RenderSettings {
                    grass_trail,
                    shadows: Some(shadows),
                    ..RenderSettings::default()
                });
                if arrival == "a bare field, then grass" {
                    harness.renderer.prewarm(&load(field, false));
                    assert!(!harness.renderer.field_draws_grass_edge(), "no grass yet");
                }
                let lit = arrival == "grass with a storm and a probe grid";
                harness.renderer.prewarm(&PipelineInventory {
                    storm_sky: lit,
                    probe_grid: lit,
                    ..load(field, true)
                });
                assert!(harness.renderer.field_draws_grass_edge());
                let pipelines = harness.renderer.stats().pipelines;
                assert!(pipelines.warmed_off_frame > 0, "the warm-up built some");
                if field {
                    let plant = plant(&mut harness);
                    let before = harness.renderer.stats().pipelines.first_use_builds;
                    harness.renderer.set_field_kinds(&[grass_kind(plant)]).expect("kinds");
                    let built = harness.renderer.stats().pipelines.first_use_builds - before;
                    assert_eq!(built, 0, "{grass_trail:?}, {arrival}: its kinds find their pipelines built");
                }
                pipelines.prewarmed - pipelines.warmed_off_frame
            });
            assert_eq!(
                on_frame[1], on_frame[0],
                "{grass_trail:?}, {arrival}: the field's step adopted, not built again"
            );
        }
    }
}

/// A kind of `mesh` holding grass, casting no shadow.
fn grass_kind(mesh: MeshHandle) -> FieldKind {
    FieldKind { mesh, casts_shadows: false, ring_grass: true, impostor: None, vine: false, palettes: 0 }
}

/// Kinds holding grass that no load declared, set while pipelines build off the frame's thread from a copy made
/// before them, keep the grass ring's edge (M6 G4b) once those are taken in: the edge turns the field's generation
/// alone, so with the trail's read off a mesh set told apart without it passed for current and took the edge away.
/// So for a warm-up that brings a mesh set and for a shader reload that does.
#[test]
#[ignore = "needs a GPU"]
fn undeclared_grass_keeps_its_edge_past_a_build_begun_before_it() {
    use sapphire_assets::PipelineKey;
    use sapphire_assets::material::{MaterialFamily, MaterialFlags};
    use sapphire_render::{PipelineInventory, ShaderFile};
    for reload in [false, true] {
        let mut harness = Harness::new(RenderSettings {
            grass_trail: GrassTrailSettings::OFF,
            ..RenderSettings::default()
        });
        let plant = plant(&mut harness);
        // Nothing is taken in before the kinds are set, however fast it builds: only `prepare` or a prewarm does.
        let request = if reload {
            let mut sources = harness.renderer.shader_sources().clone();
            let edited = format!("{}\n// Edited.\n", sources.get(ShaderFile::Foliage));
            sources.set(ShaderFile::Foliage, edited);
            harness.renderer.request_shader_sources(sources);
            None
        } else {
            let key = PipelineKey {
                family: MaterialFamily::Environment,
                flags: MaterialFlags::empty(),
                format: PositionFormat::Float32,
                reflection: false,
            };
            let meshes = [key].into_iter().collect();
            Some(harness.renderer.warm(&PipelineInventory { meshes, ..PipelineInventory::default() }))
        };
        harness.renderer.set_field_kinds(&[grass_kind(plant)]).expect("kinds");
        assert!(harness.renderer.field_draws_grass_edge(), "the kinds hold grass");
        let mut taken_in = false;
        for _ in 0..30_000 {
            harness.render();
            taken_in = match request {
                Some(request) => harness.renderer.is_warm(request),
                None => {
                    let outcomes: Vec<_> = harness.renderer.shader_outcomes().collect();
                    assert!(outcomes.iter().all(|outcome| outcome.result.is_ok()), "{outcomes:?}");
                    !outcomes.is_empty()
                }
            };
            if taken_in {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(taken_in, "what was building is taken in (reload: {reload})");
        assert!(harness.renderer.field_draws_grass_edge(), "the edge stays (reload: {reload})");
        let before = harness.renderer.stats().pipelines.first_use_builds;
        harness.render();
        let after = harness.renderer.stats().pipelines.first_use_builds;
        assert_eq!(after, before, "and its field builds nothing more (reload: {reload})");
    }
}

/// A load that may storm (M6 V12, `PipelineInventory::storm_sky`), declaring nothing else, after a field another
/// load built and drew: its warm-up builds the field's pipelines it holds again casting the storm deck's shadow, with
/// every other receiver, so the first deck builds nothing, as a first use or on the frame's thread, and the field
/// keeps as many pipelines, drawing on.
#[test]
#[ignore = "needs a GPU"]
fn a_load_that_may_storm_after_a_field_builds_nothing_at_its_first_deck() {
    use sapphire_assets::PipelineKey;
    use sapphire_assets::material::{MaterialFamily, MaterialFlags};
    use sapphire_render::{PipelineInventory, StormDeck, StormSky};
    let key = PipelineKey {
        family: MaterialFamily::Foliage,
        flags: MaterialFlags::empty(),
        format: PositionFormat::Float32,
        reflection: false,
    };
    let shadows = ShadowSettings { clouds: true, ..ShadowSettings::default() };
    let mut harness = Harness::new(RenderSettings { shadows: Some(shadows), ..RenderSettings::default() });
    let field =
        PipelineInventory { meshes: [key].into_iter().collect(), foliage_field: true, ..Default::default() };
    harness.renderer.prewarm(&field);
    harness.sun.direction = -Vec3::new(-1.0, 0.8, 0.3).normalize();
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    let plant = plant(&mut harness);
    harness
        .renderer
        .set_field_kinds(&[FieldKind {
            mesh: plant,
            casts_shadows: true,
            ring_grass: false,
            impostor: None,
            vine: false,
            palettes: 0,
        }])
        .expect("kinds");
    let roots = [Vec3::new(-0.6, 0.0, 0.0), Vec3::new(0.5, 0.0, -0.4)];
    let plants: Vec<FieldInstance> =
        roots.iter().map(|&root| FieldInstance::new(root, 0, 255, 0, 0)).collect();
    let chunk = FieldChunk {
        kind: 0,
        roots_min: roots[0].min(roots[1]),
        roots_max: roots[0].max(roots[1]),
        instances: &plants,
        far: false,
    };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    harness.render();
    harness.render();
    let before = harness.renderer.stats();
    assert!(before.foliage_field.chunks_drawn > 0 && before.foliage_field.pipelines > 0, "the field draws");
    let storm_sky = PipelineInventory { storm_sky: true, ..PipelineInventory::default() };
    assert!(harness.renderer.prewarm(&storm_sky) > 0, "the declaration builds the receivers");
    harness.storm = StormSky {
        deck: StormDeck { cover: 0.5, base: 650.0, darkness: 0.55, drift: 1.2 },
        ..StormSky::default()
    };
    harness.render();
    let after = harness.renderer.stats();
    assert!(after.shadows.clouds, "the deck casts");
    let (now, then) = (after.pipelines, before.pipelines);
    assert_eq!(now.first_use_builds, then.first_use_builds, "no first use at the first deck");
    assert_eq!(now.frame_thread_builds, then.frame_thread_builds, "nothing built on the frame's thread");
    assert_eq!(after.foliage_field.pipelines, before.foliage_field.pipelines, "the field's, built again");
    assert!(after.foliage_field.chunks_drawn > 0, "and drawn");
}

#[test]
#[ignore = "needs a GPU"]
fn switching_grass_off_releases_its_grid_and_switching_back_refills_it() {
    let mut harness = Harness::new(RenderSettings::default());
    let plant = plant(&mut harness);
    let kind = FieldKind {
        mesh: plant,
        casts_shadows: false,
        ring_grass: true,
        impostor: None,
        vine: false,
        palettes: 0,
    };
    harness.renderer.set_field_kinds(&[kind]).expect("grass");
    let plants = [FieldInstance::new(Vec3::ZERO, 0, 128, 0, 0)];
    let chunk =
        FieldChunk { kind: 0, roots_min: Vec3::ZERO, roots_max: Vec3::ZERO, instances: &plants, far: false };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    harness.render();
    let initial = harness.renderer.stats().grass_trail;
    assert!(initial.bytes > 0);
    for (grass_trail, bytes, refills) in
        [(GrassTrailSettings::OFF, 0, 0), (GrassTrailSettings::default(), initial.bytes, 1)]
    {
        let settings = RenderSettings { grass_trail, ..*harness.renderer.settings() };
        let mut build = harness.renderer.build_tier(&harness.gpu, settings).expect("builds");
        for _ in 0..600 {
            if build.is_ready() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        harness.renderer.take_tier(build, None).expect("taken");
        harness.render();
        let trail = harness.renderer.stats().grass_trail;
        assert_eq!((trail.bytes, trail.refills), (bytes, refills));
    }
}

/// A tier change builds the field's pipelines inside its own build, for the formats the live field held (M6 G2b),
/// and keeps its plants: the new tier's first frame draws them and builds nothing.
#[test]
#[ignore = "needs a GPU"]
fn a_tier_change_builds_the_field_in_its_own_build_and_keeps_its_plants() {
    let mut harness = Harness::new(RenderSettings::default());
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    let plant = plant(&mut harness);
    harness
        .renderer
        .set_field_kinds(&[FieldKind {
            mesh: plant,
            casts_shadows: true,
            ring_grass: false,
            impostor: None,
            vine: false,
            palettes: 0,
        }])
        .expect("kinds");
    let plants = [FieldInstance::new(Vec3::ZERO, 0, 128, 0, 0)];
    let chunk =
        FieldChunk { kind: 0, roots_min: Vec3::ZERO, roots_max: Vec3::ZERO, instances: &plants, far: false };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    harness.render();
    assert!(harness.renderer.stats().foliage_field.draws > 0);
    let settings = RenderSettings { msaa: Msaa::Off, ..*harness.renderer.settings() };
    let mut build = harness.renderer.build_tier(&harness.gpu, settings).expect("builds");
    for _ in 0..600 {
        if build.is_ready() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    harness.renderer.take_tier(build, None).expect("taken");
    let builds = harness.renderer.stats().pipelines.first_use_builds;
    harness.render();
    let stats = harness.renderer.stats();
    assert!(stats.foliage_field.draws > 0, "the plants stay: {:?}", stats.foliage_field);
    assert_eq!(stats.pipelines.first_use_builds, builds, "the new tier's first frame builds nothing");
}

/// The plant of [`plant`] as field plants by a lamp at night (M6 G2d): no sun, a spot 3 m over the origin
/// pointing straight down with a 25° cone that casts a shadow, onto lit ground seen from the front and
/// above; each of `roots` a cell of its own of one plant, its kind casting or not. The frames and the
/// counters of the second and third frames, after the first's tile.
fn field_under_a_lamp(roots: &[Vec3], casts_shadows: bool) -> [(Frame, sapphire_render::RenderStats); 2] {
    let settings = RenderSettings {
        msaa: Msaa::Off,
        temporal: false,
        shadows: Some(ShadowSettings::default()),
        ..RenderSettings::default()
    };
    let mut harness = Harness::new(settings);
    harness.sun.intensity = 0.0;
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 2.4, 3.2), Vec3::new(0.0, 0.2, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    harness.lights.push(LocalLight {
        position: Vec3::new(0.0, 3.0, 0.0),
        color: Vec3::ONE,
        intensity: 1.0,
        range: 10.0,
        kind: LightKind::Spot {
            direction: Vec3::NEG_Y,
            inner_angle: 20f32.to_radians(),
            outer_angle: 25f32.to_radians(),
            shadow: true,
        },
    });
    let plant = plant(&mut harness);
    harness
        .renderer
        .set_field_kinds(&[FieldKind {
            mesh: plant,
            casts_shadows,
            ring_grass: false,
            impostor: None,
            vine: false,
            palettes: 0,
        }])
        .expect("kinds");
    for (cell, &root) in roots.iter().enumerate() {
        let plants = [FieldInstance::new(root, 0, 255, 0, 0)];
        let chunk = FieldChunk { kind: 0, roots_min: root, roots_max: root, instances: &plants, far: false };
        harness.renderer.place_field_cell([cell as i32, 0], &[chunk]).expect("a cell");
    }
    let ground = EnvironmentMaterial {
        base_color: [0.6, 0.6, 0.6, 1.0],
        specular_clamp: 0.0,
        wrap: 0.0,
        terminator: Terminator { width: 0.0, growth: 0.0, band: None },
        distance: DistanceStylization { start: 0.0, end: 0.0, desaturation: 0.0 },
        ..EnvironmentMaterial::default()
    };
    let ground = harness.material(&ground, &[]);
    let floor = harness.mesh(&mesh(vec![square(Vec3::ZERO, Vec3::Y, Vec3::X, 3.0)], None), &[ground]);
    harness.add(floor, Mat4::IDENTITY);
    harness.render();
    std::array::from_fn(|_| {
        let frame = harness.render();
        (frame, harness.renderer.stats())
    })
}

#[test]
#[ignore = "needs a GPU"]
fn a_field_plant_by_a_casting_spot_shadows_the_ground_in_its_tile() {
    // One plant under the lamp, inside its tile's view, and one 6 m off its axis, outside it.
    let (under, aside) = (Vec3::new(0.2, 0.0, 0.3), Vec3::new(6.0, 0.0, 0.0));
    let [(casting, stats), (kept, kept_stats)] = field_under_a_lamp(&[under, aside], true);
    let counters = stats.foliage_field;
    assert_eq!(stats.shadows.spot_tiles, 1, "{:?}", stats.shadows);
    assert_eq!(counters.spot_chunks, 1, "only the plant under the lamp casts into its tile: {counters:?}");
    assert_eq!(counters.spot_draws, 2, "bark and leaves: {counters:?}");
    // Still plants and a still lamp: the next frame keeps the tile, and draws the same.
    assert_eq!(kept_stats.shadows.spot_tiles_drawn, 0, "{:?}", kept_stats.shadows);
    assert_eq!(kept_stats.foliage_field.spot_draws, 0, "{:?}", kept_stats.foliage_field);
    assert!(casting.pixels == kept.pixels, "a kept tile shades as it was drawn");
    // Against the same plants of a kind that casts nothing: the lamp's light on the ground is blocked
    // under the near plant, and nowhere is the casting frame brighter.
    let [(open, open_stats), _] = field_under_a_lamp(&[under, aside], false);
    assert_eq!(open_stats.foliage_field.spot_chunks, 0, "{:?}", open_stats.foliage_field);
    let pixels = || (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y)));
    let lit = pixels().filter(|&(x, y)| open.linear(x, y).x > 0.05).count();
    let shadowed = pixels()
        .filter(|&(x, y)| open.linear(x, y).x > 0.05 && casting.linear(x, y).x < 0.5 * open.linear(x, y).x)
        .count();
    let brighter = pixels().filter(|&(x, y)| casting.linear(x, y).x > open.linear(x, y).x + 0.01).count();
    eprintln!("lit {lit}, shadowed by the plant {shadowed}, brighter {brighter}");
    assert!(lit > 1_000, "the lamp lights the ground: {lit} pixels");
    assert!(shadowed > 100, "the plant under the lamp shades the ground: {shadowed} pixels");
    assert_eq!(brighter, 0, "a shadow only takes light away");
    // The plant aside alone: its tile holds nothing of it (outside the camera's view too, so no pixel says so).
    let [(_, aside_stats), _] = field_under_a_lamp(&[aside], true);
    assert_eq!(aside_stats.foliage_field.spot_chunks, 0, "{:?}", aside_stats.foliage_field);
}

/// The two plants of [`plants_on_ground`] on a floor, as field plants (`Some(true)`), entities (`Some(false)`) or
/// none, at night on the per-object light path (the phones', M6 G2d), by a warm point lamp beside them or with
/// none; no shadows. The floor is an instance, so the field's lists sit after an instance's. The second frame.
fn plants_by_a_lamp(field: Option<bool>, lamp: bool) -> (Frame, sapphire_render::RenderStats) {
    let settings = RenderSettings {
        msaa: Msaa::Off,
        temporal: false,
        shadows: None,
        light_path: sapphire_render::LightPath::PerObject,
        ..RenderSettings::default()
    };
    let mut harness = Harness::new(settings);
    harness.sun.intensity = 0.0;
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    if lamp {
        harness.lights.push(LocalLight {
            position: Vec3::new(0.3, 1.2, 1.0),
            color: Vec3::new(1.0, 0.8, 0.6),
            intensity: 2.0,
            range: 6.0,
            kind: LightKind::Point,
        });
    }
    let ground = harness.material(&EnvironmentMaterial::default(), &[]);
    let floor = harness.mesh(&mesh(vec![square(Vec3::ZERO, Vec3::Y, Vec3::X, 3.0)], None), &[ground]);
    harness.add(floor, Mat4::IDENTITY);
    let plant = plant(&mut harness);
    let roots = [Vec3::new(-0.6, 0.0, 0.0), Vec3::new(0.5, 0.0, -0.4)];
    if field == Some(true) {
        harness
            .renderer
            .set_field_kinds(&[FieldKind {
                mesh: plant,
                casts_shadows: true,
                ring_grass: false,
                impostor: None,
                vine: false,
                palettes: 0,
            }])
            .expect("kinds");
        let plants: Vec<FieldInstance> =
            roots.iter().map(|&root| FieldInstance::new(root, 0, 255, 0, 0)).collect();
        let chunk = FieldChunk {
            kind: 0,
            roots_min: roots[0].min(roots[1]),
            roots_max: roots[0].max(roots[1]),
            instances: &plants,
            far: false,
        };
        harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    } else if field == Some(false) {
        for &root in &roots {
            harness.add(
                plant,
                Mat4::from_scale_rotation_translation(Vec3::splat(2.0), glam::Quat::IDENTITY, root),
            );
        }
    }
    harness.render();
    let frame = harness.render();
    (frame, harness.renderer.stats())
}

/// On the per-object light path a field chunk takes a list of its own (M6 G2d): its plants are lit by the
/// lamp beside them, as entities of their mesh at their transforms are, pixel for pixel (both lists hold the
/// one lamp), where before they took no local light.
#[test]
#[ignore = "needs a GPU"]
fn a_field_chunk_takes_its_local_lights_on_the_per_object_path() {
    let (entities, entity_stats) = plants_by_a_lamp(Some(false), true);
    let (field, stats) = plants_by_a_lamp(Some(true), true);
    let (dark, _) = plants_by_a_lamp(Some(true), false);
    let (floor, _) = plants_by_a_lamp(None, true);
    assert_eq!(entity_stats.lights.drawn, 1, "{:?}", entity_stats.lights);
    let counters = stats.foliage_field;
    assert_eq!(counters.draws, 2, "{counters:?}");
    assert_eq!(
        (counters.lights_chosen, counters.light_lists),
        (0, 2),
        "kept, and the empty list and the lamp's: {counters:?}"
    );
    let pixels = || (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y)));
    // On the plants (where the frame isn't the lit floor's alone), brighter than without the lamp.
    let at = |frame: &Frame, x: u32, y: u32| frame.pixels[(y * SIDE + x) as usize];
    let lit = pixels()
        .filter(|&(x, y)| at(&field, x, y) != at(&floor, x, y))
        .filter(|&(x, y)| field.linear(x, y).x > dark.linear(x, y).x + 0.02)
        .count();
    assert!(lit > 500, "the lamp lights the plants: {lit} pixels");
    let differing: Vec<(u32, u32)> = pixels()
        .filter(|&(x, y)| entities.pixels[(y * SIDE + x) as usize] != field.pixels[(y * SIDE + x) as usize])
        .collect();
    assert!(differing.is_empty(), "{} pixels differ, first at {:?}", differing.len(), differing.first());
}

/// The field's draws join the texture coverage (M6 G2d): a field plant near the camera asks for its card's
/// texture at a finer level than the same plant far off, and a frame without the field's plants asks for it not
/// at all.
#[test]
#[ignore = "needs a GPU"]
fn a_near_field_plant_asks_for_finer_levels_of_its_texture() {
    let wanted = |root: Option<Vec3>| {
        let mut harness = Harness::exact();
        harness.camera =
            CameraData::look_at(Vec3::new(0.0, 0.6, 3.0), Vec3::new(0.0, 0.6, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
        let plant = plant(&mut harness);
        harness
            .renderer
            .set_field_kinds(&[FieldKind {
                mesh: plant,
                casts_shadows: false,
                ring_grass: false,
                impostor: None,
                vine: false,
                palettes: 0,
            }])
            .expect("kinds");
        if let Some(root) = root {
            let plants = [FieldInstance::new(root, 0, 127, 0, 0)];
            let chunk =
                FieldChunk { kind: 0, roots_min: root, roots_max: root, instances: &plants, far: false };
            harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
        }
        harness.render();
        harness.renderer.estimate_texture_coverage();
        let coverage = harness.renderer.texture_coverage();
        coverage.textures.iter().find(|entry| entry.texture == id(CARD)).map(|entry| entry.uv_per_pixel)
    };
    let near = wanted(Some(Vec3::new(0.0, 0.0, 1.5))).expect("the near plant's card is read");
    let far = wanted(Some(Vec3::new(0.0, 0.0, -20.0))).expect("the far plant's card is read");
    eprintln!("uv per pixel: near {near}, far {far}");
    assert!(near > 0.0 && near * 4.0 < far, "near {near} against far {far}: at least two levels finer");
    assert_eq!(wanted(None), None, "no plant, no read");
}

/// A held cascade's reads of the field stand as the mesh pool compacts: the plant's indices move while the maps that
/// hold it aren't drawn again, and its card is read as finely as before, not asked for whole.
#[test]
#[ignore = "needs a GPU"]
fn a_held_cascades_field_reads_stand_as_the_mesh_pool_compacts() {
    use sapphire_render::CascadeCache;
    let shadows = ShadowSettings { cache: CascadeCache::Held, ..ShadowSettings::default() };
    let mut harness = Harness::new(RenderSettings {
        msaa: Msaa::Off,
        temporal: false,
        shadows: Some(shadows),
        ..RenderSettings::default()
    });
    harness.sun.direction = -Vec3::new(-1.0, 0.8, 0.3).normalize();
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    // A mesh before the plant's in the pool, of enough indices (8 MiB) to grow their buffer: freed, the pool packs
    // the plant's into the room it leaves.
    let map = card_map(&harness.gpu, |_, _| 1.0);
    let leaf = harness.material(&flat(0.5, 0.0, STILL), &[(CARD, &map)]);
    let (vertices, indices) = square(Vec3::ZERO, Vec3::Z, Vec3::X, 0.5);
    let large = mesh(vec![(vertices, indices.repeat((2 << 20) / 6))], Some(FoliageVertex::default()));
    let large = harness.mesh(&large, &[leaf]);
    let standing = plant(&mut harness);
    harness
        .renderer
        .set_field_kinds(&[FieldKind {
            mesh: standing,
            casts_shadows: true,
            ring_grass: false,
            impostor: None,
            vine: false,
            palettes: 0,
        }])
        .expect("kinds");
    let root = Vec3::ZERO;
    let plants = [FieldInstance::new(root, 0, 127, 0, 0)];
    let chunk = FieldChunk { kind: 0, roots_min: root, roots_max: root, instances: &plants, far: false };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    let read = |harness: &mut Harness| {
        harness.renderer.estimate_texture_coverage();
        let coverage = harness.renderer.texture_coverage();
        let card = coverage.textures.iter().find(|entry| entry.texture == id(CARD));
        card.expect("the plant's card is read").uv_per_pixel
    };
    for _ in 0..8 {
        harness.render();
    }
    assert_eq!(harness.renderer.stats().shadows.cascades_drawn, 0, "the maps are held");
    let held = read(&mut harness);
    assert!(held > 0.0, "a read of a known density");

    let compactions = harness.renderer.stats().mesh_pool.compactions;
    harness.renderer.free_mesh(large);
    harness.renderer.compact_meshes();
    for frame in 0..12 {
        harness.gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        harness.render();
        assert_eq!(harness.renderer.stats().shadows.cascades_drawn, 0, "frame {frame}: still held");
        assert_eq!(read(&mut harness), held, "frame {frame}: the same maps, read as finely");
    }
    assert!(harness.renderer.stats().mesh_pool.compactions > compactions, "the pool compacted");
}

/// An impostor atlas of 48² texels whose every view is a green, front-facing disc, its radius squared
/// `radius_squared` of a cell's side squared (M6 W16): the surface's octahedral normal faces the view (0.5, 0.5 folds to +Z), with full occlusion, at the
/// centre's depth.
pub(super) fn disc_atlas(gpu: &GpuContext, radius_squared: f32) -> FieldImpostor {
    let side = 48;
    let disc = |u: f32, v: f32| {
        // Each view's cell is a twelfth of the side: a disc in each.
        let (x, y) = ((u * 12.0).fract() - 0.5, (v * 12.0).fract() - 0.5);
        x * x + y * y < radius_squared
    };
    let albedo = half_texture(gpu, side, |u, v| if disc(u, v) { [0.1, 0.6, 0.1, 1.0] } else { [0.0; 4] });
    let surface = half_texture(gpu, side, |_, _| [0.5, 0.5, 1.0, 0.5]);
    FieldImpostor {
        albedo: albedo.view().clone(),
        surface: surface.view().clone(),
        size: side,
        bytes: albedo.bytes() + surface.bytes(),
        skipped: 0,
    }
}

/// A far tree (M6 W16): one plant 200 m ahead, seen through a narrow lens, of a kind with an impostor atlas
/// whose every view is a green, front-facing disc, or without one. Returns the frame, the field's counters and
/// the pipelines the field built.
fn far_tree(atlas: bool) -> (Frame, sapphire_render::FieldStats) {
    far_tree_in(atlas, None)
}

/// [`far_tree`] whose leaves hold a second palette of `tint` alone, its kind naming it (M6 G4b).
fn far_tree_in(atlas: bool, tint: Option<[f32; 3]>) -> (Frame, sapphire_render::FieldStats) {
    draw_far_tree(Harness::exact(), atlas, tint)
}

fn draw_far_tree(
    harness: Harness,
    atlas: bool,
    tint: Option<[f32; 3]>,
) -> (Frame, sapphire_render::FieldStats) {
    let mut harness = far_tree_scene(harness, atlas, tint);
    harness.render();
    let frame = harness.render();
    let stats = harness.renderer.stats();
    let main = &stats.passes.main;
    // One sky triangle plus a quad for the impostor or one each for bark and leaves.
    assert_eq!(main.triangles, if atlas { 3 } else { 5 });
    assert_eq!(main.considered, main.mesh_instances() + main.culled());
    (frame, stats.foliage_field)
}

fn far_tree_scene(mut harness: Harness, atlas: bool, tint: Option<[f32; 3]>) -> Harness {
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 1.0, -1.0), Vec3::Y, 0.02, 1.0, 0.05);
    let plant = match tint {
        Some(tint) => plant_of(&mut harness, 0.0, &[tint]),
        None => plant(&mut harness),
    };
    let impostor = atlas.then(|| disc_atlas(&harness.gpu, 0.16));
    // Both slots, the bark's and the leaves', at the second palette where it's tinted.
    let palettes = u32::from(tint.is_some()) * 0b101;
    let kinds =
        [FieldKind { mesh: plant, casts_shadows: true, ring_grass: false, impostor, vine: false, palettes }];
    harness.renderer.set_field_kinds(&kinds).expect("kinds");
    let plants = [FieldInstance::new(Vec3::new(0.0, 0.0, -200.0), 0, 255, 0, 0)];
    let at = Vec3::from(plants[0].position);
    let chunk = FieldChunk { kind: 0, roots_min: at, roots_max: at, instances: &plants, far: false };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    harness
}

#[test]
#[ignore = "needs a GPU"]
fn a_field_and_its_impostor_take_local_and_underwater_fog_declared_after_the_tree() {
    use sapphire_look::fog::{FogVolume, FogVolumeShape};
    use sapphire_render::{PipelineInventory, Underwater};
    for atlas in [false, true] {
        let mut harness = far_tree_scene(Harness::exact(), atlas, None);
        // Underwater fog scatters light from above. With no ambient and the harness's
        // horizontal key it would correctly be black, regardless of the water's tint.
        harness.sun.direction = -Vec3::new(0.0, 1.0, 1.0).normalize();
        let clear = harness.render();
        let before = harness.renderer.stats().pipelines;
        harness.renderer.prewarm(&PipelineInventory { fog_volumes: true, water: true, ..Default::default() });
        let tint = Vec3::new(0.1, 0.2, 0.9);
        harness.volume = Some(FogVolume {
            shape: FogVolumeShape::Box { half_extents: Vec3::splat(256.0) },
            density: 2.0,
            color: Some(tint),
            ..Default::default()
        });
        let local = harness.render();
        let local_field = harness.renderer.stats().foliage_field;
        harness.volume = None;
        harness.underwater = Some(Underwater { surface_y: 3.0, density: 0.1, frozen: true, tint });
        let submerged = harness.render();
        let after = harness.renderer.stats();
        for (medium, frame, field) in
            [("local", local, local_field), ("underwater", submerged, after.foliage_field)]
        {
            // Dense fog colors the sky too. Check that the field still drew the tree.
            assert_eq!(field.chunks_drawn, 1, "{medium}, atlas {atlas}");
            assert_eq!(field.impostors, u32::from(atlas), "{medium}, atlas {atlas}");
            let blue = (0..SIDE * SIDE).filter(|&i| {
                let (x, y) = (i % SIDE, i / SIDE);
                clear.drawn(x, y) && frame.linear(x, y).z > clear.linear(x, y).z + 0.1
            });
            assert!(blue.count() > 10, "the tree takes the {medium} fog's blue, atlas {atlas}");
        }
        assert_eq!(after.pipelines.first_use_builds, before.first_use_builds);
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_far_tree_with_an_atlas_draws_an_impostor_and_builds_its_pipelines() {
    let (level, without) = far_tree(false);
    let (card, with) = far_tree(true);
    // Without an atlas: its coarsest level, bark and leaves, and no impostor pipeline.
    assert_eq!((without.impostors, without.impostor_draws, without.atlas_bytes), (0, 0, 0), "{without:?}");
    assert_eq!(without.draws, 2, "{without:?}");
    // With one: a draw of one impostor in the level's place, and one pipeline more.
    assert_eq!((with.impostors, with.impostor_draws, with.draws), (1, 1, 1), "{with:?}");
    assert_eq!(with.plants_by_level, [0; 4], "{with:?}");
    assert_eq!(with.atlas_bytes, 48 * 48 * 8 * 2, "{with:?}");
    assert_eq!(
        with.pipelines,
        without.pipelines + 1,
        "the impostor's, and no prepass piece without `Equal` (M6 W28a)"
    );
    // The card's green disc where the plant stood, and nothing drawn over the rest of the frame's black.
    let green = (0..SIDE * SIDE).filter(|&i| {
        let pixel = card.linear(i % SIDE, i / SIDE);
        pixel.y > 2.0 * pixel.x && pixel.y > 2.0 * pixel.z && pixel.y > 0.01
    });
    assert!(green.count() > 20, "the impostor's disc is drawn");
    let drawn = |frame: &Frame| (0..SIDE * SIDE).filter(|&i| frame.drawn(i % SIDE, i / SIDE)).count();
    assert!(drawn(&level) > 0 && drawn(&card) > 0);
}

/// The frame's sink grid a metre of distance (M6 W16d): the default terrain's, `4 / (near · patch)`.
fn sink_grid() -> f32 {
    RenderSettings::default().terrain.sink_grid()
}

/// A far tree's sink, end to end (M6 W16d): [`far_tree`]'s green disc, its kind with an impostor atlas, in a zone
/// whose terrain is flat ground at 0 m, out of the narrow lens's view, so the frame's sink grid is the terrain's
/// ([`sink_grid`]). Its plant carries the sink byte `sink` and stands ahead of the eye at each distance of
/// `distances` in turn, a frame at each, through a lens `lens` radians tall. Returns the last frame's covered rows,
/// top and bottom, and how many impostors it drew.
fn sunk_tree(sink: u8, sinking: bool, distances: &[f32], lens: f32) -> (u32, u32, u32) {
    let defaults = RenderSettings::default();
    let mut harness = Harness::new(RenderSettings {
        msaa: Msaa::Off,
        temporal: false,
        scene_velocity: true,
        foliage_field: FieldSettings { impostor_sink: sinking, crossfade: false, ..defaults.foliage_field },
        ..defaults
    });
    harness.renderer.set_terrain(Some(red_ground())).expect("the ground");
    let plant = plant(&mut harness);
    let side = 48;
    let disc = |u: f32, v: f32| {
        let (x, y) = ((u * 12.0).fract() - 0.5, (v * 12.0).fract() - 0.5);
        x * x + y * y < 0.16
    };
    let albedo =
        half_texture(&harness.gpu, side, |u, v| if disc(u, v) { [0.1, 0.6, 0.1, 1.0] } else { [0.0; 4] });
    let surface = half_texture(&harness.gpu, side, |_, _| [0.5, 0.5, 1.0, 0.5]);
    let impostor = Some(FieldImpostor {
        albedo: albedo.view().clone(),
        surface: surface.view().clone(),
        size: side,
        bytes: albedo.bytes() + surface.bytes(),
        skipped: 0,
    });
    let kinds = [FieldKind {
        mesh: plant,
        casts_shadows: false,
        ring_grass: false,
        impostor,
        vine: false,
        palettes: 0,
    }];
    harness.renderer.set_field_kinds(&kinds).expect("kinds");
    let plants = [FieldInstance::new(Vec3::new(0.0, 0.0, -200.0), 0, 255, 0, sink)];
    let at = Vec3::from(plants[0].position);
    let chunk = FieldChunk { kind: 0, roots_min: at, roots_max: at, instances: &plants, far: false };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    let mut frame = None;
    for &distance in distances {
        let eye = Vec3::new(0.0, 1.0, distance - 200.0);
        harness.camera = CameraData::look_at(eye, eye - Vec3::Z, Vec3::Y, lens, 1.0, 0.05);
        harness.render();
        frame = Some(harness.render());
    }
    let (_, top, _, bottom) = frame.expect("a distance").drawn_bounds();
    (top, bottom, harness.renderer.stats().foliage_field.impostors)
}

/// [`sunk_tree`]'s card 200 m ahead through a lens of 0.02 radians: its covered rows.
fn sunk_far_tree(sink: u8, sinking: bool) -> (u32, u32) {
    let (top, bottom, impostors) = sunk_tree(sink, sinking, &[200.0], 0.02);
    assert_eq!(impostors, 1);
    (top, bottom)
}

/// The card's covered rows move down by its sink byte's metres at its distance, decoded as the cook encodes them
/// (`sapphire_zone::foliage::sink`), in pixels through the lens: none for byte 0 or with the sink off
/// (`--impostor-sink off`), and for a byte whose knee is past the grid, its share.
#[test]
#[ignore = "needs a GPU"]
fn a_far_trees_card_sinks_by_its_byte_at_its_distance() {
    let (top, bottom) = sunk_far_tree(0, true);
    assert!(
        top > 0 && bottom < SIDE - 1 && bottom > top,
        "the disc whole in the frame: rows {top} to {bottom}"
    );
    assert_eq!(sunk_far_tree(255, false), (top, bottom), "the sink off: no row moves");
    // A pixel is `2 · 200 · tan(0.01) / 128` m tall at 200 m. The grid there is the sink grid's 200 m (10 m by
    // default), past every byte's knee but 256 and 64 m.
    let metre = 128.0 / (2.0 * 200.0 * 0.01f32.tan());
    let grid = sink_grid() * 200.0;
    for (byte, metres) in [
        // The most, 16 m, under a knee of 256 m: its share.
        (255u8, 16.0 * grid / 256.0),
        // 16 · (4 / 31)² m, whole: its knee of 2 m is under the grid.
        (4, 16.0 * (4.0f32 / 31.0).powi(2)),
        // 16 · (14 / 31)² m by its share of the knee of 64 m.
        (14 | 5 << 5, 16.0 * (14.0f32 / 31.0).powi(2) * grid / 64.0),
    ] {
        assert!(
            (sapphire_render::foliage_field::impostor_sink(byte, 200.0, sink_grid()) - metres).abs() < 1e-5,
            "{byte}: the CPU's decode"
        );
        let expected = (metres * metre).round() as u32;
        let (sunk_top, sunk_bottom) = sunk_far_tree(byte, true);
        eprintln!(
            "byte {byte}: {metres} m, {expected} px; rows {top}..{bottom} to {sunk_top}..{sunk_bottom}"
        );
        assert!(expected >= 3, "{byte}: a sink the frame can tell");
        for (row, sunk) in [(top, sunk_top), (bottom, sunk_bottom)] {
            assert!(
                sunk.abs_diff(row + expected) <= 1,
                "{byte}: row {row} to {sunk}, not {expected} px down"
            );
        }
    }
}

/// The last mesh level's ramp (M6 W16d): a far tree drawn as its mesh sinks by its share of its card's sink, by
/// its chunk's distance between the switch to that level (90 m by default) and the impostors' return distance (160
/// m within the levels' return share, 144 m). At 150 m, all of it: as its card would, in pixels through the lens.
/// Walked in from 100 m to 85 m, held at that level by the levels' hysteresis, none: the frame is the unsunk one.
#[test]
#[ignore = "needs a GPU"]
fn a_far_trees_last_mesh_level_sinks_by_its_ramp_share() {
    let byte = 4u8;
    let lens = 0.03;
    // Past the ramp, a mesh (no impostor), its rows down by the card's sink at its distance.
    let (top, bottom, impostors) = sunk_tree(byte, false, &[100.0, 150.0], lens);
    assert_eq!(impostors, 0, "the mesh's last level draws at 150 m");
    assert!(
        top > 0 && bottom < SIDE - 1 && bottom > top,
        "the tree whole in the frame: rows {top} to {bottom}"
    );
    let (sunk_top, sunk_bottom, _) = sunk_tree(byte, true, &[100.0, 150.0], lens);
    let metres = sapphire_render::foliage_field::impostor_sink(byte, 150.0, sink_grid());
    let metre = 128.0 / (2.0 * 150.0 * (lens / 2.0).tan());
    let expected = (metres * metre).round() as u32;
    eprintln!("150 m: {metres} m, {expected} px; rows {top}..{bottom} to {sunk_top}..{sunk_bottom}");
    assert!(expected >= 3, "a sink the frame can tell");
    for (row, sunk) in [(top, sunk_top), (bottom, sunk_bottom)] {
        assert!(sunk.abs_diff(row + expected) <= 1, "row {row} to {sunk}, not {expected} px down");
    }
    // Inside the switch to the last level, held there: no share, no row moves.
    let walked = [100.0, 85.0];
    assert_eq!(
        sunk_tree(byte, true, &walked, lens),
        sunk_tree(byte, false, &walked, lens),
        "none at the switch"
    );
}

/// A far forest's handover (M6 W16c): two cells of trees 200 m ahead through a narrow lens, the nearer's set held
/// throughout, the farther's drawn by its far trees and then by its own set (in two chunks, with a ground cover
/// kind the far list never holds, out of view), and back. Each frame is the same bytes: the streamer swapping a cell's far trees
/// for its set, or its set for them, moves no pixel past the last switch.
#[test]
#[ignore = "needs a GPU"]
fn a_cells_set_and_its_far_trees_draw_the_same_frame() {
    let mut harness = Harness::exact();
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 1.0, -1.0), Vec3::Y, 0.05, 1.0, 0.05);
    let plant = plant(&mut harness);
    let side = 48;
    let disc = |u: f32, v: f32| {
        let (x, y) = ((u * 12.0).fract() - 0.5, (v * 12.0).fract() - 0.5);
        x * x + y * y < 0.16
    };
    let albedo =
        half_texture(&harness.gpu, side, |u, v| if disc(u, v) { [0.1, 0.6, 0.1, 1.0] } else { [0.0; 4] });
    let surface = half_texture(&harness.gpu, side, |_, _| [0.5, 0.5, 1.0, 0.5]);
    let impostor = Some(FieldImpostor {
        albedo: albedo.view().clone(),
        surface: surface.view().clone(),
        size: side,
        bytes: albedo.bytes() + surface.bytes(),
        skipped: 0,
    });
    let tree =
        FieldKind { mesh: plant, casts_shadows: true, ring_grass: false, impostor, vine: false, palettes: 0 };
    let cover = FieldKind { casts_shadows: false, impostor: None, ..tree.clone() };
    harness.renderer.set_field_kinds(&[tree, cover]).expect("kinds");
    let row = |z: f32, n: usize| -> Vec<FieldInstance> {
        (0..n)
            .map(|i| FieldInstance::new(Vec3::new(i as f32 * 1.5 - 3.0, 0.0, z), (i * 40) as u8, 200, 0, 0))
            .collect()
    };
    fn chunk(kind: u32, plants: &[FieldInstance], far: bool) -> FieldChunk<'_> {
        let (roots_min, roots_max) = bounds(plants);
        FieldChunk { kind, roots_min, roots_max, instances: plants, far }
    }
    fn bounds(plants: &[FieldInstance]) -> (Vec3, Vec3) {
        let min = plants.iter().fold(Vec3::splat(f32::MAX), |min, plant| min.min(plant.position.into()));
        let max = plants.iter().fold(Vec3::splat(f32::MIN), |max, plant| max.max(plant.position.into()));
        (min, max)
    }
    let (near, far_trees) = (row(-200.0, 4), [row(-230.0, 5), row(-236.0, 3)].concat());
    let (first, second) = far_trees.split_at(5);
    // The set's ground cover stands behind the eye: a cover kind drawn where it's in view is the set's own.
    let ground = row(40.0, 6);
    harness.renderer.place_field_cell([0, 0], &[chunk(0, &near, false)]).expect("a cell");
    harness.renderer.place_field_cell([0, -1], &[chunk(0, &far_trees, true)]).expect("its far trees");
    harness.render();
    let before = harness.render();
    let stats = harness.renderer.stats().foliage_field;
    assert_eq!((stats.far_trees, stats.far_drawn, stats.impostor_draws), (8, 8, 1), "{stats:?}");
    let green = (0..SIDE * SIDE).filter(|&i| {
        let pixel = before.linear(i % SIDE, i / SIDE);
        pixel.y > 2.0 * pixel.x && pixel.y > 0.01
    });
    assert!(green.count() > 20, "the forest is drawn");

    let own = [chunk(0, first, false), chunk(0, second, false), chunk(1, &ground, false)];
    harness.renderer.place_field_cell([0, -1], &own).expect("its set");
    let held = harness.render();
    let stats = harness.renderer.stats().foliage_field;
    assert_eq!((stats.far_trees, stats.impostor_draws), (0, 1), "{stats:?}");
    assert!(held.pixels == before.pixels, "the set's frame is its far trees'");
    harness.renderer.place_field_cell([0, -1], &[chunk(0, &far_trees, true)]).expect("its far trees again");
    assert!(harness.render().pixels == before.pixels, "and back");
}

#[test]
#[ignore = "needs a GPU"]
fn an_impostor_takes_the_tint_its_trees_last_level_takes() {
    // M6 G4b: a far tree whose leaves hold a palette of one tint, its kind naming it. Its last level's leaves
    // take the tint and its bark doesn't; its impostor, baked untinted, takes the leaves' tint over the whole
    // card. Each pixel that moves moves by the tint, channel by channel, in both.
    let tint = Vec3::new(1.0, 0.5, 0.25);
    // Each moved pixel's channels bright enough to read a ratio from: how far the worst is off the tint's.
    let moved = |before: &Frame, after: &Frame| {
        let mut moved = Vec::new();
        for i in 0..SIDE * SIDE {
            let (x, y) = (i % SIDE, i / SIDE);
            let (before, after) = (before.linear(x, y), after.linear(x, y));
            if (after - before).abs().max_element() > 0.005 {
                let off =
                    (0..3).filter(|&c| before[c] > 0.02).map(|c| (after[c] / before[c] - tint[c]).abs());
                moved.push(off.fold(0.0, f32::max));
            }
        }
        moved
    };
    let ((level, _), (level_tinted, _)) = (far_tree_in(false, None), far_tree_in(false, Some(tint.into())));
    let ((card, _), (card_tinted, stats)) = (far_tree_in(true, None), far_tree_in(true, Some(tint.into())));
    assert_eq!(stats.impostor_draws, 1, "{stats:?}");
    for (name, moved) in
        [("last level", moved(&level, &level_tinted)), ("impostor", moved(&card, &card_tinted))]
    {
        assert!(moved.len() > 10, "{name}: {} pixels take the tint", moved.len());
        let worst = moved.iter().copied().fold(0.0, f32::max);
        assert!(worst < 0.15, "{name}: a pixel off the tint by {worst}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_tier_change_carries_the_impostor_pipeline_and_draws_the_live_fields_atlases() {
    let mut harness = Harness::exact();
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 1.0, -1.0), Vec3::Y, 0.02, 1.0, 0.05);
    let plant = plant(&mut harness);
    let side = 48;
    let albedo = half_texture(&harness.gpu, side, |_, _| [0.1, 0.6, 0.1, 1.0]);
    let surface = half_texture(&harness.gpu, side, |_, _| [0.5, 0.5, 1.0, 0.5]);
    let impostor = Some(FieldImpostor {
        albedo: albedo.view().clone(),
        surface: surface.view().clone(),
        size: side,
        bytes: albedo.bytes() + surface.bytes(),
        skipped: 0,
    });
    harness
        .renderer
        .set_field_kinds(&[FieldKind {
            mesh: plant,
            casts_shadows: true,
            ring_grass: false,
            impostor,
            vine: false,
            palettes: 0,
        }])
        .expect("kinds");
    let plants = [FieldInstance::new(Vec3::new(0.0, 0.0, -200.0), 0, 255, 0, 0)];
    let at = Vec3::from(plants[0].position);
    let chunk = FieldChunk { kind: 0, roots_min: at, roots_max: at, instances: &plants, far: false };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    harness.render();
    assert_eq!(harness.renderer.stats().foliage_field.impostor_draws, 1);
    let settings = RenderSettings { msaa: Msaa::Off, ..*harness.renderer.settings() };
    let mut build = harness.renderer.build_tier(&harness.gpu, settings).expect("builds");
    for _ in 0..600 {
        if build.is_ready() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    harness.renderer.take_tier(build, None).expect("taken");
    let builds = harness.renderer.stats().pipelines.first_use_builds;
    let frame = harness.render();
    let stats = harness.renderer.stats();
    assert_eq!(stats.foliage_field.impostor_draws, 1, "the impostor stays: {:?}", stats.foliage_field);
    assert_eq!(stats.pipelines.first_use_builds, builds, "the new tier's first frame builds nothing");
    let green = (0..SIDE * SIDE).filter(|&i| {
        let pixel = frame.linear(i % SIDE, i / SIDE);
        pixel.y > 2.0 * pixel.x && pixel.y > 2.0 * pixel.z && pixel.y > 0.01
    });
    assert!(green.count() > 20, "the card is drawn with the live field's atlas");
}

/// A kind's atlas from another top (M6 W16b: a tier change raised or lowered its textures) goes in its old one's
/// place: the plants stay, the card draws the new textures at once, the counters follow them, and nothing is built.
/// A kind that would gain or lose its atlas is refused: that's a new kind set.
#[test]
#[ignore = "needs a GPU"]
fn a_kinds_atlas_from_another_top_draws_at_once_and_builds_nothing() {
    let mut harness = Harness::exact();
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 1.0, -1.0), Vec3::Y, 0.02, 1.0, 0.05);
    let plant = plant(&mut harness);
    let side = 48;
    let surface = half_texture(&harness.gpu, side, |_, _| [0.5, 0.5, 1.0, 0.5]);
    let atlas = |albedo: &GpuTexture, surface: &GpuTexture, skipped| FieldImpostor {
        albedo: albedo.view().clone(),
        surface: surface.view().clone(),
        size: side,
        bytes: albedo.bytes() + surface.bytes(),
        skipped,
    };
    let green = half_texture(&harness.gpu, side, |_, _| [0.1, 0.6, 0.1, 1.0]);
    let impostor = Some(atlas(&green, &surface, 0));
    harness
        .renderer
        .set_field_kinds(&[FieldKind {
            mesh: plant,
            casts_shadows: true,
            ring_grass: false,
            impostor,
            vine: false,
            palettes: 0,
        }])
        .expect("kinds");
    let plants = [FieldInstance::new(Vec3::new(0.0, 0.0, -200.0), 0, 255, 0, 0)];
    let at = Vec3::from(plants[0].position);
    let chunk = FieldChunk { kind: 0, roots_min: at, roots_max: at, instances: &plants, far: false };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    harness.render();
    let before = harness.renderer.stats();
    assert_eq!((before.foliage_field.impostor_draws, before.foliage_field.atlas_levels_skipped), (1, 0));

    // Half the side, each view's cell still a twelfth of the cooked base's: from the base's second level.
    let (red, half_surface) = (
        half_texture(&harness.gpu, side / 2, |_, _| [0.6, 0.1, 0.1, 1.0]),
        half_texture(&harness.gpu, side / 2, |_, _| [0.5, 0.5, 1.0, 0.5]),
    );
    let lowered = atlas(&red, &half_surface, 2);
    for refused in [&[][..], &[None], &[Some(lowered.clone()), None]] {
        assert!(harness.renderer.set_field_atlases(refused).is_err(), "{} atlases", refused.len());
    }
    harness.renderer.set_field_atlases(&[Some(lowered.clone())]).expect("the same kinds' atlases");
    let frame = harness.render();
    let after = harness.renderer.stats();
    let field = after.foliage_field;
    assert_eq!((field.plants, field.impostor_draws), (before.foliage_field.plants, 1), "{field:?}");
    assert_eq!((field.atlas_bytes, field.atlas_levels_skipped), (lowered.bytes, 2), "{field:?}");
    assert_eq!(field.pipelines, before.foliage_field.pipelines);
    assert_eq!(
        after.pipelines.first_use_builds, before.pipelines.first_use_builds,
        "nothing built at first use"
    );
    assert_eq!(after.pipelines.frame_thread_builds, before.pipelines.frame_thread_builds, "nor on the frame");
    let reddish = |i: u32| {
        let pixel = frame.linear(i % SIDE, i / SIDE);
        pixel.x > 2.0 * pixel.y && pixel.x > 2.0 * pixel.z && pixel.x > 0.01
    };
    assert!(
        (0..SIDE * SIDE).filter(|&i| reddish(i)).count() > 20,
        "the card draws the lowered atlas at once"
    );
}

/// A far tree turned by `yaw` (a 256th of a turn) under a sky of linear grey 0.3, its impostor atlas's every view a
/// disc whose left half is red and right half green under a cap on its top, a clear band between cap and body. The
/// cap is cyan on the views nearer the plant's object +Z than either x side, else blue on those from object -X and
/// magenta on those from +X (by the view's direction, `impostor_direction`). Its surface's normal is the plant's
/// object +X, with the sun from behind the camera (along -Z) and a shadow tint of a quarter. Returns the frame.
fn turned_tree(yaw: u8) -> Frame {
    let mut harness = Harness::exact();
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 1.0, -1.0), Vec3::Y, 0.02, 1.0, 0.05);
    let grey = Vec3::splat(0.3);
    harness.sky = SkyGradient { zenith: grey, horizon: grey, ground: grey };
    harness.shadow_tint = Vec3::splat(0.25);
    let plant = plant(&mut harness);
    // 16 texels a view, so the cap, its clear band and the body stay apart under the bilinear tap.
    let side = 192;
    let albedo = half_texture(&harness.gpu, side, |u, v| {
        let (x, y) = ((u * 12.0).fract() - 0.5, (v * 12.0).fract() - 0.5);
        // The view's hemi-octahedral point, and its direction's x and z: `impostor_direction`'s `p.x + p.y` and
        // `p.x - p.y`.
        let at = |t: f32| ((t * 12.0).floor() + 0.5) / 12.0 * 2.0 - 1.0;
        let (from_x, from_z) = (at(u) + at(v), at(u) - at(v));
        // A cell's rows run down the view, so its top is `y < 0`.
        match (x * x + y * y < 0.16 && !(-0.2..-0.08).contains(&y), y < -0.2, x < 0.0) {
            (false, _, _) => [0.0; 4],
            (true, true, _) if from_z > from_x.abs() => [0.05, 0.8, 0.8, 1.0],
            (true, true, _) if from_x < 0.0 => [0.05, 0.05, 0.8, 1.0],
            (true, true, _) => [0.8, 0.05, 0.8, 1.0],
            (true, false, true) => [0.8, 0.05, 0.05, 1.0],
            (true, false, false) => [0.05, 0.8, 0.05, 1.0],
        }
    });
    // The octahedral packing of object +X, full occlusion, the centre's depth.
    let surface = half_texture(&harness.gpu, side, |_, _| [1.0, 0.5, 1.0, 0.5]);
    let impostor = Some(FieldImpostor {
        albedo: albedo.view().clone(),
        surface: surface.view().clone(),
        size: side,
        bytes: albedo.bytes() + surface.bytes(),
        skipped: 0,
    });
    harness
        .renderer
        .set_field_kinds(&[FieldKind {
            mesh: plant,
            casts_shadows: true,
            ring_grass: false,
            impostor,
            vine: false,
            palettes: 0,
        }])
        .expect("kinds");
    let plants = [FieldInstance::new(Vec3::new(0.0, 0.0, -200.0), yaw, 255, 0, 0)];
    let at = Vec3::from(plants[0].position);
    let chunk = FieldChunk { kind: 0, roots_min: at, roots_max: at, instances: &plants, far: false };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    harness.render();
    harness.render()
}

#[test]
#[ignore = "needs a GPU"]
fn an_impostor_keeps_its_views_sides_and_turns_its_normals_with_its_yaw_over_a_grey_sky() {
    // Red and green pixels' columns, and their summed brightness.
    let sides = |frame: &Frame| {
        let (mut red, mut green) = ((0.0, 0.0, 0u32), (0.0, 0.0, 0u32));
        for i in 0..SIDE * SIDE {
            let pixel = frame.linear(i % SIDE, i / SIDE);
            let x = f64::from(i % SIDE);
            if pixel.x > 2.0 * pixel.y && pixel.x > 2.0 * pixel.z {
                red = (red.0 + x, red.1 + f64::from(pixel.x), red.2 + 1);
            } else if pixel.y > 2.0 * pixel.x && pixel.y > 2.0 * pixel.z {
                green = (green.0 + x, green.1 + f64::from(pixel.y), green.2 + 1);
            }
        }
        (red, green)
    };
    // The caps' pixels by colour, blue, magenta then cyan, each its count and summed row.
    let caps = |frame: &Frame| {
        let (mut blue, mut magenta, mut cyan) = ((0u32, 0.0), (0u32, 0.0), (0u32, 0.0));
        for i in 0..SIDE * SIDE {
            let pixel = frame.linear(i % SIDE, i / SIDE);
            let row = f64::from(i / SIDE);
            if pixel.z > 2.0 * pixel.x && pixel.z > 2.0 * pixel.y {
                blue = (blue.0 + 1, blue.1 + row);
            } else if pixel.x > 2.0 * pixel.y && pixel.z > 2.0 * pixel.y && pixel.z > 0.5 * pixel.x {
                magenta = (magenta.0 + 1, magenta.1 + row);
            } else if pixel.y > 2.0 * pixel.x && pixel.z > 2.0 * pixel.x && pixel.z > 0.5 * pixel.y {
                cyan = (cyan.0 + 1, cyan.1 + row);
            }
        }
        (blue, magenta, cyan)
    };
    // The red and green pixels' mean row.
    let body_row = |frame: &Frame| {
        let rows: Vec<f64> = (0..SIDE * SIDE)
            .filter(|&i| {
                let pixel = frame.linear(i % SIDE, i / SIDE);
                (pixel.x > 2.0 * pixel.y && pixel.x > 2.0 * pixel.z)
                    || (pixel.y > 2.0 * pixel.x && pixel.y > 2.0 * pixel.z)
            })
            .map(|i| f64::from(i / SIDE))
            .collect();
        rows.iter().sum::<f64>() / rows.len() as f64
    };
    // Every yaw: the views' left halves on the screen's left (a mirrored view or flipped `right` swaps them), and
    // the cut-out's holes showing the grey sky, never black (conventions.md's cut-out rule).
    let mut brightness = Vec::new();
    for yaw in [0, 64, 192] {
        let frame = turned_tree(yaw);
        let ((red_x, red_sum, reds), (green_x, green_sum, greens)) = sides(&frame);
        assert!(reds > 10 && greens > 10, "yaw {yaw}: {reds} red and {greens} green pixels");
        assert!(red_x / f64::from(reds) < green_x / f64::from(greens), "yaw {yaw}: red stands left of green");
        // No turn leaves the eye on the plant's object +Z, cell (11, 0), so the views from +Z show, cyan-capped: a
        // layout transposed in both the bake and the renderer reads cell (0, 11), whose view is from -Z, and loses
        // the cyan. A quarter turn puts the eye on object -X, so the views from -X show, blue-capped; three quarters
        // put it on +X, magenta-capped. A wrong yaw sign on the eye or a reversed cell order swaps them, and a
        // flipped up axis puts the cap under the disc.
        let ((blues, blue_rows), (magentas, magenta_rows), (cyans, cyan_rows)) = caps(&frame);
        let (shown, hidden, rows) = match yaw {
            0 => (cyans, blues + magentas, cyan_rows),
            64 => (blues, magentas + cyans, blue_rows),
            _ => (magentas, blues + cyans, magenta_rows),
        };
        assert!(
            shown > 5 && hidden == 0,
            "yaw {yaw}: {blues} blue, {magentas} magenta and {cyans} cyan cap pixels"
        );
        assert!(rows / f64::from(shown) < body_row(&frame), "yaw {yaw}: the cap stands on top");
        let black =
            (0..SIDE * SIDE).filter(|&i| frame.linear(i % SIDE, i / SIDE).max_element() < 0.02).count();
        assert_eq!(black, 0, "yaw {yaw}: no black hole in the card");
        brightness.push((red_sum + green_sum) / f64::from(reds + greens));
    }
    // A quarter turn takes object +X to -Z (`field_world_from_object`'s first column): away from the sun, in the
    // shadow tint; three quarters take it to +Z, toward the sun, lit. A wrong yaw sign swaps them.
    let (away, toward) = (brightness[1], brightness[2]);
    assert!(toward > 2.0 * away, "lit toward the sun {toward}, shaded away {away}");
}

/// How [`fading_square`] draws: the tier's crossfade, its MSAA (×4 with alpha-to-coverage, as the
/// phones draw cards, or off with the scene prepass), a level forced on every plant, and whether the
/// outgoing dark level is the nearer square, so that a pixel the outgoing level failed to cut would
/// hide the incoming one.
#[derive(Clone, Copy)]
struct Fading {
    crossfade: bool,
    msaa: Msaa,
    forced: Option<u8>,
    dark_in_front: bool,
}

/// What [`fading_square`] drew: its frames, the scene prepass's depth under each without MSAA, and
/// the last frame's stats.
struct Faded {
    frames: Vec<Frame>,
    depths: Vec<Vec<[u8; 4]>>,
    stats: sapphire_render::RenderStats,
}

/// A field plant whose two levels are opaque squares in one material before a grey sky (M6 G2c):
/// level 0 dark (its vertices fully occluded, so in the shadow tint), level 1 lit, the one a quarter
/// of a metre nearer than the other (the lit one unless `dark_in_front`), so the prepass's depth
/// tells them apart and whichever is nearer would hide the other where it failed to cut. Its level
/// switches at 3 m: the camera
/// 3.5 m off it at 10 s, then 6 m off from 10.1 s, past the switch. The frames at `times` after that.
fn fading_square(fading: Fading, times: &[f64]) -> Faded {
    let off = fading.msaa == Msaa::Off;
    // Without MSAA, as `Harness::exact`'s: every pixel shaded once at its center.
    let mut settings = RenderSettings {
        msaa: fading.msaa,
        temporal: false,
        scene_velocity: off,
        ..RenderSettings::default()
    };
    settings.foliage_field.level_distances = [3, 50, 100];
    settings.foliage_field.crossfade = fading.crossfade;
    let mut harness = Harness::new(settings);
    harness.shadow_tint = Vec3::splat(0.3);
    let grey = Vec3::splat(0.5);
    harness.sky = SkyGradient { zenith: grey, horizon: grey, ground: grey };
    let forced = fading.forced.map(|level| FieldPreview { level: Some(level), ..FieldPreview::default() });
    harness.renderer.set_field_preview(forced);
    let map = card_map(&harness.gpu, |_, _| 1.0);
    let leaf = harness.material(&flat(0.8, 0.0, STILL), &[(CARD, &map)]);
    let data =
        stored(FoliageVertex { sway: 0.0, bend: 0.0, flutter: 0.0, phase: 0.0, gradient: 0.6, hang: 0.0 });
    let (dark_z, lit_z) = if fading.dark_in_front { (0.25, 0.0) } else { (0.0, 0.25) };
    let mut occluded = square(Vec3::new(0.0, 0.5, dark_z), Vec3::Z, Vec3::X, 0.5);
    occluded.0.iter_mut().for_each(|vertex| vertex.color = [0; 3]);
    let lit = square(Vec3::new(0.0, 0.5, lit_z), Vec3::Z, Vec3::X, 0.5);
    let mut built = mesh(vec![occluded, lit], Some(data));
    let (parts, vertex_count) = (built.lods[0].submeshes.clone(), built.lods[0].vertex_count);
    // A level draws its slots as LOD0's do: the lit square at level 1 in the first part's slot.
    built.lods = vec![
        Lod { vertex_count, error: 0.0, submeshes: vec![parts[0]] },
        Lod { vertex_count, error: 0.01, submeshes: vec![Submesh { material: 0, ..parts[1] }] },
    ];
    let square = harness.mesh(&built, &[leaf, leaf]);
    let kind = FieldKind {
        mesh: square,
        casts_shadows: false,
        ring_grass: false,
        impostor: None,
        vine: false,
        palettes: 0,
    };
    harness.renderer.set_field_kinds(&[kind]).expect("kinds");
    let plants = [FieldInstance::new(Vec3::ZERO, 0, 127, 0, 0)];
    let chunk =
        FieldChunk { kind: 0, roots_min: Vec3::ZERO, roots_max: Vec3::ZERO, instances: &plants, far: false };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    let at = |z: f32| {
        CameraData::look_at(Vec3::new(0.0, 0.5, z), Vec3::new(0.0, 0.5, 0.0), Vec3::Y, 0.9, 1.0, 0.05)
    };
    (harness.camera, harness.time_seconds) = (at(3.5), 10.0);
    harness.render();
    harness.camera = at(6.0);
    let (mut frames, mut depths) = (Vec::new(), Vec::new());
    for &time in times {
        harness.time_seconds = time;
        if off {
            let readback = Readback::new(&harness.gpu, (SIDE, SIDE), 4);
            let reads: [Read<'_>; 1] = [(|t| t.depth, &readback)];
            frames.push(harness.render_reading(&reads));
            depths.push(readback.texels(&harness.gpu));
        } else {
            frames.push(harness.render());
        }
    }
    Faded { frames, depths, stats: harness.renderer.stats() }
}

/// A crossfading chunk's frame half way through its fade, against its two levels drawn steady:
/// each pixel's level (1 for the incoming lit one, 0 for the dark one, `None` where both draw it
/// alike), and how many pixels are neither's.
fn fade_levels(half: &Frame, light: &Frame, dark: &Frame) -> (Vec<Option<u8>>, u32) {
    let mut neither = 0;
    let levels = (0..(SIDE * SIDE) as usize)
        .map(|at| {
            let pixel = half.pixels[at];
            match (pixel == light.pixels[at], pixel == dark.pixels[at]) {
                (true, true) => None,
                (true, false) => Some(1),
                (false, true) => Some(0),
                (false, false) => {
                    neither += 1;
                    None
                }
            }
        })
        .collect();
    (levels, neither)
}

/// The incoming level's share of the pixels a fade's frame gives one level, and how many those are.
fn lit_share(levels: &[Option<u8>]) -> (f32, usize) {
    let given: Vec<u8> = levels.iter().flatten().copied().collect();
    (given.iter().filter(|&&level| level == 1).count() as f32 / given.len().max(1) as f32, given.len())
}

/// A crossfading field chunk's two levels cover each pixel once, in the main pass and the scene
/// prepass (M6 G2c, G2c's row): half way through its fade, before a grey sky, every pixel is the
/// dark level's or the lit level's as each draws it steady, never the sky through a hole, black or
/// a blend, half of them each; the prepass's depth under each pixel is its own level's alone; and
/// once the fade is over the frame is the switch's at once.
#[test]
#[ignore = "needs a GPU"]
fn a_crossfading_field_chunks_two_levels_cover_each_pixel_once() {
    // Each level in front in turn: a pixel either level failed to cut would hide the other there.
    for dark_in_front in [false, true] {
        crossfade_without_msaa(dark_in_front);
    }
}

fn crossfade_without_msaa(dark_in_front: bool) {
    let (half, over) = (10.1 + 0.125, 10.1 + 0.25);
    let pop = Fading { crossfade: false, msaa: Msaa::Off, forced: None, dark_in_front };
    let popped = fading_square(pop, &[10.1]);
    assert_eq!(popped.stats.foliage_field.chunks_fading, 0, "{:?}", popped.stats.foliage_field);
    let dark = fading_square(Fading { forced: Some(0), ..pop }, &[10.1]);
    let faded = fading_square(Fading { crossfade: true, ..pop }, &[10.1, half, over]);
    let counters = faded.stats.foliage_field;
    assert_eq!((counters.chunks_fading, counters.draws), (0, 1), "over: {counters:?}");
    let counters = fading_square(Fading { crossfade: true, ..pop }, &[10.1, half]).stats.foliage_field;
    assert_eq!((counters.chunks_fading, counters.draws), (1, 2), "two levels, alpha-tested: {counters:?}");

    let (light, dark_frame, frame) = (&popped.frames[0], &dark.frames[0], &faded.frames[1]);
    let sky = light.pixels[0];
    // The dark level differs from the sky and the lit level wherever it draws, so a hole through it
    // can't pass as it.
    let apart = (0..frame.pixels.len())
        .filter(|&at| dark_frame.pixels[at] != sky && light.pixels[at] != dark_frame.pixels[at])
        .count();
    assert!(apart > 400, "the levels draw apart from the sky and each other: {apart}");
    let (levels, neither) = fade_levels(frame, light, dark_frame);
    let (share, given) = lit_share(&levels);
    eprintln!(
        "main pass, dark in front {dark_in_front}: {given} px given a level, {share} lit, {neither} neither"
    );
    assert_eq!(neither, 0, "each pixel one level's, never the sky, black or a blend");
    assert!(given > 400, "the squares are drawn: {given}");
    // Step 8 of 16: half of each 4 × 4 tile, give or take the squares' edge tiles.
    assert!((0.45..=0.55).contains(&share), "the incoming level's share {share}");

    // The scene prepass cuts as the main pass does: each pixel's depth is its level's alone.
    let (light_depth, dark_depth, depths) = (&popped.depths[0], &dark.depths[0], &faded.depths[1]);
    let mut wrong = 0;
    for (at, level) in levels.iter().enumerate() {
        let expected = match level {
            Some(1) => light_depth[at],
            Some(_) => dark_depth[at],
            None => continue,
        };
        wrong += u32::from(depths[at] != expected);
    }
    assert_eq!(wrong, 0, "the prepass's depth under each pixel is its own level's");
    assert_eq!(faded.frames[2].pixels, light.pixels, "once over, the switch's frame");
    assert_eq!(faded.depths[2], *light_depth, "and its depth");
}

/// The same under MSAA ×4 with alpha-to-coverage, as the phones draw cards (`fs_foliage_coverage`):
/// half way through, every pixel is one level's as it resolves steady, edges included, never the
/// grey sky through a hole, black or both levels' samples at once.
#[test]
#[ignore = "needs a GPU"]
fn a_crossfade_covers_each_pixel_once_under_alpha_to_coverage() {
    for dark_in_front in [false, true] {
        let pop = Fading { crossfade: false, msaa: Msaa::X4, forced: None, dark_in_front };
        let light = fading_square(pop, &[10.1]).frames.remove(0);
        let dark = fading_square(Fading { forced: Some(0), ..pop }, &[10.1]).frames.remove(0);
        let mid = fading_square(Fading { crossfade: true, ..pop }, &[10.1, 10.1 + 0.125]);
        let counters = mid.stats.foliage_field;
        assert_eq!((counters.chunks_fading, counters.draws), (1, 2), "{counters:?}");
        let (levels, neither) = fade_levels(&mid.frames[1], &light, &dark);
        let (share, given) = lit_share(&levels);
        eprintln!(
            "alpha-to-coverage, dark in front {dark_in_front}: {given} px given a level, {share} lit, {neither} neither"
        );
        assert_eq!(neither, 0, "each pixel one level's, never the sky, black or a blend");
        assert!(given > 400, "the squares are drawn: {given}");
        assert!((0.45..=0.55).contains(&share), "the incoming level's share {share}");
    }
}

/// How [`fading_impostor`] draws: the tier's crossfade, whether it draws impostors at all, the frames' weather
/// (M6 G4: a wet one draws through the weathered twins), and, under temporal AA, the main pass's depth (M6 W28a;
/// `None` draws without temporal AA, every pixel at its centre), held to the main pass's own depth where `held_own`
/// ([`cut_away`]).
#[derive(Clone, Copy)]
struct ImpostorFade {
    crossfade: bool,
    impostors: bool,
    weather: Weather,
    main_depth: Option<MainDepth>,
    held_own: bool,
}

/// Adds an environment alpha-tested square at `at` whose every texel is cut (its alpha 0), facing +Z: it draws
/// nothing, in the prepass or the main pass, yet has no `Equal` twin, so it holds each frame to the main pass's own
/// depth (M6 W28a): the same frame, on the same renderer, on its own depth.
fn cut_away(harness: &mut Harness, at: Vec3) {
    let cut = EnvironmentMaterial {
        base_color: [1.0, 1.0, 1.0, 0.0],
        alpha: AlphaMode::Mask { cutoff: 0.5 },
        ..EnvironmentMaterial::default()
    };
    let cut = harness.material(&cut, &[]);
    let square = harness.mesh(&mesh(vec![square(at, Vec3::Z, Vec3::X, 0.2)], None), &[cut]);
    harness.add(square, Mat4::IDENTITY);
}

/// A field tree with an impostor atlas whose one level is a lit square before a dark one half a metre
/// behind it, over a grey sky (M6 G2c at its rebase onto W16): its impostor's card, a green disc a cell
/// wide, stands between the two, at the centre of the sphere around the mesh, facing the eye. The tier's
/// levels switch at 1, 2 and 3 m, so the camera 3.5 m off it at 10 s draws the mesh, and 6 m off from
/// 10.1 s draws the impostor, past the last switch. The frames at `times`, and the last one's field
/// stats; the frames draw weathered where `arm`'s weather is wet.
fn fading_impostor(arm: ImpostorFade, times: &[f64]) -> (Vec<Frame>, sapphire_render::FieldStats) {
    let temporal = arm.main_depth.is_some();
    let main_depth = arm.main_depth.unwrap_or_default();
    let mut settings = RenderSettings { msaa: Msaa::Off, temporal, main_depth, ..RenderSettings::default() };
    settings.foliage_field.level_distances = [1, 2, 3];
    settings.foliage_field.crossfade = arm.crossfade;
    settings.foliage_field.impostors = arm.impostors;
    let mut harness = Harness::new(settings);
    harness.shadow_tint = Vec3::splat(0.3);
    let grey = Vec3::splat(0.5);
    harness.sky = SkyGradient { zenith: grey, horizon: grey, ground: grey };
    let map = card_map(&harness.gpu, |_, _| 1.0);
    let leaf = harness.material(&flat(0.8, 0.0, STILL), &[(CARD, &map)]);
    let data =
        stored(FoliageVertex { sway: 0.0, bend: 0.0, flutter: 0.0, phase: 0.0, gradient: 0.6, hang: 0.0 });
    let lit = square(Vec3::new(0.0, 0.5, 0.25), Vec3::Z, Vec3::X, 0.5);
    let mut behind = square(Vec3::new(0.0, 0.5, -0.25), Vec3::Z, Vec3::X, 0.5);
    behind.0.iter_mut().for_each(|vertex| vertex.color = [0; 3]);
    let tree = harness.mesh(&mesh(vec![lit, behind], Some(data)), &[leaf, leaf]);
    let impostor = Some(disc_atlas(&harness.gpu, 0.2));
    let kinds = [FieldKind {
        mesh: tree,
        casts_shadows: false,
        ring_grass: false,
        impostor,
        vine: false,
        palettes: 0,
    }];
    harness.renderer.set_field_kinds(&kinds).expect("kinds");
    let plants = [FieldInstance::new(Vec3::ZERO, 0, 127, 0, 0)];
    let chunk =
        FieldChunk { kind: 0, roots_min: Vec3::ZERO, roots_max: Vec3::ZERO, instances: &plants, far: false };
    harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    let at = |z: f32| {
        CameraData::look_at(Vec3::new(0.0, 0.5, z), Vec3::new(0.0, 0.5, 0.0), Vec3::Y, 0.5, 1.0, 0.05)
    };
    if arm.held_own {
        cut_away(&mut harness, Vec3::new(0.0, 0.5, -2.0));
    }
    (harness.camera, harness.time_seconds, harness.weather) = (at(3.5), 10.0, arm.weather);
    harness.render();
    harness.camera = at(6.0);
    let mut frames = Vec::new();
    for &time in times {
        harness.time_seconds = time;
        frames.push(harness.render());
    }
    let stats = harness.renderer.stats();
    let weathered = u32::from(arm.weather.wetness > 0.0);
    assert_eq!(
        stats.foliage_weather.weathered, weathered,
        "weathered where wet: {:?}",
        stats.foliage_weather
    );
    if arm.main_depth.is_some() {
        let ties = harness.gpu.caps().depth32float_stencil8;
        let taken = if ties && !arm.held_own { main_depth } else { MainDepth::Own };
        assert_eq!(stats.main_depth, taken, "the main pass's depth asked for, where the device keeps ties");
    }
    (frames, stats.foliage_field)
}

/// A tree's switch from its last level to its impostor crossfades on a tier whose crossfade is on (M6
/// G2c at its rebase onto W16, the desktops'): half way through, each pixel is the level's or the
/// impostor's as each draws it steady, never the sky through a hole, black or a blend. Where the level's
/// lit square stands in front of the impostor's card, half of the square's pixels show the card: so
/// the outgoing level cuts, and a switch that popped would show only the card there. Where the card
/// stands over the sky, half its pixels are the sky, so the incoming impostor cuts too. Once over, the
/// frame is the pop's. A wet frame's weathered twins of the level and the impostor (M6 G4) cut alike.
#[test]
#[ignore = "needs a GPU"]
fn a_trees_switch_to_its_impostor_crossfades_and_both_cut() {
    for weather in [Weather::DRY, Weather { wetness: 1.0, ..Weather::DRY }] {
        impostor_switch_cuts(weather);
    }
}

fn impostor_switch_cuts(weather: Weather) {
    let (half, over) = (10.1 + 0.125, 10.1 + 0.25);
    let times = [10.1, half, over];
    let arm = |crossfade, impostors| ImpostorFade {
        crossfade,
        impostors,
        weather,
        main_depth: None,
        held_own: false,
    };
    let (cards, popped) = fading_impostor(arm(false, true), &times);
    assert_eq!((popped.impostor_draws, popped.chunks_fading), (1, 0), "{popped:?}");
    let (levels, steady) = fading_impostor(arm(false, false), &times);
    assert_eq!((steady.impostor_draws, steady.chunks_fading), (0, 0), "{steady:?}");
    let (faded, ended) = fading_impostor(arm(true, true), &times);
    assert_eq!((ended.impostor_draws, ended.chunks_fading), (1, 0), "over: {ended:?}");
    let (_, mid) = fading_impostor(arm(true, true), &times[..2]);
    assert_eq!((mid.impostor_draws, mid.chunks_fading), (1, 1), "both drawn half way: {mid:?}");
    assert_eq!(faded[2].pixels, cards[2].pixels, "once over, the pop's frame");

    let (card, level, frame) = (&cards[1], &levels[1], &faded[1]);
    let sky = level.pixels[0];
    // Each pixel the two steady frames differ at: the impostor's (true) or the level's (false).
    let (mut in_front, mut over_sky, mut neither) = ((0, 0), (0, 0), 0);
    for at in 0..frame.pixels.len() {
        let (pixel, steady_card, steady_level) = (frame.pixels[at], card.pixels[at], level.pixels[at]);
        if steady_card == steady_level {
            neither += u32::from(pixel != steady_card);
            continue;
        }
        let tally = if steady_level == sky { &mut over_sky } else { &mut in_front };
        match (pixel == steady_card, pixel == steady_level) {
            (true, false) => tally.0 += 1,
            (false, true) => tally.1 += 1,
            _ => neither += 1,
        }
    }
    eprintln!(
        "impostor switch, wetness {}: square {in_front:?} (card, level), over the sky {over_sky:?}, {neither} neither",
        weather.wetness
    );
    assert_eq!(neither, 0, "each pixel the level's or the impostor's, never a hole, black or a blend");
    let share = |(card, level): (u32, u32)| card as f32 / (card + level).max(1) as f32;
    assert!(in_front.0 + in_front.1 > 200 && over_sky.0 + over_sky.1 > 100, "{in_front:?} {over_sky:?}");
    // Step 8 of 16: the impostor takes half of each 4 × 4 tile, give or take the edges' tiles.
    assert!((0.4..=0.6).contains(&share(in_front)), "the outgoing level cuts: {in_front:?}");
    assert!((0.4..=0.6).contains(&share(over_sky)), "the incoming impostor cuts: {over_sky:?}");
}

/// Texels of `new` left black (the main pass's clear, where nothing it drew passed `Equal` and the sky, at the far
/// plane alone, didn't either) where `old` drew something: holes (M6 W28a, as `render::depth_equal`'s).
fn holes(new: &Frame, old: &Frame) -> usize {
    let black = |texel: &[u8; 4]| texel[..3] == [0; 3];
    new.pixels.iter().zip(&old.pixels).filter(|(new, old)| black(new) && !black(old)).count()
}

/// How many texels of `new` and `old` differ in any byte, and the largest difference of a channel.
fn differences(new: &Frame, old: &Frame) -> (usize, u8) {
    let differ = new.pixels.iter().zip(&old.pixels).filter(|(new, old)| new != old).count();
    let largest = new
        .pixels
        .iter()
        .zip(&old.pixels)
        .flat_map(|(new, old)| new.iter().zip(old).map(|(new, old)| new.abs_diff(*old)));
    (differ, largest.max().unwrap_or(0))
}

/// The largest difference of a channel a depth-equal frame may show beside its own-depth twin (M6 W28a): temporal
/// AA carries a code or so of a first frame's moves on Metal (M6 F5b), far under what a texel the main pass left to
/// another surface shows (a leaf's grey or the impostor's green against the red ground or the black sky).
const EQUAL_DRIFT: u8 = 8;

/// Frames, each with its scene prepass's depth.
type Drawn = Vec<(Frame, Vec<[u8; 4]>)>;

/// A nature frame (M6 W28a), drawn by temporal AA with the main pass's depth `main_depth` in `weather`: two field
/// trees of bark and alpha-tested cards swaying in the wind, the nearer at its mesh and the farther, past the tier's
/// last switch (the levels at 4, 5 and 6 m), as its kind's impostor; a clump of the ring's grass; an entity of the
/// same cards; all on red ground under a black sky, lit from the left. Asked for the prepass's depth, so the field's
/// twins and the impostor's prepass piece are built (where the device keeps ties); `held_own` holds every frame to the
/// main pass's own depth ([`cut_away`]). Returns five frames, a time step apart, with the scene prepass's depth of each, and the last one's
/// stats.
fn nature_frames(weather: Weather, held_own: bool) -> (Drawn, sapphire_render::RenderStats) {
    let main_depth = MainDepth::FromPrepass;
    let mut settings =
        RenderSettings { msaa: Msaa::Off, temporal: true, main_depth, ..RenderSettings::default() };
    settings.foliage_field.level_distances = [4, 5, 6];
    let mut harness = Harness::new(settings);
    harness.wind = Wind { direction: Vec3::new(1.0, 0.0, 0.4), strength: 1.0, gustiness: 0.5 }.into();
    harness.weather = weather;
    harness.sun.direction = -Vec3::new(-1.0, 0.8, 0.3).normalize();
    harness.shadow_tint = Vec3::splat(0.2);
    harness.time_seconds = 12.0;
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, -1.0), Vec3::Y, 0.9, 1.0, 0.05);
    let plant = plant_swaying(&mut harness, 0.4);
    let tree = FieldKind {
        mesh: plant,
        casts_shadows: true,
        ring_grass: false,
        impostor: Some(disc_atlas(&harness.gpu, 0.2)),
        vine: false,
        palettes: 0,
    };
    harness.renderer.set_field_kinds(&[tree, grass_kind(plant)]).expect("kinds");
    let near = [FieldInstance::new(Vec3::new(-0.6, 0.0, 0.0), 0, 255, 0, 0)];
    let far = [FieldInstance::new(Vec3::new(0.6, 0.0, -20.0), 40, 255, 0, 0)];
    let grass: Vec<FieldInstance> = (0..6)
        .map(|i| FieldInstance::new(Vec3::new(-0.2 + 0.15 * i as f32, 0.0, 0.8), i * 37, 120, 0, 0))
        .collect();
    let chunks = [(0, &near[..]), (0, &far[..]), (1, &grass[..])].map(|(kind, instances)| {
        let roots = instances.iter().map(|plant| Vec3::from(plant.position));
        let (low, high) = roots.fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(low, high), root| {
            (low.min(root), high.max(root))
        });
        FieldChunk { kind, roots_min: low, roots_max: high, instances, far: false }
    });
    harness.renderer.place_field_cell([0, 0], &chunks).expect("a cell");
    harness.add(
        plant,
        Mat4::from_scale_rotation_translation(
            Vec3::splat(1.5),
            glam::Quat::IDENTITY,
            Vec3::new(0.9, 0.0, 0.3),
        ),
    );
    let ground = EnvironmentMaterial {
        base_color: [0.8, 0.1, 0.1, 1.0],
        specular_clamp: 0.0,
        wrap: 0.0,
        terminator: Terminator { width: 0.0, growth: 0.0, band: None },
        distance: DistanceStylization { start: 0.0, end: 0.0, desaturation: 0.0 },
        ..EnvironmentMaterial::default()
    };
    let ground = harness.material(&ground, &[]);
    let floor =
        harness.mesh(&mesh(vec![square(Vec3::new(0.0, 0.0, -8.0), Vec3::Y, Vec3::X, 16.0)], None), &[ground]);
    harness.add(floor, Mat4::IDENTITY);
    if held_own {
        cut_away(&mut harness, Vec3::new(0.0, 0.5, -3.0));
    }
    let mut frames = Vec::new();
    for _ in 0..5 {
        let depths = Readback::new(&harness.gpu, (SIDE, SIDE), 4);
        let reads: [Read<'_>; 1] = [(|t| t.depth, &depths)];
        let frame = harness.render_reading(&reads);
        frames.push((frame, depths.texels(&harness.gpu)));
        harness.time_seconds += 1.0 / 60.0;
    }
    (frames, harness.renderer.stats())
}

/// A nature frame testing `Equal` against the scene prepass's depth draws what it drew with its own (M6 W28a): the
/// field's trees at their mesh (opaque bark, alpha-tested cards) and as an impostor, the ring's grass and an entity's
/// cards, swaying, dry and wet (the weathered twins), each frame with no hole (a texel the main pass left at its
/// clear, where the prepass's depth held something no draw of the main pass matched), the same texels drawn, within
/// [`EQUAL_DRIFT`] of a channel, and the same scene prepass depth and field draws. Its reference is the same renderer
/// held to its own depth by a draw with no twin ([`nature_frames`]' `held_own`), since only a renderer that may test
/// `Equal` draws the impostor in the prepass (M6 W28a). A device without the stencil's tie bit keeps its own depth.
#[test]
#[ignore = "needs a GPU"]
fn a_nature_frame_on_the_prepass_s_depth_draws_what_it_drew_on_its_own() {
    for weather in [Weather::DRY, Weather { wetness: 1.0, ..Weather::DRY }] {
        let (own, own_stats) = nature_frames(weather, true);
        let (equal, stats) = nature_frames(weather, false);
        let label = format!("wetness {}", weather.wetness);
        let ties = Harness::exact().gpu.caps().depth32float_stencil8;
        assert_eq!(own_stats.main_depth, MainDepth::Own, "{label}");
        assert_eq!(stats.main_depth, if ties { MainDepth::FromPrepass } else { MainDepth::Own }, "{label}");
        let field = stats.foliage_field;
        let meshes: u32 = field.plants_by_level.iter().sum();
        assert_eq!(
            (field.impostors, meshes),
            (1, 7),
            "{label}: a far tree's impostor, a tree and grass: {field:?}"
        );
        for (index, ((new, new_depth), (old, old_depth))) in equal.iter().zip(&own).enumerate() {
            let id = format!("{label}, frame {index}");
            let (differ, largest) = differences(new, old);
            let drawn = |frame: &Frame| (0..SIDE * SIDE).filter(|&i| frame.drawn(i % SIDE, i / SIDE)).count();
            let changed =
                (0..SIDE * SIDE).filter(|&i| new.drawn(i % SIDE, i / SIDE) != old.drawn(i % SIDE, i / SIDE));
            eprintln!(
                "depth-equal nature frame, {id}: {} drawn, {differ} texels differ, by {largest} at most, {} holes",
                drawn(old),
                holes(new, old)
            );
            assert_eq!(holes(new, old), 0, "{id}: no texel left at the main pass's clear");
            assert_eq!(changed.count(), 0, "{id}: the same texels drawn");
            assert!(largest <= EQUAL_DRIFT, "{id}: no texel left to another surface ({largest})");
            assert!(new_depth == old_depth, "{id}: the same scene prepass depth");
        }
        // The same field drawn by the same pipelines (both built the twins and the impostor's prepass piece); the
        // square under the ground is the reference's alone.
        let (new, old) = (stats.foliage_field, own_stats.foliage_field);
        let of = |field: sapphire_render::FieldStats| {
            (field.draws, field.impostor_draws, field.pipelines, field.plants)
        };
        assert_eq!(of(new), of(old), "{label}");
    }
}

/// A tree's crossfade to its impostor testing `Equal` (M6 W28a): half way through, with each of its level and its
/// impostor cutting the other's pixels by dither, the frame on the prepass's depth draws what it draws on its own, dry
/// and wet, with no hole and the same texels drawn over the grey sky, within [`EQUAL_DRIFT`].
#[test]
#[ignore = "needs a GPU"]
fn a_trees_crossfade_to_its_impostor_draws_alike_testing_equal() {
    let (half, over) = (10.1 + 0.125, 10.1 + 0.25);
    let times = [10.1, half, over];
    for weather in [Weather::DRY, Weather { wetness: 1.0, ..Weather::DRY }] {
        // The reference: the same renderer held to its own depth, since only one that may test `Equal` draws the
        // impostor in the prepass (M6 W28a).
        let arm = |held_own| ImpostorFade {
            crossfade: true,
            impostors: true,
            weather,
            main_depth: Some(MainDepth::FromPrepass),
            held_own,
        };
        let (own, _) = fading_impostor(arm(true), &times);
        let (equal, _) = fading_impostor(arm(false), &times);
        let (_, mid) = fading_impostor(arm(false), &times[..2]);
        assert_eq!((mid.impostor_draws, mid.chunks_fading), (1, 1), "both drawn half way: {mid:?}");
        assert_eq!(equal.len(), times.len());
        for (index, (new, old)) in equal.iter().zip(&own).enumerate() {
            let id = format!("wetness {}, frame {index}", weather.wetness);
            let (differ, largest) = differences(new, old);
            eprintln!("depth-equal crossfade, {id}: {differ} texels differ, by {largest} at most");
            assert_eq!(holes(new, old), 0, "{id}: no hole");
            assert!(largest <= EQUAL_DRIFT, "{id}: each texel the level's or the impostor's ({largest})");
        }
    }
}

/// An impostor tree draws in the scene prepass, cut as the main pass cuts it, where the main pass may test `Equal`
/// (M6 W28a): [`far_tree`]'s green disc covers the prepass's depth where the main pass drew it (the main pass taking
/// the prepass's depth, so a texel it drew is one the prepass covered, up to temporal AA's resolve at the disc's
/// edge), and nothing else; without the prepass's impostors (`FieldSettings::impostor_prepass` off,
/// `--impostor-prepass off`, as before W28a), or on a device without the stencil's tie bit, where its prepass piece
/// isn't built (as on Mobile-High), the depth holds none.
#[test]
#[ignore = "needs a GPU"]
fn an_impostor_writes_the_scene_prepass_s_depth_where_its_card_covers() {
    for impostor_prepass in [true, false] {
        let mut harness = Harness::new(RenderSettings {
            msaa: Msaa::Off,
            temporal: true,
            main_depth: MainDepth::FromPrepass,
            foliage_field: FieldSettings { impostor_prepass, ..FieldSettings::default() },
            ..RenderSettings::default()
        });
        let ties = harness.gpu.caps().depth32float_stencil8;
        harness.camera = CameraData::look_at(
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, -1.0),
            Vec3::Y,
            0.02,
            1.0,
            0.05,
        );
        let plant = plant(&mut harness);
        let kinds = [FieldKind {
            mesh: plant,
            casts_shadows: true,
            ring_grass: false,
            impostor: Some(disc_atlas(&harness.gpu, 0.16)),
            vine: false,
            palettes: 0,
        }];
        harness.renderer.set_field_kinds(&kinds).expect("kinds");
        let plants = [FieldInstance::new(Vec3::new(0.0, 0.0, -200.0), 0, 255, 0, 0)];
        let at = Vec3::from(plants[0].position);
        let chunk = FieldChunk { kind: 0, roots_min: at, roots_max: at, instances: &plants, far: false };
        harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
        harness.render();
        let depths = Readback::new(&harness.gpu, (SIDE, SIDE), 4);
        let reads: [Read<'_>; 1] = [(|t| t.depth, &depths)];
        let frame = harness.render_reading(&reads);
        let depths = depths.texels(&harness.gpu);
        let stats = harness.renderer.stats().foliage_field;
        assert_eq!((stats.impostors, stats.impostor_draws), (1, 1), "{stats:?}");
        let prepass = harness.renderer.stats().passes.scene_prepass;
        let cards = u32::from(impostor_prepass && ties);
        assert_eq!(prepass.considered, cards);
        assert_eq!(prepass.triangles, u64::from(cards) * 2);
        let (mut drawn, mut covered, mut mismatched) = (0, 0, 0);
        for y in 0..SIDE {
            for x in 0..SIDE {
                let deep = depth(&depths[(y * SIDE + x) as usize]) > 0.0;
                drawn += usize::from(frame.drawn(x, y));
                covered += usize::from(deep);
                mismatched += usize::from(deep != frame.drawn(x, y));
            }
        }
        eprintln!(
            "impostor prepass {impostor_prepass}: {drawn} texels drawn, {covered} in the prepass's depth"
        );
        assert!(drawn > 20, "the impostor's disc is drawn");
        if impostor_prepass && ties {
            assert_eq!(harness.renderer.stats().main_depth, MainDepth::FromPrepass);
            assert!(
                mismatched * 10 <= drawn,
                "the prepass and the main pass cover the same texels: {mismatched}"
            );
        } else {
            assert_eq!(covered, 0, "the main view's alone");
        }
    }
}

/// What the desktops' press holds: the trenches' buffer (M6 V8b), its header and then 512² texels of two bytes and
/// their heights of two, where it lives (M6 V8c).
const PRESS_BYTES: u64 = 4 * 512 * 512 + 512;

/// Whether two texels of the press part by more than the GPU's rounding: a unit, or another height under a press.
fn parted((a, b): &(&PressTexel, &PressTexel)) -> bool {
    a.units.abs_diff(b.units) > 1 || (a.height != b.height && a.units > 0 && b.units > 0)
}

/// What [`press_walk`] gives back: the GPU's press (its side and texels), none without one; the twin's texels; the
/// last frame drawn; and the counters.
type PressWalk = (Option<(u32, Vec<PressTexel>)>, Vec<PressTexel>, Frame, sapphire_render::RenderStats);

/// M6 V8a: a body walking over a floor, frame `i` at `10 + i / 30` seconds (`None`: no body that frame), with deep
/// snow's press made where `cover` declares a load whose weather may lay one; the frame at `lose` (an index into
/// `walk`) is prepared and lost, before the frame at `reset` the interaction buffer starts over, as a zone's
/// change starts it, and from the frame at `snow`'s index on its density of snow falls. Beside it, the press's CPU twin (`PressFrames` and `press_texel`) runs on the same frames.
/// The GPU's press, the twin's, the last frame drawn and the counters.
fn press_walk(
    settings: RenderSettings,
    cover: bool,
    walk: &[(u32, Option<Vec3>)],
    lose: Option<usize>,
    reset: Option<usize>,
    snow: Option<(usize, f32)>,
) -> PressWalk {
    use sapphire_render::snow_press::{PressFrames, press_texel};
    let grid = settings.snow_press.grid(&settings.grass_trail);
    let mut harness = Harness::new(settings);
    harness.sun.direction = -Vec3::new(-1.0, 0.8, 0.3).normalize();
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    if cover {
        let inventory = sapphire_render::PipelineInventory {
            cover_surfaces: true,
            ..sapphire_render::PipelineInventory::default()
        };
        harness.renderer.prewarm(&inventory);
    }
    let ground = EnvironmentMaterial { base_color: [0.6, 0.6, 0.6, 1.0], ..EnvironmentMaterial::default() };
    let ground = harness.material(&ground, &[]);
    let floor = harness.mesh(&mesh(vec![square(Vec3::ZERO, Vec3::Y, Vec3::X, 3.0)], None), &[ground]);
    harness.add(floor, Mat4::IDENTITY);
    let mut twin = PressFrames::default();
    let mut texels = vec![PressTexel::default(); (grid.texels * grid.texels) as usize];
    let mut last = None;
    for (index, &(frame, place)) in walk.iter().enumerate() {
        if Some(index) == reset {
            harness.renderer.reset_interaction_buffer(true);
            twin.reset();
        }
        if let Some((from, density)) = snow.filter(|&(from, _)| from == index) {
            let layer = sapphire_look::Precipitation {
                kind: sapphire_look::PrecipitationKind::Snow,
                density,
                size: 1.0,
                speed: 1.0,
            };
            harness.precipitation.layers[0] = Some(layer);
            assert_eq!(from, index);
        }
        let snowfall = sapphire_render::snow_press::snowfall(&harness.precipitation);
        harness.time_seconds = 10.0 + f64::from(frame) / 30.0;
        harness.bodies = place
            .map(|place| CharacterBody::capsule(place, place + Vec3::Y * 1.4, 0.3))
            .into_iter()
            .collect();
        let made =
            twin.frame(&grid, harness.time_seconds, harness.camera.position, &harness.bodies, snowfall);
        if Some(index) == lose {
            twin.frame_lost();
            harness.lose();
            continue;
        }
        if made.writes() && grid.texels > 0 {
            let n = grid.texels;
            texels =
                (0..n * n).map(|i| press_texel(texels[i as usize], [i % n, i / n], &made.uniforms)).collect();
        }
        last = Some(harness.render());
    }
    let press = harness.renderer.snow_press_texels();
    (press, texels, last.expect("a frame drawn"), harness.renderer.stats())
}

/// M6 V8a: deep snow's press after a body's walk, a frame lost on the way, matches its CPU twin to within one unit
/// at every texel, the lane pressed and the rest untouched; a frame after it with no body and no snow falling draws
/// nothing and leaves the press as it was; and the press moves no pixel of a frame with no snow on the ground, whose
/// cover alone draws it (M6 V8b).
#[test]
#[ignore = "needs a GPU"]
fn the_press_after_a_walk_matches_its_twin_and_a_still_frame_writes_nothing() {
    let settings = RenderSettings { msaa: Msaa::Off, temporal: false, ..RenderSettings::default() };
    let walk: Vec<(u32, Option<Vec3>)> =
        (0..8).map(|i| (i, Some(Vec3::new(-1.2 + 0.2 * i as f32, 0.0, 0.3)))).collect();
    let (press, twin, walked, stats) = press_walk(settings, true, &walk, Some(3), None, None);
    let (side, press) = press.expect("a press");
    assert_eq!(side, 512);
    let made = stats.grass_trail.press;
    assert_eq!((made.refills, made.bodies, made.bytes, made.pipelines), (1, 1, PRESS_BYTES, 1), "{made:?}");
    // The whole square, every press tier's refill again since the rectangle's kill line (line 78); the rectangle's
    // arm takes the lane's bounds alone (M6 V8d), which `the_press_refilled_over_its_rectangle_is_the_whole_squares_
    // bit_for_bit` holds to this, bit for bit.
    assert_eq!(made.texels, 512 * 512, "{made:?}");
    let off = press.iter().zip(&twin).filter(parted).count();
    assert_eq!(off, 0, "texels more than a unit from the twin");
    let pressed = press.iter().filter(|texel| texel.units > 0).count();
    // The lane: about 1.4 m long and 0.6 m wide, in 6.25 cm texels.
    assert!((150..600).contains(&pressed), "{pressed} texels pressed");
    // No grass, no trail: the trail's own counters are untouched.
    assert_eq!((stats.grass_trail.refills, stats.grass_trail.bytes), (0, 0), "{:?}", stats.grass_trail);
    // One frame more, the body gone and no snow falling: nothing drawn, nothing changed.
    let mut still = walk.clone();
    still.push((8, None));
    let (after, _, _, stats) = press_walk(settings, true, &still, Some(3), None, None);
    assert_eq!((stats.grass_trail.press.refills, stats.grass_trail.press.texels), (0, 0));
    assert_eq!(after.expect("a press").1, press, "a still frame leaves the press as it was");
    // No snow lies: the same walk without the press draws the same pixels.
    let (none, _, unpressed, stats) = press_walk(settings, false, &walk, Some(3), None, None);
    assert!(none.is_none());
    assert_eq!((stats.grass_trail.press.bytes, stats.grass_trail.press.pipelines), (0, 0));
    assert_eq!(walked.pixels, unpressed.pixels);
}

/// The press's heights on the GPU are the twin's: a body walks east over the floor, then north 3 m over it, each texel
/// it crossed twice holding the second walk's height, the wrap of the heights below 0 among them.
#[test]
#[ignore = "needs a GPU"]
fn a_walk_over_another_holds_the_heights_its_twin_holds() {
    let settings = RenderSettings { msaa: Msaa::Off, temporal: false, ..RenderSettings::default() };
    let mut walk: Vec<(u32, Option<Vec3>)> =
        (0..8).map(|i| (i, Some(Vec3::new(-0.8 + 0.2 * i as f32, 0.0, 0.3)))).collect();
    walk.push((8, None));
    walk.extend((0..8).map(|i| (9 + i, Some(Vec3::new(0.0, 3.0, -0.5 + 0.2 * i as f32)))));
    let (press, twin, _, _) = press_walk(settings, true, &walk, None, None, None);
    let (_, press) = press.expect("a press");
    assert_eq!(press.iter().zip(&twin).filter(parted).count(), 0, "texels parted from the twin");
    let heights = [-0.3, 2.7].map(sapphire_render::snow_press::press_height);
    let held =
        heights.map(|height| press.iter().filter(|texel| texel.units > 0 && texel.height == height).count());
    assert!(held.iter().all(|&held| held > 80), "both walks' texels: {held:?}");
    assert!(press.iter().all(|texel| texel.units > 0 || texel.height == 0), "none at rest holds a height");
}

/// M6 V8b, a fix after its review: the trenches read the press the last refill that ran left, when the walk's last
/// frame is the one lost: the buffer holds the frame before it (the twin's, which skipped it), not what the lost frame
/// would have pressed (the same walk with that frame drawn).
#[test]
#[ignore = "needs a GPU"]
fn a_lost_last_frame_leaves_the_trenches_the_refill_before_it() {
    let settings = RenderSettings { msaa: Msaa::Off, temporal: false, ..RenderSettings::default() };
    let walk: Vec<(u32, Option<Vec3>)> =
        (0..8).map(|i| (i, Some(Vec3::new(-1.2 + 0.2 * i as f32, 0.0, 0.3)))).collect();
    let (drawn, _, _, _) = press_walk(settings, true, &walk, None, None, None);
    let (_, drawn) = drawn.expect("a press");
    let (press, twin, _, _) = press_walk(settings, true, &walk, Some(walk.len() - 1), None, None);
    let (_, press) = press.expect("a press");
    // The press the trenches read is the refill before the lost frame.
    let off = press.iter().zip(&twin).filter(parted).count();
    assert_eq!(off, 0, "texels more than a unit from the refill before the lost frame");
    let moved = press.iter().zip(&drawn).filter(parted).count();
    assert!(moved > 10, "the lost frame would have pressed {moved} texels more");
}

/// A frame without a view, as a window whose surface gives no image prepares, leaves deep snow's trenches and grass's
/// trail as they were: the frame after it starts neither over, and every texel a walk pressed is still pressed.
#[test]
#[ignore = "needs a GPU"]
fn a_frame_without_a_view_keeps_the_press_and_the_trail() {
    use sapphire_assets::material::{MaterialFamily, MaterialFlags};
    let mut harness =
        Harness::new(RenderSettings { msaa: Msaa::Off, temporal: false, ..RenderSettings::default() });
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    // The trail's refill is built with the foliage that reads it, the press's with the cover.
    let foliage = sapphire_assets::PipelineKey {
        family: MaterialFamily::Foliage,
        flags: MaterialFlags::empty(),
        format: PositionFormat::Float32,
        reflection: false,
    };
    harness.renderer.prewarm(&sapphire_render::PipelineInventory {
        meshes: [foliage].into_iter().collect(),
        foliage_field: true,
        grass_trail: true,
        cover_surfaces: true,
        ..sapphire_render::PipelineInventory::default()
    });
    let ground = EnvironmentMaterial { base_color: [0.6, 0.6, 0.6, 1.0], ..EnvironmentMaterial::default() };
    let ground = harness.material(&ground, &[]);
    let floor = harness.mesh(&mesh(vec![square(Vec3::ZERO, Vec3::Y, Vec3::X, 3.0)], None), &[ground]);
    harness.add(floor, Mat4::IDENTITY);
    let mut time = 10.0;
    let mut tick = |harness: &mut Harness| {
        time += 1.0 / 30.0;
        harness.time_seconds = time;
    };
    for step in 0..8 {
        tick(&mut harness);
        let place = Vec3::new(-1.2 + 0.2 * step as f32, 0.0, 0.3);
        harness.bodies = vec![CharacterBody::capsule(place, place + Vec3::Y * 1.4, 0.3)];
        harness.render();
    }
    let (_, walked) = harness.renderer.snow_press_texels().expect("a press");
    assert!(walked.iter().any(|&texel| texel.units > 0), "the walk pressed the snow");
    harness.bodies.clear();
    for skipped in 1..=2 {
        for _ in 0..skipped {
            tick(&mut harness);
            harness.packets.begin().time_seconds = harness.time_seconds;
            harness.renderer.prepare(&harness.gpu, harness.packets.current());
            harness.renderer.finish_skipped_frame(&harness.gpu);
        }
        tick(&mut harness);
        harness.render();
        let trail = harness.renderer.stats().grass_trail;
        assert_eq!(trail.refills, 1, "{trail:?}");
        assert_eq!((trail.started, trail.texels_brought_in), (0, 0), "the trail goes on: {trail:?}");
        let press = trail.press;
        assert_eq!((press.started, press.texels_brought_in), (0, 0), "the press goes on: {press:?}");
        let (_, press) = harness.renderer.snow_press_texels().expect("a press");
        assert!(press == walked, "after {skipped} frames without a view, the trenches as the walk left them");
    }
}

/// M6 V8a: a zone's change starts the press over: the walk's frames after the reset press only what they press,
/// every texel before it back at rest on the first, the GPU's press still within a unit of the twin's.
#[test]
#[ignore = "needs a GPU"]
fn a_zones_change_starts_the_press_over() {
    let settings = RenderSettings { msaa: Msaa::Off, temporal: false, ..RenderSettings::default() };
    let walk: Vec<(u32, Option<Vec3>)> =
        (0..8).map(|i| (i, Some(Vec3::new(-1.2 + 0.2 * i as f32, 0.0, 0.3)))).collect();
    let (whole, _, _, _) = press_walk(settings, true, &walk, None, None, None);
    let (_, whole) = whole.expect("a press");
    let (press, twin, _, stats) = press_walk(settings, true, &walk, None, Some(6), None);
    let (_, press) = press.expect("a press");
    let made = stats.grass_trail.press;
    assert_eq!((made.started, made.texels_brought_in), (0, 0), "the frame after the reset's: {made:?}");
    let off = press.iter().zip(&twin).filter(parted).count();
    assert_eq!(off, 0, "texels more than a unit from the twin");
    let pressed = |texels: &[PressTexel]| texels.iter().filter(|texel| texel.units > 0).count();
    // Two frames' footprints against the whole lane.
    assert!(pressed(&press) * 2 < pressed(&whole), "{} of the lane's {}", pressed(&press), pressed(&whole));
    // The reset's own frame started the press over.
    let (_, _, _, stats) = press_walk(settings, true, &walk[..7], None, Some(6), None);
    let made = stats.grass_trail.press;
    assert_eq!((made.started, made.texels_brought_in), (1, 512 * 512), "{made:?}");
}

/// M6 V8a: falling snow fills the press back as its twin does. After a walk, a second of a 0.5 snow layer with no
/// body in it (30 frames at 30 a second) leaves every texel within a unit of the twin's, the deepest of the lane
/// shallower by a second's fill at half the heaviest snow: 65535 / 12 s × 0.5, about 2731 units.
#[test]
#[ignore = "needs a GPU"]
fn falling_snow_fills_the_press_back_as_its_twin_does() {
    let settings = RenderSettings { msaa: Msaa::Off, temporal: false, ..RenderSettings::default() };
    let mut walk: Vec<(u32, Option<Vec3>)> =
        (0..8).map(|i| (i, Some(Vec3::new(-1.2 + 0.2 * i as f32, 0.0, 0.3)))).collect();
    let (walked, _, _, _) = press_walk(settings, true, &walk, None, None, None);
    let (_, walked) = walked.expect("a press");
    walk.extend((8..38).map(|i| (i, None)));
    let (press, twin, _, stats) = press_walk(settings, true, &walk, None, None, Some((8, 0.5)));
    let (_, press) = press.expect("a press");
    let off = press.iter().zip(&twin).filter(parted).count();
    assert_eq!(off, 0, "texels more than a unit from the twin");
    let made = stats.grass_trail.press;
    assert_eq!((made.bodies, made.refills), (0, 1), "snow falling refills with no body: {made:?}");
    let deepest =
        |texels: &[PressTexel]| i32::from(texels.iter().map(|texel| texel.units).max().expect("texels"));
    let filled = deepest(&walked) - deepest(&press);
    assert!((filled - 2731).abs() <= 8, "the lane filled {filled} units in a second");
}

/// M6 V8d: the press refilled over its rectangle is the press refilled over the whole square, bit for bit, after every
/// frame of a walk: two bodies, one of them crossing the square's wrap (cell 0 is texel 0, at x = 0 and z = 0) with
/// the eye following it, the eye jumping half a square and then more than one, snow falling, stopping and falling
/// again, frames lost (one alone and two after a jump) and a zone's change; the bodies gone twice, in the snow (the
/// held trenches refilled alone) and across the second jump (the rectangle empty while the square moves); and the
/// rectangle refills a small part of the square.
#[test]
#[ignore = "needs a GPU"]
fn the_press_refilled_over_its_rectangle_is_the_whole_squares_bit_for_bit() {
    use sapphire_render::{PressRefill, SnowPressSettings};
    let exact = RenderSettings { msaa: Msaa::Off, temporal: false, ..RenderSettings::default() };
    let made = |refill| {
        let snow_press = SnowPressSettings { refill, ..exact.snow_press };
        let mut harness = Harness::new(RenderSettings { snow_press, ..exact });
        let inventory = sapphire_render::PipelineInventory {
            cover_surfaces: true,
            ..sapphire_render::PipelineInventory::default()
        };
        harness.renderer.prewarm(&inventory);
        harness
    };
    let mut harnesses = [made(PressRefill::Whole), made(PressRefill::Rect)];
    let (mut texels, mut compared, mut alone, mut empty) = ([0u64; 2], 0, 0, 0);
    let mut jump = Vec3::ZERO;
    for step in 0..100u32 {
        jump += match step {
            30 => Vec3::new(14.0, 0.0, 5.0),
            60 => Vec3::new(-35.0, 0.0, 41.0),
            _ => Vec3::ZERO,
        };
        let t = step as f32 / 30.0;
        let walker = Vec3::new(3.0 * t - 2.0, 0.0, 1.5 * (1.7 * t).sin()) + jump;
        let wanderer = Vec3::new(t.cos(), 0.0, 2.0 * t - 3.0) + jump;
        let eye = walker + Vec3::new(0.0, 1.6, 3.2);
        let density = match step {
            0..20 => 0.0,
            20..50 => 1.0,
            50..70 => 0.0,
            _ => 0.6,
        };
        let lost = [12, 31, 32, 61].contains(&step);
        let gone = (36..45).contains(&step) || (58..66).contains(&step);
        let mut made = [0; 2];
        for (index, harness) in harnesses.iter_mut().enumerate() {
            if step == 45 {
                harness.renderer.reset_interaction_buffer(true);
            }
            harness.time_seconds = 10.0 + f64::from(step) / 30.0;
            harness.camera = CameraData::look_at(eye, walker + Vec3::Y * 0.4, Vec3::Y, 0.9, 1.0, 0.05);
            harness.bodies = if gone {
                Vec::new()
            } else {
                [(walker, 0.3), (wanderer, 0.45)]
                    .map(|(at, radius)| CharacterBody::capsule(at, at + Vec3::Y * 1.4, radius))
                    .to_vec()
            };
            harness.precipitation.layers[0] = (density > 0.0).then_some(sapphire_look::Precipitation {
                kind: sapphire_look::PrecipitationKind::Snow,
                density,
                size: 1.0,
                speed: 1.0,
            });
            if lost {
                harness.lose();
                continue;
            }
            harness.render();
            made[index] = harness.renderer.stats().grass_trail.press.texels;
            texels[index] += u64::from(made[index]);
        }
        if lost {
            continue;
        }
        let [whole, rect] = harnesses.each_ref().map(|harness| harness.renderer.snow_press_texels());
        let ((_, whole), (_, rect)) = (whole.expect("a press"), rect.expect("a press"));
        let apart = whole.iter().zip(&rect).filter(|(whole, rect)| whole != rect).count();
        assert_eq!(apart, 0, "frame {step}: texels apart from the whole square's refill");
        assert!(gone || whole.iter().any(|texel| texel.units > 0), "frame {step} holds a press");
        assert!(made[0] == 0 || made[0] == 512 * 512, "frame {step}: the whole square or none");
        alone += u32::from(gone && made[1] > 0);
        empty += u32::from(made[0] > 0 && made[1] == 0);
        compared += 1;
    }
    assert_eq!(compared, 96);
    eprintln!(
        "refilled {} texels over the rectangles against {} whole; {alone} frames refilling held trenches alone, \
         {empty} empty while the whole square refilled",
        texels[1], texels[0]
    );
    assert_eq!(
        texels[0],
        96 * 512 * 512,
        "the whole square every frame: the eye moves a cell or more each one"
    );
    assert!(texels[1] * 4 < texels[0], "{} texels against {}", texels[1], texels[0]);
    assert!(alone >= 6 && empty >= 3, "{alone} refilling held trenches alone, {empty} empty");
}

/// M6 V8a: a renderer that starts on Mobile-Low (no press) under a load that may lay a cover builds the press at a
/// rise to Desktop-High, and its first frame there makes it: 512 texels, its bytes, its pipeline, no first use.
#[test]
#[ignore = "needs a GPU"]
fn a_rise_from_mobile_low_makes_the_press() {
    let low = TierTable::shipped().get(sapphire_render::quality::TierId::MobileLow).render_settings();
    let high = TierTable::shipped().get(sapphire_render::quality::TierId::DesktopHigh).render_settings();
    let mut harness = Harness::new(low);
    let inventory = sapphire_render::PipelineInventory {
        cover_surfaces: true,
        ..sapphire_render::PipelineInventory::default()
    };
    harness.renderer.prewarm(&inventory);
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
    let place = Vec3::new(0.0, 0.0, 0.3);
    harness.bodies = vec![CharacterBody::capsule(place, place + Vec3::Y * 1.4, 0.3)];
    harness.render();
    assert_eq!(
        pressed(harness.renderer.stats().grass_trail.press),
        sapphire_render::SnowPressStats::default()
    );
    let mut build = harness.renderer.build_tier(&harness.gpu, high).expect("builds");
    for _ in 0..600 {
        if build.is_ready() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    harness.renderer.take_tier(build, None).expect("taken");
    let builds = harness.renderer.stats().pipelines.first_use_builds;
    harness.time_seconds += 1.0 / 30.0;
    harness.render();
    let stats = harness.renderer.stats();
    assert!(harness.renderer.snow_press_texels().is_some());
    let made = stats.grass_trail.press;
    assert_eq!((made.bytes, made.pipelines, made.refills), (PRESS_BYTES, 1, 1), "{made:?}");
    assert_eq!(stats.pipelines.first_use_builds, builds, "the new tier's first frame builds nothing");
}

/// What a press's counters say of the press alone, without the cover patches' lattice window that shares its buffer
/// where a load may lay a cover and the tier reads it (M6 V5e: Mobile-High since line 78, and a press turned off's
/// too).
fn pressed(stats: sapphire_render::SnowPressStats) -> sapphire_render::SnowPressStats {
    sapphire_render::SnowPressStats { lattice_cells: 0, lattice_bytes: 0, ..stats }
}

/// M6 V8a: a load that lays no cover makes no press and builds nothing for it; one that does with the press off,
/// or on Mobile-Low (no press), neither, and Mobile-Low draws exactly as without the declaration.
#[test]
#[ignore = "needs a GPU"]
fn a_load_without_snow_and_mobile_low_make_no_press() {
    let walk: Vec<(u32, Option<Vec3>)> =
        (0..4).map(|i| (i, Some(Vec3::new(0.2 * i as f32, 0.0, 0.3)))).collect();
    let none = sapphire_render::SnowPressStats::default();
    let exact = RenderSettings { msaa: Msaa::Off, temporal: false, ..RenderSettings::default() };
    let (press, _, _, stats) = press_walk(exact, false, &walk, None, None, None);
    assert!(press.is_none());
    assert_eq!(stats.grass_trail.press, none);
    let off = RenderSettings { snow_press: sapphire_render::SnowPressSettings::OFF, ..exact };
    let (press, _, _, stats) = press_walk(off, true, &walk, None, None, None);
    assert!(press.is_none());
    assert_eq!(pressed(stats.grass_trail.press), none);
    let low = TierTable::shipped().get(sapphire_render::quality::TierId::MobileLow).render_settings();
    assert_eq!(low.snow_press.texels, 0);
    let (press, _, declared, stats) = press_walk(low, true, &walk, None, None, None);
    assert!(press.is_none());
    assert_eq!(pressed(stats.grass_trail.press), none);
    let (_, _, undeclared, _) = press_walk(low, false, &walk, None, None, None);
    assert_eq!(declared.pixels, undeclared.pixels, "Mobile-Low draws as before, to the byte");
}

/// The weather on foliage (M6 G4): two cards of a plain grey, one lying flat (its volume normal up, a crown's top)
/// and one standing toward the eye, seen from above and in front under a key from the same side, as an entity or
/// as a field plant of its kind, in each of `weathers`. Each frame, and each card's middle pixel, the flat one's
/// first.
fn weathered_cards(settings: RenderSettings, field: bool, weathers: &[Weather]) -> Vec<(Frame, [Vec3; 2])> {
    let mut harness = Harness::new(RenderSettings { msaa: Msaa::Off, temporal: false, ..settings });
    harness.camera = CameraData::look_at(Vec3::new(0.0, 2.0, 2.4), Vec3::ZERO, Vec3::Y, 0.9, 1.0, 0.05);
    harness.sun.direction = -Vec3::new(0.0, 1.0, 1.0).normalize();
    let map = card_map(&harness.gpu, |_, _| 1.0);
    let grey = harness.material(&flat(0.5, 0.5, STILL), &[(CARD, &map)]);
    let lying = square(Vec3::new(-0.125, 0.0, 0.0), Vec3::Y, Vec3::X, 0.1);
    let standing = square(Vec3::new(0.125, 0.1, 0.0), Vec3::Z, Vec3::X, 0.1);
    let data =
        stored(FoliageVertex { sway: 0.0, bend: 0.0, flutter: 0.0, phase: 0.0, gradient: 1.0, hang: 0.0 });
    let plant = harness.mesh(&mesh(vec![lying, standing], Some(data)), &[grey, grey]);
    if field {
        let kind = FieldKind {
            mesh: plant,
            casts_shadows: false,
            ring_grass: false,
            impostor: None,
            vine: false,
            palettes: 0,
        };
        harness.renderer.set_field_kinds(&[kind]).expect("kinds");
        // Scale 2 about its root (scale byte 255), as the entity's.
        let plants = [FieldInstance::new(Vec3::ZERO, 0, 255, 0, 0)];
        let chunk = FieldChunk {
            kind: 0,
            roots_min: Vec3::ZERO,
            roots_max: Vec3::ZERO,
            instances: &plants,
            far: false,
        };
        harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
    } else {
        harness.add(plant, Mat4::from_scale(Vec3::splat(2.0)));
    }
    weathers
        .iter()
        .map(|&weather| {
            harness.weather = weather;
            harness.render();
            let frame = harness.render();
            let middle = |point: Vec3| {
                let (x, y) = frame.pixel_of(point);
                frame.linear(x, y)
            };
            let cards = [middle(Vec3::new(-0.25, 0.0, 0.0)), middle(Vec3::new(0.25, 0.2, 0.0))];
            (frame, cards)
        })
        .collect()
}

#[test]
#[ignore = "needs a GPU"]
fn snow_caps_what_faces_up_wet_darkens_and_a_bare_frame_draws_as_before() {
    let snow = Weather { snow: 1.0, ..Weather::DRY };
    let wet = Weather { wetness: 1.0, ..Weather::DRY };
    for field in [false, true] {
        let frames =
            weathered_cards(RenderSettings::default(), field, &[Weather::DRY, snow, wet, Weather::DRY]);
        let [top, side] = frames[0].1;
        let [snow_top, snow_side] = frames[1].1;
        assert!(
            top.min_element() > 0.05 && side.min_element() > 0.05,
            "field {field}: both lit, {top} {side}"
        );
        // Snow lies on the card that faces up, white and a little cool, and not on the one that stands.
        assert!(
            snow_top.min_element() > 1.5 * top.max_element(),
            "field {field}: snow {snow_top} over {top}"
        );
        assert!(snow_top.z >= snow_top.x, "field {field}: a cool white, {snow_top}");
        assert_eq!(snow_side, side, "field {field}: no snow on what stands");
        // Wet darkens both: every face the sky reaches.
        for (wet, dry) in frames[2].1.into_iter().zip([top, side]) {
            assert!(wet.max_element() < 0.85 * dry.min_element(), "field {field}: wet {wet} under {dry}");
        }
        assert!(
            frames[3].0.pixels == frames[0].0.pixels,
            "field {field}: a bare frame after the weather draws as before"
        );
    }
    // A field plant takes the weather as an entity of its mesh does.
    let entities = weathered_cards(RenderSettings::default(), false, &[snow, wet]);
    let field = weathered_cards(RenderSettings::default(), true, &[snow, wet]);
    for ((entity, _), (plant, _)) in entities.iter().zip(&field) {
        let differing =
            (0..SIDE * SIDE).filter(|&i| entity.pixels[i as usize] != plant.pixels[i as usize]).count();
        assert_eq!(differing, 0, "a field plant's weather is an entity's");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn mobile_low_takes_snow_and_no_wet_and_off_takes_neither() {
    let snow = Weather { snow: 1.0, ..Weather::DRY };
    let wet = Weather { wetness: 1.0, ..Weather::DRY };
    let shipped =
        TierTable::shipped().get(sapphire_render::quality::TierId::MobileLow).render_settings().foliage;
    assert_eq!(shipped.weather, FoliageWeather::Snow, "Mobile-Low's weather on foliage is snow alone");
    let low = RenderSettings {
        foliage: FoliageSettings { weather: FoliageWeather::Snow, ..FoliageSettings::default() },
        ..RenderSettings::default()
    };
    let off = RenderSettings {
        foliage: FoliageSettings { weather: FoliageWeather::Off, ..FoliageSettings::default() },
        ..RenderSettings::default()
    };
    for field in [false, true] {
        let frames = weathered_cards(low, field, &[Weather::DRY, wet, snow]);
        assert!(frames[1].0.pixels == frames[0].0.pixels, "field {field}: no wet on Mobile-Low's foliage");
        assert!(frames[2].1[0].min_element() > 1.5 * frames[0].1[0].max_element(), "field {field}: its snow");
        let frames = weathered_cards(off, field, &[Weather::DRY, wet, snow]);
        assert_eq!(frames[1].1, frames[0].1, "field {field}: off, no wet on foliage");
        assert_eq!(frames[2].1, frames[0].1, "field {field}: off, no snow on foliage");
    }
}

/// With the tier's cover off (`CoverSurfaceSettings::cover`, `--cover off`), foliage takes no snow, as the
/// environment and terrain take none: a frame both wet and snowy draws its foliage as the same wetness alone does,
/// and a snowy dry one as a bare frame (M6 G4).
#[test]
#[ignore = "needs a GPU"]
fn with_the_cover_off_foliage_takes_no_snow_even_in_a_wet_frame() {
    let snow = Weather { snow: 1.0, ..Weather::DRY };
    let damp = Weather { wetness: 0.1, ..Weather::DRY };
    let wet_and_snowy = Weather { wetness: 0.1, snow: 1.0, ..Weather::DRY };
    let uncovered = RenderSettings {
        cover_surfaces: CoverSurfaceSettings { cover: false, ..CoverSurfaceSettings::default() },
        ..RenderSettings::default()
    };
    for field in [false, true] {
        let frames = weathered_cards(uncovered, field, &[Weather::DRY, snow, damp, wet_and_snowy]);
        assert!(frames[1].0.pixels == frames[0].0.pixels, "field {field}: no snow without the cover");
        assert!(
            frames[2].1[0].max_element() < frames[0].1[0].min_element(),
            "field {field}: the damp darkens"
        );
        assert!(
            frames[3].0.pixels == frames[2].0.pixels,
            "field {field}: wet and snowy draws as the wet alone"
        );
    }
}

/// A load that may go wet or take a cover on a renderer with no foliage field (a zone without one, or before its
/// kinds) builds no field pipelines: no field pieces and no impostor or its weathered twin; and on one whose field
/// holds kinds without an atlas, only their weathered surfaces (M6 G4's review). A covering load still builds deep
/// snow's press (M6 V8a) where the device renders its format: it serves the cover, not the field, so it is counted
/// apart from the field's pipelines, in the press's own.
#[test]
#[ignore = "needs a GPU"]
fn a_weathered_load_with_no_field_builds_no_field_pipelines() {
    use sapphire_render::PipelineInventory;
    let dry = PipelineInventory::default();
    let wet = PipelineInventory { wet_surfaces: true, ..PipelineInventory::default() };
    let covered = PipelineInventory { cover_surfaces: true, ..PipelineInventory::default() };
    for (name, inventory) in [("dry", &dry), ("wet", &wet), ("covered", &covered)] {
        let mut harness =
            Harness::new(RenderSettings { msaa: Msaa::Off, temporal: false, ..RenderSettings::default() });
        harness.renderer.prewarm(inventory);
        let stats = harness.renderer.stats();
        let built = (stats.foliage_field.pipelines, stats.foliage_weather.pipelines);
        assert_eq!(built, (0, 0), "{name}: nothing of the field's");
        let press = u32::from(inventory.cover_surfaces);
        assert_eq!(stats.grass_trail.press.pipelines, press, "{name}: a cover's press");
    }
    // A field that holds grass alone (no kind with an atlas), then a later wet load that declares no field: the
    // warm-up's field step builds the grass's weathered surfaces off the frame, the take-in takes them and builds
    // nothing, and no impostor or its weathered twin is built, which nothing would draw (`FieldWarm::impostors`;
    // `holds` alone is a cheap guard, and the rows above can't tell it from this).
    let mut harness =
        Harness::new(RenderSettings { msaa: Msaa::Off, temporal: false, ..RenderSettings::default() });
    let map = card_map(&harness.gpu, |_, _| 1.0);
    let grey = harness.material(&flat(0.5, 0.5, STILL), &[(CARD, &map)]);
    let blade = square(Vec3::ZERO, Vec3::Y, Vec3::X, 0.1);
    let data =
        stored(FoliageVertex { sway: 0.0, bend: 0.0, flutter: 0.0, phase: 0.0, gradient: 1.0, hang: 0.0 });
    let grass = harness.mesh(&mesh(vec![blade], Some(data)), &[grey]);
    let kind = FieldKind {
        mesh: grass,
        casts_shadows: false,
        ring_grass: false,
        impostor: None,
        vine: false,
        palettes: 0,
    };
    harness.renderer.set_field_kinds(&[kind]).expect("kinds");
    // Grass that casts nothing, with no scene prepass read: its bare pieces are its surfaces, opaque and
    // alpha-tested, and each takes one weathered twin.
    let bare = harness.renderer.stats().foliage_field.pipelines;
    assert!(bare > 0, "the grass's bare pieces are built with its kinds");
    let before = harness.renderer.stats().pipelines;
    harness.renderer.prewarm(&wet);
    let stats = harness.renderer.stats();
    let (built, off_frame) = (
        stats.pipelines.prewarmed - before.prewarmed,
        stats.pipelines.warmed_off_frame - before.warmed_off_frame,
    );
    assert!(built > 0 && built == off_frame, "the warm-up built all {built} off the frame, the take-in none");
    assert_eq!(
        stats.foliage_field.pipelines - bare,
        bare,
        "the field's new pipelines are its surfaces' weathered twins: no impostor, bare or weathered, without an atlas"
    );
}

/// Foliage's weathered pipelines kept from a load that declared weather, and then a load that declares grass's
/// interaction buffer (M6 W15b): the weathered ones read it too, so foliage bends in the snow as it would had one
/// load declared both, which builds no more than its bare and weathered pipelines once each.
#[test]
#[ignore = "needs a GPU"]
fn grass_declared_after_weather_bends_the_weathered_foliage_too() {
    use sapphire_assets::material::MaterialFlags;
    use sapphire_render::PipelineInventory;
    // The plant's opaque bark and alpha-tested leaves.
    let leaves = sapphire_assets::PipelineKey { flags: MaterialFlags::ALPHA_TEST, ..foliage_key() };
    let meshes = PipelineInventory {
        meshes: [foliage_key(), leaves].into_iter().collect(),
        ..PipelineInventory::default()
    };
    let weather = PipelineInventory { cover_surfaces: true, ..meshes.clone() };
    // The buffer's own refill is built with the field.
    let grass = PipelineInventory { grass_trail: true, foliage_field: true, ..meshes };
    let both = PipelineInventory { cover_surfaces: true, ..grass.clone() };
    // Two plants as entities and a body walking by one, the frame dry or under snow.
    let scene = |trail: GrassTrailSettings, loads: &[&PipelineInventory], snow: f32| {
        let mut harness = Harness::new(RenderSettings {
            msaa: Msaa::Off,
            temporal: false,
            grass_trail: trail,
            ..RenderSettings::default()
        });
        harness.camera =
            CameraData::look_at(Vec3::new(0.0, 1.6, 3.2), Vec3::new(0.0, 0.4, 0.0), Vec3::Y, 0.9, 1.0, 0.05);
        for inventory in loads {
            harness.renderer.prewarm(inventory);
        }
        let built = harness.renderer.stats().pipelines;
        let plant = plant(&mut harness);
        for root in [Vec3::new(-0.6, 0.0, 0.0), Vec3::new(0.5, 0.0, -0.4)] {
            harness.add(
                plant,
                Mat4::from_scale_rotation_translation(Vec3::splat(2.0), glam::Quat::IDENTITY, root),
            );
        }
        let mut last = harness.render();
        harness.weather = Weather { snow, ..Weather::DRY };
        for step in 1..=3 {
            let place = Vec3::new(-0.9 + 0.05 * step as f32, 0.0, 0.0);
            harness.time_seconds = f64::from(step) / 30.0;
            harness.bodies = vec![CharacterBody::capsule(place, place + Vec3::Y * 1.4, 0.3)];
            last = harness.render();
        }
        let stats = harness.renderer.stats();
        assert_eq!(stats.pipelines.first_use_builds, built.first_use_builds, "every piece was declared");
        (last.pixels, built.prewarmed)
    };
    let reads = GrassTrailSettings::default();
    for snow in [0.0, 1.0] {
        let (apart, _) = scene(reads, &[&weather, &grass], snow);
        let (together, built) = scene(reads, &[&both], snow);
        let (still, without) = scene(GrassTrailSettings::OFF, &[&both], snow);
        assert!(together != still, "snow {snow}: the plants bend");
        let differ = apart.iter().zip(&together).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "snow {snow}: as a load declaring both draws them");
        assert_eq!(built, without + 1, "a load declaring both builds each once, and the refill");
    }
}

/// A load whose frames may go wet or take a cover (`PipelineInventory::wet_surfaces`, `cover_surfaces`) builds
/// foliage's weathered pipelines beside the bare ones, the field's and the entities' alike, so the weather coming in
/// builds nothing, a later inventory's too (a scene's tool weather, after its zone's); an undeclared one builds them
/// as first uses; a tier with the cover off builds each wet twin once and draws through it (M6 W28-fix); and a tier
/// without weather on foliage builds none.
#[test]
#[ignore = "needs a GPU"]
fn declared_weather_builds_foliage_s_weathered_pipelines_ahead_and_none_where_off() {
    use sapphire_assets::PipelineKey;
    use sapphire_assets::material::{MaterialFamily, MaterialFlags};
    use sapphire_render::PipelineInventory;
    let snow = Weather { snow: 1.0, ..Weather::DRY };
    let key = PipelineKey {
        family: MaterialFamily::Foliage,
        flags: MaterialFlags::empty(),
        format: PositionFormat::Float32,
        reflection: false,
    };
    let declared = PipelineInventory {
        meshes: [key].into_iter().collect(),
        foliage_field: true,
        wet_surfaces: true,
        cover_surfaces: true,
        ..PipelineInventory::default()
    };
    let dry = PipelineInventory { wet_surfaces: false, cover_surfaces: false, ..declared.clone() };
    // A plant as an entity, then a zone's load: its inventory warmed, then its field's kinds set and a cell placed.
    let scene = |settings: RenderSettings, inventory: &PipelineInventory| {
        let mut harness = Harness::new(RenderSettings { msaa: Msaa::Off, temporal: false, ..settings });
        harness.camera = CameraData::look_at(Vec3::new(0.0, 2.0, 2.4), Vec3::ZERO, Vec3::Y, 0.9, 1.0, 0.05);
        let plant = plant(&mut harness);
        harness.add(plant, Mat4::from_translation(Vec3::new(-0.4, 0.0, 0.0)));
        harness.render();
        harness.renderer.prewarm(inventory);
        let kind = FieldKind {
            mesh: plant,
            casts_shadows: false,
            ring_grass: false,
            impostor: None,
            vine: false,
            palettes: 0,
        };
        harness.renderer.set_field_kinds(&[kind]).expect("kinds");
        let at = Vec3::new(0.4, 0.0, 0.0);
        let plants = [FieldInstance::new(at, 0, 0, 0, 0)];
        let chunk = FieldChunk { kind: 0, roots_min: at, roots_max: at, instances: &plants, far: false };
        harness.renderer.place_field_cell([0, 0], &[chunk]).expect("a cell");
        harness.render();
        harness
    };
    let mut harness = scene(RenderSettings::default(), &declared);
    let built = harness.renderer.stats().foliage_weather.pipelines;
    // The entity's two surfaces (bark opaque, leaves alpha-tested), the field's two and the impostor's, which the
    // inventory's field builds for any zone with scatter (M6 W16's decision).
    assert_eq!(built, 5, "the weathered twins, built ahead");
    let builds = harness.renderer.stats().pipelines.first_use_builds;
    harness.weather = snow;
    harness.render();
    let stats = harness.renderer.stats();
    assert_eq!(stats.pipelines.first_use_builds, builds, "the snow coming in builds nothing");
    assert_eq!((stats.foliage_weather.weathered, stats.foliage_weather.pipelines), (1, built));

    // A scene's own inventory after its zone's (a tool's snow): the field whose kinds are set takes it too.
    let mut later = scene(RenderSettings::default(), &dry);
    later.renderer.prewarm(&PipelineInventory { cover_surfaces: true, ..PipelineInventory::default() });
    assert_eq!(later.renderer.stats().foliage_weather.pipelines, built, "built with the later declaration");
    let builds = later.renderer.stats().pipelines.first_use_builds;
    later.weather = snow;
    later.render();
    assert_eq!(later.renderer.stats().pipelines.first_use_builds, builds, "the later snow builds nothing");

    let mut undeclared = scene(RenderSettings::default(), &dry);
    assert_eq!(undeclared.renderer.stats().foliage_weather.pipelines, 0, "none where no weather is declared");
    let builds = undeclared.renderer.stats().pipelines.first_use_builds;
    undeclared.weather = snow;
    undeclared.render();
    let stats = undeclared.renderer.stats();
    assert!(stats.pipelines.first_use_builds > builds, "undeclared, the weathered pipelines are first uses");
    // All but the impostor's: no kind has an atlas, so the frame builds none.
    assert_eq!((stats.foliage_weather.weathered, stats.foliage_weather.pipelines), (1, built - 1));

    // With the tier's cover off (`--cover off`): each weathered twin is built once, with the wet's constant alone,
    // never the bare pipeline again, and a wet frame draws its foliage through them as an undeclared load's first use
    // does (M6 W28-fix: the entity's twins were the bare pipelines, so a wet frame drew it dry).
    let uncovered = RenderSettings {
        cover_surfaces: CoverSurfaceSettings { cover: false, ..CoverSurfaceSettings::default() },
        ..RenderSettings::default()
    };
    let wet_and_snowy = Weather { wetness: 0.1, snow: 1.0, ..Weather::DRY };
    let mut harness = scene(uncovered, &declared);
    let pipelines = harness.renderer.built_pipelines();
    assert_eq!(sapphire_render::built_twice(&pipelines), Vec::<&sapphire_render::BuiltPipeline>::new());
    let entity_s = |pipeline: &str| {
        pipeline.starts_with("foliage ")
            && !pipeline.starts_with("foliage field")
            && !pipeline.starts_with("foliage impostor")
    };
    let wet_twins = pipelines.iter().filter(|built| entity_s(&built.pipeline));
    let wet_twins = wet_twins.filter(|built| built.pipeline.contains(" FOLIAGE_WEATHER=2 "));
    assert_eq!(wet_twins.count(), 2, "the entity's two wet twins: {pipelines:#?}");
    let weathered = pipelines.iter().filter(|built| built.pipeline.contains(" FOLIAGE_WEATHER="));
    assert!(weathered.clone().all(|built| built.pipeline.contains(" FOLIAGE_WEATHER=2 ")), "no snow");
    assert_eq!(weathered.count() as u32, built, "the field's and the impostor's too: {pipelines:#?}");
    assert_eq!(harness.renderer.stats().foliage_weather.pipelines, built, "the weathered twins, built ahead");
    let builds = harness.renderer.stats().pipelines.first_use_builds;
    harness.weather = wet_and_snowy;
    harness.render();
    let declared_wet = harness.render();
    let stats = harness.renderer.stats();
    assert_eq!(stats.pipelines.first_use_builds, builds, "the wet coming in builds nothing");
    assert_eq!((stats.foliage_weather.weathered, stats.foliage_weather.pipelines), (1, built));
    let mut undeclared = scene(uncovered, &dry);
    undeclared.weather = wet_and_snowy;
    undeclared.render();
    let first_use = undeclared.render();
    assert!(declared_wet.pixels == first_use.pixels, "the declared twins draw the wet as a first use does");
    let mut bare = scene(uncovered, &dry);
    bare.weather = Weather::DRY;
    bare.render();
    assert!(bare.render().pixels != first_use.pixels, "and the wet darkens the plants");

    let off = RenderSettings {
        foliage: FoliageSettings { weather: FoliageWeather::Off, ..FoliageSettings::default() },
        ..RenderSettings::default()
    };
    let mut harness = scene(off, &declared);
    harness.weather = snow;
    harness.render();
    let stats = harness.renderer.stats();
    assert_eq!((stats.foliage_weather.weathered, stats.foliage_weather.pipelines), (0, 0), "off builds none");
}

#[test]
#[ignore = "needs a GPU"]
fn mobile_low_impostors_keep_the_mesh_probe_lighting() {
    use sapphire_assets::probes::ProbeGrid;
    use sapphire_render::quality::TierId;
    let mut grid = crate::ambient::grid(&[12.0], 0.0, |_, _| Vec3::new(0.8, 0.0, 0.0), crate::ambient::open);
    grid.spacing = 4.0;
    grid.origin = [-8.0, -8.0, -208.0];
    let bytes = grid.to_cooked().unwrap();
    for atlas in [false, true] {
        let red = |lit| {
            let mut harness = Harness::new(TierTable::shipped().get(TierId::MobileLow).render_settings());
            harness.sun.intensity = 0.0;
            harness.probe_keys = sapphire_render::ProbeKeys::single(0);
            if lit {
                harness.renderer.set_probe_grid(Some(ProbeGrid::read(&bytes).unwrap())).unwrap();
            }
            let (frame, stats) = draw_far_tree(harness, atlas, None);
            assert_eq!(stats.impostor_draws, u32::from(atlas));
            (0..SIDE * SIDE).map(|i| frame.linear(i % SIDE, i / SIDE).x).fold(0.0, f32::max)
        };
        assert!(red(true) > red(false) + 0.01);
    }
}
