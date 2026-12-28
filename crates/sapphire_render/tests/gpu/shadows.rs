//! Shadow tests that need a GPU (M1 R4): the cascades' stability and bias, who casts into what
//! and who receives what, faces and eyes taking the environment's shadow whole, the characters' own
//! maps and capsules, the environment shader's tinted shadows, stability under temporal AA, and the
//! cascades of frames lost before their passes run (M1 review RA-001). Run with
//! `cargo test -p sapphire_render --test gpu shadows:: -- --ignored`.
//!
//! Scenes use no ambient light, a black sky and no rim or outline, so every surface pixel is its
//! material's lit tone (albedo × the key light) or its shade tone (albedo × [`SHADE`]), and a
//! pixel's red channel tells which. Most surfaces are the anime character family's, whose flat
//! tones read plainly; the environment family's (M1 W4) are tested on their own.
//!
//! Set `SAPPHIRE_SHADOW_DUMP=<dir>` to write the frames the tests read there as PNGs.

use std::f32::consts::{PI, TAU};

use glam::{Affine3A, Mat4, Quat, Vec3};
use half::f16;
use sapphire_assets::AssetId;
use sapphire_assets::material::{
    AlphaMode, AnimeCharacterMaterial, CharacterRegion, CharacterSurface, DistanceStylization,
    EnvironmentMaterial, EyeShading, FaceShading, LightSplit, Material, MaterialDocument, Outline, Rim,
    Terminator,
};
use sapphire_assets::mesh::{
    Influences, MaterialSlot, Mesh, PositionFormat, Skin, SkinBind, Submesh, VERTEX_COLOR_NEUTRAL, Vertex,
    VertexFlags, VertexInfluence,
};
use sapphire_assets::texture::{Swizzle, Texture, TextureDesc, TextureFormat};
use sapphire_render::graph::{FrameGraph, GraphExecutor};
use sapphire_render::texture::GpuTexture;
use sapphire_render::{
    BloomParams, CameraData, CharacterBody, CharacterFace, CharacterGi, CharacterInstance, CharacterLighting,
    CharacterSwitches, ColorGrade, DirectionalLight, FramePacketRing, HullShadow, InstanceId, LightLatch,
    MaterialDrive, MaterialHandle, MeshHandle, MeshInstance, Msaa, PostParams, RenderError, RenderSettings,
    RenderStats, Renderer, ShaderError, ShaderFile, ShaderSources, ShaderUpdate, ShadowFilter,
    ShadowSettings, SkyGradient, ToneCurve, ViewData, Vignette,
};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, TransientDesc, wgpu};

mod classified;
mod clouds;
mod kept;
mod refit;
mod spots;
mod view_culled;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Square targets this many pixels a side.
const SIZE: u32 = 256;
/// The cameras' vertical field of view.
const FOV: f32 = 40.0 * PI / 180.0;
/// Linear albedo of every test surface.
const ALBEDO: f32 = 0.8;
/// The shade tone's tint: albedo × this where a surface is in shadow.
const SHADE: [f32; 3] = [0.25, 0.3, 0.5];
/// The face map's ID, bound to each test's texture.
const SDF: &str = "6a4f3e2d-1c0b-4a9f-8e7d-6c5b4a3f2e1d";

fn id(text: &str) -> AssetId {
    text.parse().expect("a valid asset ID")
}

/// Desktop-High's shadows.
fn desktop() -> RenderSettings {
    RenderSettings { shadows: Some(ShadowSettings::default()), ..RenderSettings::default() }
}

/// Mobile-Low's: two cascades of 1024, one cached, the 3 × 3 tent and capsules for characters.
fn mobile() -> RenderSettings {
    let shadows = ShadowSettings {
        cascades: 2,
        resolution: 1024,
        distance: 40,
        cached_cascades: 1,
        character_shadow: false,
        filter: ShadowFilter::Tent3,
        spots: 0,
        ..ShadowSettings::default()
    };
    RenderSettings { shadows: Some(shadows), ..RenderSettings::default() }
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

/// A surface split at N·L = `threshold` with a one-pixel edge, in band mode with the [`SHADE`]
/// tone, without rim or outline.
fn surface(threshold: f32) -> AnimeCharacterMaterial {
    AnimeCharacterMaterial {
        base_color: [ALBEDO, ALBEDO, ALBEDO, 1.0],
        light_split: LightSplit { threshold, softness: 0.0 },
        regions: vec![CharacterRegion { shade_color: SHADE, ..CharacterRegion::default() }],
        rim: Rim { strength: 0.0, ..Rim::default() },
        outline: Outline { width: 0.0, z_offset: 0.0, ..Outline::default() },
        ..AnimeCharacterMaterial::default()
    }
}

/// An environment surface of [`ALBEDO`] with Lambert's falloff, a one-pixel terminator and no
/// highlight or distance stylization: lit, albedo × (keep + (1 − keep) N·L) of the key light;
/// in shadow, albedo × keep, where keep is the frame's shadow tint.
fn environment() -> EnvironmentMaterial {
    EnvironmentMaterial {
        base_color: [ALBEDO, ALBEDO, ALBEDO, 1.0],
        specular_clamp: 0.0,
        wrap: 0.0,
        terminator: Terminator { width: 0.0, growth: 0.0, band: None },
        distance: DistanceStylization { start: 0.0, end: 0.0, desaturation: 0.0 },
        ..EnvironmentMaterial::default()
    }
}

/// A face over the [`SDF`] map, otherwise as [`surface`] split at 0.
fn face_surface() -> AnimeCharacterMaterial {
    let face = FaceShading { softness: 0.0, highlight: 0.0, ..FaceShading::new(id(SDF)) };
    AnimeCharacterMaterial { surface: CharacterSurface::Face(face), ..surface(0.0) }
}

/// An eye, otherwise as [`surface`] split at 0: always lit, but for an environment shadow on its
/// head.
fn eye_surface() -> AnimeCharacterMaterial {
    AnimeCharacterMaterial { surface: CharacterSurface::Eye(EyeShading::default()), ..surface(0.0) }
}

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

/// `vertices` and `indices` with one (placeholder) material slot; tests draw it with their own.
fn mesh_of(vertices: &[Vertex], indices: Vec<u32>) -> Mesh {
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    let placeholder = Material::from_document(&surface(0.0), &swizzles).expect("valid");
    let submeshes = vec![Submesh { first_index: 0, index_count: indices.len() as u32, material: 0 }];
    Mesh::from_vertices(
        vertices,
        indices,
        submeshes,
        vec![MaterialSlot::embedded("surface", placeholder)],
        PositionFormat::Unorm16,
    )
}

/// The square from −1 to 1 in X and Z at the origin, facing up.
fn ground() -> Mesh {
    let vertices: Vec<Vertex> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .into_iter()
        .map(|(x, z)| vertex(Vec3::new(x, 0.0, z), Vec3::Y, [(x + 1.0) * 0.5, (z + 1.0) * 0.5]))
        .collect();
    mesh_of(&vertices, vec![0, 2, 1, 0, 3, 2])
}

/// The square from −1 to 1 in X and Y at the origin, facing +Z, `u` left to right and `v` top to
/// bottom, as a front-projected face is mapped.
fn upright_square() -> Mesh {
    let vertices: Vec<Vertex> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .into_iter()
        .map(|(x, y)| vertex(Vec3::new(x, y, 0.0), Vec3::Z, [(x + 1.0) * 0.5, (1.0 - y) * 0.5]))
        .collect();
    mesh_of(&vertices, vec![0, 1, 2, 0, 2, 3])
}

/// The box of 1 × 1 × 1 standing on the origin, with hard edges.
fn cuboid() -> Mesh {
    let faces = [
        (Vec3::X, Vec3::NEG_Z, Vec3::Y),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::X, Vec3::NEG_Z),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
    ];
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for (normal, u, v) in faces {
        let first = vertices.len() as u32;
        for (a, b) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
            let p = normal * 0.5 + u * a + v * b + Vec3::new(0.0, 0.5, 0.0);
            vertices.push(vertex(p, normal, [a + 0.5, 0.5 - b]));
        }
        indices.extend([first, first + 1, first + 2, first, first + 2, first + 3]);
    }
    mesh_of(&vertices, indices)
}

/// A UV sphere of radius 1 at the origin.
fn sphere() -> Mesh {
    const RINGS: u32 = 48;
    const SEGMENTS: u32 = 64;
    let mut vertices = Vec::new();
    for ring in 0..=RINGS {
        let theta = PI * ring as f32 / RINGS as f32;
        for segment in 0..=SEGMENTS {
            let phi = TAU * segment as f32 / SEGMENTS as f32;
            let n = Vec3::new(theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin());
            vertices.push(vertex(n, n, [segment as f32 / SEGMENTS as f32, ring as f32 / RINGS as f32]));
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
    mesh_of(&vertices, indices)
}

/// A camera at `eye` looking at `target`, square, with up +Y.
fn looking(eye: Vec3, target: Vec3) -> CameraData {
    CameraData::look_at(eye, target, Vec3::Y, FOV, 1.0, 0.05)
}

/// A camera `height` meters above `center` looking straight down, the image's right +X and its
/// down +Z: ground positions map to pixels linearly.
fn top_down(center: Vec3, height: f32) -> CameraData {
    CameraData::look_at(center + Vec3::Y * height, center, Vec3::NEG_Z, FOV, 1.0, 0.05)
}

/// A vector toward the light at `elevation` degrees above the horizon, its horizontal part
/// `azimuth` degrees from +X toward +Z.
fn toward(elevation: f32, azimuth: f32) -> Vec3 {
    let (e, a) = (elevation.to_radians(), azimuth.to_radians());
    Vec3::new(e.cos() * a.cos(), e.sin(), e.cos() * a.sin())
}

/// One rendered frame.
struct Frame {
    pixels: Vec<[u8; 4]>,
    camera: CameraData,
    stats: RenderStats,
}

impl Frame {
    fn linear(&self, x: usize, y: usize) -> [f32; 3] {
        let pixel = self.pixels[y * SIZE as usize + x];
        [0, 1, 2].map(|c| srgb_to_linear(pixel[c]))
    }

    /// The pixel `point` projects into, if it is in the image.
    fn pixel_of(&self, point: Vec3) -> Option<(usize, usize)> {
        let clip = self.camera.proj * self.camera.view * point.extend(1.0);
        let (x, y) = (clip.x / clip.w, clip.y / clip.w);
        let (px, py) = ((x + 1.0) * 0.5 * SIZE as f32, (1.0 - y) * 0.5 * SIZE as f32);
        let inside = clip.w > 0.0 && (0.0..SIZE as f32).contains(&px) && (0.0..SIZE as f32).contains(&py);
        inside.then_some((px as usize, py as usize))
    }

    fn at(&self, point: Vec3) -> [f32; 3] {
        let (x, y) = self.pixel_of(point).unwrap_or_else(|| panic!("{point} is out of view"));
        self.linear(x, y)
    }

    /// Whether `point` shows its surface's lit tone.
    fn lit_at(&self, point: Vec3) -> bool {
        is_lit(self.at(point))
    }

    /// Whether `point` shows its surface's shade tone.
    fn shaded_at(&self, point: Vec3) -> bool {
        is_shaded(self.at(point))
    }

    fn dump(&self, name: &str) {
        let Some(dir) = std::env::var_os("SAPPHIRE_SHADOW_DUMP") else { return };
        let path = std::path::Path::new(&dir).join(format!("{name}.png"));
        let file = std::fs::File::create(&path).expect("create the dump");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), SIZE, SIZE);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("header");
        writer.write_image_data(bytemuck::cast_slice(&self.pixels)).expect("pixels");
    }
}

/// The lit tone: albedo × a white key light of intensity 1.
fn is_lit(rgb: [f32; 3]) -> bool {
    rgb[0] > 0.6 && (rgb[2] - rgb[0]).abs() < 0.1
}

/// The shade tone: albedo × [`SHADE`].
fn is_shaded(rgb: [f32; 3]) -> bool {
    (rgb[0] - ALBEDO * SHADE[0]).abs() < 0.06 && (rgb[2] - ALBEDO * SHADE[2]).abs() < 0.08
}

/// The pixels of two frames that differ, and the most any channel of one differs by.
fn parted(a: &[[u8; 4]], b: &[[u8; 4]]) -> (usize, u8) {
    let apart = |(a, b): (&[u8; 4], &[u8; 4])| (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0);
    let codes: Vec<u8> = a.iter().zip(b).map(apart).collect();
    (codes.iter().filter(|&&code| code > 0).count(), codes.into_iter().max().unwrap_or(0))
}

/// A renderer and the scene it draws.
struct Harness {
    gpu: GpuContext,
    renderer: Renderer,
    graph: GraphExecutor,
    packets: FramePacketRing,
    target: wgpu::Texture,
    camera: CameraData,
    sun: DirectionalLight,
    /// The share of the key light environment surfaces keep in shadow.
    shadow_tint: Vec3,
    /// Copied into every packet.
    characters: Vec<CharacterInstance>,
    /// Copied into every packet (M5 L16's spot lights).
    lights: Vec<sapphire_render::LocalLight>,
    added: Vec<MeshInstance>,
    removed: Vec<InstanceId>,
    /// Sent with the next packet only.
    poses: Vec<(InstanceId, Vec<Affine3A>)>,
    next_id: u64,
    /// The next frame is a camera cut.
    cut: bool,
    /// Copied into every packet (M6 V12's cloud shadows): no storm by default.
    storm: sapphire_render::StormSky,
    /// Every packet's presentation time, in seconds.
    time: f64,
    /// Copied into every packet (M6 S1f's swaying field): calm by default.
    wind: sapphire_render::WindField,
}

/// How a prepared frame is lost before its passes run (M1 review RA-001).
#[derive(Clone, Copy, Debug)]
enum Loss {
    /// Never recorded, as an app does for a frame without a surface.
    Unrecorded,
    /// Recorded into a graph that is dropped unexecuted.
    Dropped,
    /// Recorded into a graph the executor rejects.
    Rejected,
    /// Recorded for a target of no size.
    Empty,
}

const LOSSES: [Loss; 4] = [Loss::Unrecorded, Loss::Dropped, Loss::Rejected, Loss::Empty];

impl Harness {
    fn new(settings: RenderSettings) -> Self {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let renderer = Renderer::new(&gpu, FORMAT, settings).expect("renderer");
        let target = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Self {
            gpu,
            renderer,
            graph: GraphExecutor::new(),
            packets: FramePacketRing::new(),
            target,
            camera: looking(Vec3::new(0.0, 2.0, 6.0), Vec3::ZERO),
            sun: DirectionalLight { direction: -toward(45.0, 0.0), color: Vec3::ONE, intensity: 1.0 },
            shadow_tint: Vec3::new(0.4, 0.45, 0.65),
            characters: Vec::new(),
            lights: Vec::new(),
            added: Vec::new(),
            removed: Vec::new(),
            poses: Vec::new(),
            next_id: 0,
            cut: false,
            storm: sapphire_render::StormSky::default(),
            time: 0.0,
            wind: sapphire_render::WindField::default(),
        }
    }

    fn sun_toward(&mut self, toward: Vec3) {
        self.sun.direction = -toward;
    }

    /// Builds what a warm-up builds and takes it in, with any warm-up already building (M6 S1g's review): two
    /// renderers compared frame by frame then draw from their first frame through the same pipelines, whatever order
    /// their threads finish in.
    fn warm(&mut self) {
        let request = self.renderer.warm(&sapphire_render::PipelineInventory::default());
        for _ in 0..30_000 {
            if self.renderer.is_warm(request) {
                return;
            }
            self.renderer.take_in_warm_up();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("the warm-up is never taken in");
    }

    fn material<D: MaterialDocument>(
        &mut self,
        document: &D,
        textures: &[(&str, &GpuTexture)],
    ) -> MaterialHandle {
        let swizzles: Vec<Swizzle> = {
            document
                .textures()
                .iter()
                .map(|slot| {
                    slot.and_then(|asked| textures.iter().find(|(name, _)| id(name) == asked))
                        .map_or(Swizzle::IDENTITY, |(_, texture)| texture.swizzle())
                })
                .collect()
        };
        let bytes = Material::from_document(document, &swizzles).expect("valid").to_cooked().expect("cook");
        let lookup = |asked: AssetId| textures.iter().find(|(name, _)| id(name) == asked).map(|(_, t)| *t);
        self.renderer.upload_material(Material::read(&bytes).expect("read"), lookup).expect("upload")
    }

    fn mesh(&mut self, mesh: &Mesh, material: MaterialHandle) -> MeshHandle {
        let bytes = mesh.to_cooked().expect("cook");
        self.renderer.upload_mesh(Mesh::read(&bytes).expect("a valid mesh"), &[material]).expect("upload")
    }

    /// An instance of `mesh` drawn with `document`, from the next frame.
    fn add<D: MaterialDocument>(&mut self, mesh: &Mesh, document: &D, transform: Mat4) -> InstanceId {
        let material = self.material(document, &[]);
        let mesh = self.mesh(mesh, material);
        self.add_mesh(mesh, transform)
    }

    fn add_mesh(&mut self, mesh: MeshHandle, transform: Mat4) -> InstanceId {
        let id = InstanceId(self.next_id);
        self.next_id += 1;
        self.added.push(MeshInstance { id, mesh, transform });
        id
    }

    /// A 200 m ground at height 0.
    fn ground(&mut self) -> InstanceId {
        let place = Mat4::from_scale(Vec3::new(100.0, 1.0, 100.0));
        self.add(&ground(), &surface(-0.95), place)
    }

    /// A box `size` large standing at `at`.
    fn cuboid(&mut self, at: Vec3, size: Vec3) -> InstanceId {
        self.add(&cuboid(), &surface(-0.2), Mat4::from_scale_rotation_translation(size, Quat::IDENTITY, at))
    }

    /// Lists `id` as a character lit by the world's key light (unstyled), with `body` and its
    /// head at `head`.
    fn character(&mut self, id: InstanceId, body: CharacterBody, head: Option<Vec3>) {
        let mut lighting = CharacterLighting::unstyled(self.sun);
        lighting.gi = CharacterGi { head, ..CharacterGi::default() };
        self.characters.retain(|character| character.id != id);
        self.characters.push(CharacterInstance {
            id,
            lighting,
            face: CharacterFace::default(),
            body,
            opacity: 1.0,
            drive: MaterialDrive::NONE,
        });
    }

    /// Fills the next packet with the scene and prepares it: a cut if `cut` is set, which it
    /// clears.
    fn prepare(&mut self) {
        let packet = self.packets.begin();
        let mut view = ViewData::new(self.camera);
        view.cut = std::mem::take(&mut self.cut);
        packet.views.push(view);
        packet.sun = self.sun;
        packet.sky = SkyGradient { zenith: Vec3::ZERO, horizon: Vec3::ZERO, ground: Vec3::ZERO };
        packet.ambient.intensity = 0.0;
        packet.shadow_tint = self.shadow_tint;
        packet.post = passthrough();
        packet.storm = self.storm;
        packet.time_seconds = self.time;
        packet.wind = self.wind;
        packet.characters.extend_from_slice(&self.characters);
        packet.lights.extend_from_slice(&self.lights);
        packet.instances.changed.append(&mut self.added);
        packet.instances.removed.append(&mut self.removed);
        for (id, palette) in self.poses.drain(..) {
            packet.push_skinned(id, palette, []);
        }
        self.renderer.prepare(&self.gpu, self.packets.current());
    }

    /// Prepares a frame of the scene and loses it `how`, so none of its passes run.
    fn lose(&mut self, how: Loss) {
        self.prepare();
        let view = self.target.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        match how {
            Loss::Unrecorded => {}
            Loss::Dropped => {
                self.renderer.record(&mut graph, target).expect("a view and a target");
            }
            Loss::Rejected => {
                self.renderer.record(&mut graph, target).expect("a view and a target");
                let desc = TransientDesc {
                    width: 4,
                    height: 4,
                    format: FORMAT,
                    sample_count: 1,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                };
                let unwritten = graph.create_texture("never written", desc);
                graph.add_pass("reads it").read(unwritten).side_effect().record(|_| {});
                assert!(self.graph.execute(&self.gpu, graph).is_err(), "the executor rejects the graph");
                return;
            }
            Loss::Empty => {
                let usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
                let desc = TransientDesc { width: 0, height: 0, format: FORMAT, sample_count: 1, usage };
                let empty = graph.create_texture("empty", desc);
                assert!(self.renderer.record(&mut graph, empty).is_none(), "nothing to draw into");
            }
        }
        drop(graph);
    }

    /// Prepares, records and submits one frame and reads the target back. Fails on any
    /// validation error.
    fn render(&mut self) -> Frame {
        self.draw();
        Frame { pixels: self.read_back(), camera: self.camera, stats: self.renderer.stats() }
    }

    /// Runs and completes a frame whose pixels are not inspected.
    fn complete(&mut self) {
        self.draw();
        self.gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("frame complete");
    }

    fn draw(&mut self) {
        let scope = self.gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        self.prepare();
        let view = self.target.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        self.renderer.record(&mut graph, target).expect("a view and a target");
        self.graph.execute(&self.gpu, graph).expect("a valid graph");
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
    }

    fn read_back(&self) -> Vec<[u8; 4]> {
        let padded = (SIZE * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(padded * SIZE),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.gpu.device().create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(SIZE),
                },
            },
            self.target.size(),
        );
        self.gpu.queue().submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        self.gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let mapped = buffer.get_mapped_range(..).expect("mapped");
        mapped
            .chunks_exact(padded as usize)
            .flat_map(|row| row[..SIZE as usize * 4].as_chunks::<4>().0.iter().copied())
            .collect()
    }

    /// A uniform face map: lit for any light (R and G at 1).
    fn lit_face_map(&self) -> GpuTexture {
        let texels = vec![[f16::ONE.to_bits(), f16::ONE.to_bits(), 0, f16::ONE.to_bits()]; 16];
        let desc = TextureDesc {
            format: TextureFormat::Rgba16Float,
            width: 4,
            height: 4,
            mip_level_count: 1,
            swizzle: Swizzle::IDENTITY,
        };
        let bytes: &[u8] = bytemuck::cast_slice(&texels);
        GpuTexture::upload(&self.gpu, &Texture { desc, levels: vec![bytes] }, "face map").expect("texture")
    }
}

/// Lit and shaded pixels among those whose surface `covered` accepts.
fn count(frame: &Frame, covered: impl Fn(usize, usize) -> bool) -> (u32, u32) {
    let (mut lit, mut shaded) = (0, 0);
    for y in 0..SIZE as usize {
        for x in 0..SIZE as usize {
            if covered(x, y) {
                let rgb = frame.linear(x, y);
                lit += u32::from(is_lit(rgb));
                shaded += u32::from(is_shaded(rgb));
            }
        }
    }
    (lit, shaded)
}

#[test]
#[ignore = "needs a GPU"]
fn lit_surfaces_never_shadow_themselves() {
    // A ground seen from eye height out to the horizon, through every cascade, under lights from
    // steep to grazing: nothing casts, so every ground pixel is lit. Acne would leave shade
    // speckles, mostly where the light grazes.
    for (name, settings) in [("desktop", desktop()), ("mobile", mobile())] {
        for (elevation, azimuth) in [(70.0, 30.0), (45.0, 120.0), (20.0, 200.0), (6.0, 300.0), (6.0, 90.0)] {
            let mut harness = Harness::new(settings);
            harness.ground();
            harness.sun_toward(toward(elevation, azimuth));
            harness.camera = looking(Vec3::new(0.0, 1.7, 0.0), Vec3::new(0.0, 0.0, -20.0));
            let frame = harness.render();
            frame.dump(&format!("acne-{name}-{elevation}-{azimuth}"));
            let (lit, shaded) = count(&frame, |x, y| frame.linear(x, y)[0] > 0.0);
            assert_eq!(shaded, 0, "{name} at {elevation}° from {azimuth}°: {shaded} shaded of {lit} lit");
            assert!(lit > SIZE * SIZE / 3, "{name}: the ground fills the lower half");
        }
    }
}

/// A box 1 m square and 2 m tall at the origin lit from +X at 45°, seen from `height` meters
/// above `center`.
fn box_scene(settings: RenderSettings, center: Vec3, height: f32) -> Harness {
    let mut harness = Harness::new(settings);
    harness.ground();
    harness.cuboid(Vec3::ZERO, Vec3::new(1.0, 2.0, 1.0));
    harness.sun_toward(toward(45.0, 0.0));
    harness.camera = top_down(center, height);
    harness
}

/// The ground position at pixel column `x` of the middle row, for a camera from [`top_down`]
/// `height` above `center`.
fn ground_x(center: Vec3, height: f32, x: usize) -> f32 {
    let half = height * (FOV * 0.5).tan();
    center.x + ((x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0) * half
}

#[test]
#[ignore = "needs a GPU"]
fn shadows_meet_their_casters_and_end_where_the_light_says() {
    // The box's shadow on the ground runs from its −X face 2 m toward −X (a 2 m box under a 45°
    // light) and across its 1 m width. Peter-panning would open a lit gap at its base and pull
    // its far end in; acne would mark the lit ground. Measured along the middle row (z = 0) of a
    // top-down view, with pixels of about 1.1 cm (cascade 0's texels are 5 mm).
    let (center, height) = (Vec3::new(-1.45, 0.0, 0.0), 4.0);
    let pixel = 2.0 * height * (FOV * 0.5).tan() / SIZE as f32;
    let tolerance = 2.0 * pixel;
    for (name, settings) in [("desktop", desktop()), ("mobile", mobile())] {
        let mut harness = box_scene(settings, center, height);
        let frame = harness.render();
        frame.dump(&format!("contact-{name}"));
        let row = SIZE as usize / 2;
        // Every pixel from the box's foot out to the shadow's end is shade; past it, lit.
        let tone = |x: usize| frame.linear(x, row);
        let foot = (0..SIZE as usize).rev().find(|&x| ground_x(center, height, x) < -0.5).expect("in view");
        let end = (0..=foot).rev().find(|&x| !is_shaded(tone(x))).expect("the shadow ends in view");
        let gap = (end + 1..=foot).filter(|&x| is_lit(tone(x))).count();
        assert_eq!(gap, 0, "{name}: lit pixels between the foot and the shadow's end");
        let length = -0.5 - ground_x(center, height, end + 1);
        assert!((length - 2.0).abs() <= tolerance + pixel, "{name}: the shadow is {length} m long, not 2");
        assert!(is_lit(tone(end.saturating_sub(2))), "{name}: lit past the end");
        // Its sides: shade within the box's width, lit outside, at x = −1.5.
        let column = |z: f32| frame.at(Vec3::new(-1.5, 0.0, z));
        assert!(is_shaded(column(0.5 - tolerance)) && is_shaded(column(-0.5 + tolerance)), "{name}: sides");
        assert!(is_lit(column(0.5 + tolerance)) && is_lit(column(-0.5 - tolerance)), "{name}: outside");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn shadows_stay_on_the_world_as_the_camera_moves() {
    // Moving a top-down camera by 4 pixels moves the ground's image by exactly 4 pixels (an even
    // count, so the 2 × 2 quads screen-space derivatives are taken over pair the same pixels). The
    // cascades move with the camera by a fraction of a texel's worth too (4 pixels are 11.7 of
    // cascade 0's texels), but snapped to whole texels their grid stays fixed to the world, so the
    // shadow's pixels move by exactly 4 as well: nothing shimmers.
    let (center, height) = (Vec3::new(-1.45, 0.0, 0.0), 4.0);
    let pixel = 2.0 * height * (FOV * 0.5).tan() / SIZE as f32;
    let mut harness = box_scene(desktop(), center, height);
    let before = harness.render();
    harness.camera = top_down(center + Vec3::X * 4.0 * pixel, height);
    let after = harness.render();
    after.dump("snapped-after");
    // Compare the ground away from the box, whose top is nearer the camera and moves further:
    // at half the camera's height, it spans twice its width in the image.
    let box_columns = |x: usize| (-1.2..1.2).contains(&ground_x(center, height, x));
    let (mut compared, mut differing) = (0, 0);
    for y in 0..SIZE as usize {
        for x in 0..SIZE as usize - 4 {
            if box_columns(x + 4) || box_columns(x) {
                continue;
            }
            let (a, b) = (before.pixels[y * SIZE as usize + x + 4], after.pixels[y * SIZE as usize + x]);
            compared += 1;
            differing += usize::from(a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 1));
        }
    }
    assert_eq!(differing, 0, "{differing} of {compared} ground pixels changed beyond the shift");
}

#[test]
#[ignore = "needs a GPU"]
fn the_key_light_is_quantized_and_steps_redraw_every_cascade() {
    // A turn of the sun smaller than half a quantization step leaves every shadow exactly where it
    // was; a larger one moves them. The light is chosen on the grid: 45° from +X has a shadow
    // slope of exactly 1.
    let (center, height) = (Vec3::new(-1.45, 0.0, 0.0), 4.0);
    let mut harness = box_scene(desktop(), center, height);
    harness.render();
    let still = harness.render();
    assert_eq!(still.stats.shadows.cascades_drawn, 3, "warm: the far two take turns");
    // A slope of (1.001, 0.0009): under half of the 0.005 step either way.
    harness.sun_toward(Vec3::new(1.001, 1.0, 0.0009).normalize());
    let turned = harness.render();
    // A code is rounding: the maps are the same, but the lit split takes N·L from the light as it is, which can turn
    // a pixel of the shadow's edge the other way (an Adreno 640 does along one side). A shadow that followed the
    // turn would change its edge by some 20 codes.
    let (count, most) = parted(&turned.pixels, &still.pixels);
    assert!(most <= 1, "a sub-step turn moves nothing: {count} pixels by up to {most} codes");
    assert_eq!(turned.stats.shadows.light_steps, 0);
    harness.sun_toward(Vec3::new(1.1, 1.0, 0.0).normalize());
    let stepped = harness.render();
    stepped.dump("quantized-stepped");
    assert_eq!(stepped.stats.shadows.light_steps, 1);
    assert_eq!(stepped.stats.shadows.cascades_drawn, 4, "a step draws every cascade again");
    // The shadow's far end moved by 0.2 m.
    assert!(stepped.shaded_at(Vec3::new(-2.6, 0.0, 0.0)) && still.lit_at(Vec3::new(-2.6, 0.0, 0.0)));
}

#[test]
#[ignore = "needs a GPU"]
fn a_latched_light_holds_a_small_step_and_takes_a_large_one() {
    // Desktop-High's latch (M6 S1): a step of the light inside its 30 frames and 8 steps is held, the
    // cascades kept as they were drawn; one of 20 steps is past them, and taken on its frame.
    let latch = LightLatch { frames: 30, steps: 8 };
    let settings = RenderSettings {
        shadows: Some(ShadowSettings { light_latch: latch, ..ShadowSettings::default() }),
        ..RenderSettings::default()
    };
    let mut harness = box_scene(settings, Vec3::new(-1.45, 0.0, 0.0), 4.0);
    harness.render();
    let still = harness.render();
    // A slope of 1.006: a step from 1, which rounds to 1.005.
    harness.sun_toward(Vec3::new(1.006, 1.0, 0.0).normalize());
    let held = harness.render();
    let counted = |frame: &Frame| (frame.stats.shadows.light_steps, frame.stats.shadows.light_steps_held);
    assert_eq!(counted(&held), (0, 1), "the step held");
    assert_eq!(held.stats.shadows.cascades_drawn, 3, "the far two still take turns");
    assert!(held.lit_at(Vec3::new(-2.6, 0.0, 0.0)), "the shadow where it was");
    harness.sun_toward(Vec3::new(1.1, 1.0, 0.0).normalize());
    let stepped = harness.render();
    assert_eq!(counted(&stepped), (1, 1), "taken at once");
    assert_eq!(stepped.stats.shadows.cascades_drawn, 4, "a step draws every cascade again");
    assert!(stepped.shaded_at(Vec3::new(-2.6, 0.0, 0.0)) && still.lit_at(Vec3::new(-2.6, 0.0, 0.0)));
}

/// A box `scale` meters wide and three times as tall at the origin, lit from +X at 45°, seen from
/// `height` meters straight above a point `scale` meters toward −X of it: at heights from a few
/// meters to past the shadow distance its shadow falls in each cascade in turn, the image the same
/// at every scale. Returns the frame and the shadow's middle and a point beside it in the light.
fn far_box(harness: &mut Harness, height: f32) -> (Frame, Vec3, Vec3) {
    let scale = height * 0.1;
    harness.camera = top_down(Vec3::new(-scale, 0.0, 0.0), height);
    let frame = harness.render();
    let shadow = Vec3::new(-0.5 * scale - 1.5 * scale, 0.0, 0.0);
    (frame, shadow, shadow + Vec3::new(0.0, 0.0, 1.2 * scale))
}

/// A harness with a ground and the box [`far_box`] looks at from `height`.
fn far_box_scene(settings: RenderSettings, height: f32) -> Harness {
    let mut harness = Harness::new(settings);
    harness.ground();
    let scale = height * 0.1;
    harness.cuboid(Vec3::ZERO, Vec3::new(scale, 3.0 * scale, scale));
    harness.sun_toward(toward(45.0, 0.0));
    harness
}

#[test]
#[ignore = "needs a GPU"]
fn every_cascade_casts_and_shadows_end_at_their_distance() {
    // Seen from above at a growing distance, the box's shadow falls in each cascade in turn: it
    // holds in every one out to the shadow distance (fading over its last tenth), and is gone
    // past it.
    for (name, settings, reach, heights) in [
        ("desktop", desktop(), 120.0, [3.0, 9.0, 22.0, 60.0, 100.0, 135.0]),
        ("mobile", mobile(), 40.0, [3.0, 9.0, 22.0, 30.0, 34.0, 48.0]),
    ] {
        for height in heights {
            let mut harness = far_box_scene(settings, height);
            let (frame, shadow, beside) = far_box(&mut harness, height);
            frame.dump(&format!("cascades-{name}-{height}"));
            assert!(frame.lit_at(beside), "{name} at {height} m: lit beside the shadow");
            if height < reach * 0.9 {
                assert!(frame.shaded_at(shadow), "{name} at {height} m: {:?}", frame.at(shadow));
            } else if height > reach {
                assert!(frame.lit_at(shadow), "{name} at {height} m: past the shadow distance");
            }
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn cached_cascades_take_turns_and_keep_the_shadows_still() {
    // A still scene: after the first frame the far two cascades are drawn in turns, and every
    // frame is the same, cached cascades sampled with the matrices they were drawn with.
    let height = 60.0;
    let mut harness = far_box_scene(desktop(), height);
    let (first, shadow, _) = far_box(&mut harness, height);
    assert!(first.shaded_at(shadow));
    let drawn: Vec<u32> =
        (0..5).map(|_| far_box(&mut harness, height).0.stats.shadows.cascades_drawn).collect();
    assert_eq!(first.stats.shadows.cascades_drawn, 4);
    assert_eq!(drawn, [3; 5], "two fresh cascades and one cached a frame");
    let (last, ..) = far_box(&mut harness, height);
    assert_eq!(last.pixels, first.pixels, "the cached cascades draw the same shadows");
    assert_eq!(last.stats.shadows.cascades_cached, 1);
    let stats = last.stats.shadows;
    assert!(stats.caster_draws > 0 && stats.culled_draws < stats.caster_draws, "{stats:?}");
    // The camera drifting across the far shadow, by up to a few texels a frame: the shadow holds
    // every frame, whether its cascade was drawn this frame or cached.
    for step in 1..=8 {
        let center = Vec3::new(-6.0 + 0.4 * step as f32, 0.0, 0.3 * step as f32);
        harness.camera = top_down(center, height);
        let frame = harness.render();
        assert!(frame.shaded_at(shadow), "step {step}: {:?}", frame.at(shadow));
    }
}

/// A sphere of radius 0.5 at (0, 1, 0) under a slab above it, lit from above and in front, seen
/// from the front: the slab's shadow falls on the sphere's top, where `probe` lies.
struct Canopy {
    harness: Harness,
    sphere: InstanceId,
    slab: InstanceId,
    probe: Vec3,
}

fn canopy(settings: RenderSettings) -> Canopy {
    let mut harness = Harness::new(settings);
    harness.ground();
    let sphere = harness.add(
        &sphere(),
        &surface(0.0),
        Mat4::from_scale_rotation_translation(Vec3::splat(0.5), Quat::IDENTITY, Vec3::Y),
    );
    let slab = harness.cuboid(Vec3::new(0.0, 1.8, 0.0), Vec3::new(1.6, 0.1, 1.6));
    harness.sun_toward(Vec3::new(0.0, 1.0, 0.3).normalize());
    harness.camera = looking(Vec3::new(0.0, 1.3, 4.0), Vec3::new(0.0, 1.1, 0.0));
    let probe = Vec3::Y + Vec3::new(0.0, 0.8, 0.6) * 0.5;
    Canopy { harness, sphere, slab, probe }
}

#[test]
#[ignore = "needs a GPU"]
fn characters_never_shadow_themselves_but_the_environment_shadows_them() {
    let body = CharacterBody::capsule(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 1.85, 0.0), 0.8);
    // Environment both: the slab shadows the sphere.
    let mut scene = canopy(desktop());
    let frame = scene.harness.render();
    frame.dump("self-environment");
    assert!(frame.shaded_at(scene.probe), "environment shadows environment: {:?}", frame.at(scene.probe));
    // One character, sphere and slab: it never shadows itself.
    let mut scene = canopy(desktop());
    let (sphere, slab) = (scene.sphere, scene.slab);
    scene.harness.character(sphere, body, None);
    scene.harness.character(slab, body, None);
    let frame = scene.harness.render();
    frame.dump("self-character");
    assert!(frame.lit_at(scene.probe), "a character never shadows itself: {:?}", frame.at(scene.probe));
    assert_eq!(frame.stats.shadows.character_maps, 1, "one body, one map");
    // A character under an environment slab: shadowed.
    let mut scene = canopy(desktop());
    let sphere = scene.sphere;
    scene.harness.character(
        sphere,
        CharacterBody::capsule(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 1.5, 0.0), 0.5),
        None,
    );
    let frame = scene.harness.render();
    frame.dump("self-under-environment");
    assert!(frame.shaded_at(scene.probe), "the environment shadows a character: {:?}", frame.at(scene.probe));
    // An environment sphere under a character's slab: shadowed by the character's own map
    // (desktop) and by its capsule (phones).
    for (name, settings) in [("desktop", desktop()), ("mobile", mobile())] {
        let mut scene = canopy(settings);
        let slab = scene.slab;
        // The slab's capsule: as wide as the slab, through its middle.
        let body = CharacterBody::capsule(Vec3::new(-0.3, 1.85, 0.0), Vec3::new(0.3, 1.85, 0.0), 0.8);
        scene.harness.character(slab, body, None);
        let frame = scene.harness.render();
        frame.dump(&format!("self-under-character-{name}"));
        assert!(
            frame.shaded_at(scene.probe),
            "{name}: a character shadows the environment: {:?}",
            frame.at(scene.probe)
        );
    }
}

#[test]
#[ignore = "needs a GPU"]
fn characters_cast_their_own_shadow_on_the_ground() {
    // A character's sphere floating 2 m up, lit from 53° above +X: its shadow lies 1.5 m toward −X
    // on the ground, from its own map on desktop and its capsule on phones. A character without a
    // body casts nothing: characters never cast into the cascades.
    let at = Vec3::new(0.0, 2.0, 0.0);
    let shadow = Vec3::new(-1.5, 0.0, 0.0);
    for (name, settings, maps, capsules) in [("desktop", desktop(), 1, 0), ("mobile", mobile(), 0, 1)] {
        for bodied in [true, false] {
            let mut harness = Harness::new(settings);
            harness.ground();
            let sphere = harness.add(
                &sphere(),
                &surface(0.0),
                Mat4::from_scale_rotation_translation(Vec3::splat(0.5), Quat::IDENTITY, at),
            );
            let body = if bodied { CharacterBody::capsule(at, at, 0.5) } else { CharacterBody::default() };
            harness.character(sphere, body, None);
            harness.sun_toward(Vec3::new(0.6, 0.8, 0.0));
            harness.camera = top_down(Vec3::new(-1.0, 0.0, 0.0), 6.0);
            let frame = harness.render();
            frame.dump(&format!("ground-{name}-{bodied}"));
            if bodied {
                assert!(frame.shaded_at(shadow), "{name}: its shadow: {:?}", frame.at(shadow));
                assert_eq!(
                    (frame.stats.shadows.character_maps, frame.stats.shadows.capsules),
                    (maps, capsules)
                );
            } else {
                assert!(frame.lit_at(shadow), "{name}: no body, no shadow of its own");
            }
            for outside in [shadow + Vec3::new(0.0, 0.0, 0.8), shadow + Vec3::new(-0.9, 0.0, 0.0)] {
                assert!(frame.lit_at(outside), "{name}: lit around its shadow at {outside}");
            }
            // The sphere's top, toward the light, is lit: no shadow of its own.
            assert!(frame.lit_at(at + Vec3::new(0.3, 0.4, 0.0)), "{name}: never shadowed by itself");
        }
    }
}

/// A pose past its mesh's cooked bounds (M2 N4): a body lying down or thrown clear of them keeps its
/// shadow, because the character's map follows the pose. It reads only the palette.
#[test]
#[ignore = "needs a GPU"]
fn a_pose_past_its_bounds_keeps_its_shadow() {
    let mut mesh = sphere();
    let influences = vec![VertexInfluence { binds: [0; 4], weights: [255, 0, 0, 0] }; mesh.streams.len()];
    mesh.skin = Some(Skin {
        skeleton: None,
        joint_count: 1,
        binds: vec![SkinBind { joint: 0, inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d() }],
        influences: Influences::pack(&influences, 1),
    });
    // Half-size at the origin. Its shadow falls 0.75 m toward −X per meter it rises, under a light
    // from 53° above +X, and its capsule stays at the origin: only the pose says where it went.
    let mut harness = Harness::new(desktop());
    harness.ground();
    let place =
        Mat4::from_scale_rotation_translation(Vec3::splat(0.5), Quat::IDENTITY, Vec3::new(0.0, 0.5, 0.0));
    let body = CharacterBody::capsule(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 0.5, 0.0), 0.5);
    let id = harness.add(&mesh, &surface(0.0), place);
    harness.character(id, body, None);
    harness.sun_toward(Vec3::new(0.6, 0.8, 0.0));
    harness.camera = top_down(Vec3::new(-2.0, 0.0, 0.0), 8.0);

    let at_rest = harness.render();
    assert_eq!(at_rest.stats.skinning.past_bounds, 0, "in its bind pose");
    let under = Vec3::new(-0.375, 0.0, 0.0);
    assert!(at_rest.shaded_at(under), "its shadow at rest: {:?}", at_rest.at(under));

    // Six object-space units up: three meters above where it was.
    let thrown = Affine3A::from_translation(Vec3::new(0.0, 6.0, 0.0));
    harness.poses.push((id, vec![thrown]));
    let frame = harness.render();
    frame.dump("past-its-bounds");
    let shadow = Vec3::new(-2.625, 0.0, 0.0);
    assert!(frame.shaded_at(shadow), "its shadow where the pose put it: {:?}", frame.at(shadow));
    assert!(frame.lit_at(under), "and none where it was: {:?}", frame.at(under));
    assert_eq!(frame.stats.skinning.past_bounds, 1, "its pose left its bounds");

    // A shrink keeps conservative bounds through admission, while the recorded frame
    // already draws its new geometry. Its successful execution commits on the next prepare.
    harness.poses.push((id, vec![Affine3A::IDENTITY]));
    let back = harness.render();
    assert_eq!(back.stats.skinning.past_bounds, 1, "the old drawn bound remains through admission");
    assert!(back.shaded_at(under), "its shadow back at rest: {:?}", back.at(under));
    assert!(back.lit_at(shadow), "the extended pose no longer draws: {:?}", back.at(shadow));
    let committed = harness.render();
    assert_eq!(committed.stats.skinning.past_bounds, 0, "the executed shrink commits next prepare");
    assert!(committed.shaded_at(under), "its committed shadow at rest: {:?}", committed.at(under));
}

/// The canopy's sphere with a lit green line (M1 C4: the key light through the split and the shadow tone), as a
/// character, the slab's shadow over its top. With `slab_a_character`, the slab is listed as a character with its
/// own body, so it casts no cascade shadow and the sphere receives its shadow as another character's (M5 L12).
fn lined_canopy(settings: RenderSettings, name: &str, slab_a_character: bool) -> Frame {
    let mut scene = canopy(settings);
    if slab_a_character {
        let body = CharacterBody::capsule(Vec3::new(-0.5, 1.85, 0.0), Vec3::new(0.5, 1.85, 0.0), 0.8);
        scene.harness.character(scene.slab, body, None);
    }
    let lined = AnimeCharacterMaterial {
        regions: vec![CharacterRegion {
            shade_color: SHADE,
            outline_color: [0.0, 1.0, 0.0],
            ..CharacterRegion::default()
        }],
        outline: Outline { width: 6.0, z_offset: 0.0, albedo: 0.0, lighting: 1.0, ..Outline::default() },
        ..surface(0.0)
    };
    let place = Mat4::from_scale_rotation_translation(Vec3::splat(0.5), Quat::IDENTITY, Vec3::Y);
    let sphere = scene.harness.add(&sphere(), &lined, place);
    scene.harness.removed.push(scene.sphere);
    let body = CharacterBody::capsule(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 1.5, 0.0), 0.5);
    scene.harness.character(sphere, body, None);
    let frame = scene.harness.render();
    frame.dump(&format!("outline-{name}"));
    frame
}

/// Whether a pixel is the line's: pure green × its tone, where the surfaces are grey or blue.
fn is_line(rgb: [f32; 3]) -> bool {
    rgb[1] > 0.02 && rgb[0] < 0.01 && rgb[2] < 0.01
}

/// Whether the line shows in a pixel at all: alone or blended with its surface's edge, green over both other
/// channels, where a lit surface is grey and a shaded one blue over green.
fn shows_line(rgb: [f32; 3]) -> bool {
    rgb[1] > rgb[0].max(rgb[2]) + 0.02
}

/// The mean green of [`lined_canopy`]'s line pixels in the sphere's upper half, under the slab (the line's edge
/// pixels blend with the black sky, so tones are compared as a ratio).
fn line_under_the_slab(frame: &Frame) -> f32 {
    let top = frame.pixel_of(Vec3::new(0.0, 1.5, 0.0)).expect("in view").1;
    let middle = frame.pixel_of(Vec3::Y).expect("in view").1;
    let (mut sum, mut count) = (0.0, 0);
    for y in top.saturating_sub(12)..middle {
        for x in 0..SIZE as usize {
            let rgb = frame.linear(x, y);
            if is_line(rgb) {
                sum += rgb[1];
                count += 1;
            }
        }
    }
    assert!(count > 20, "the line's pixels: {count}");
    sum / count as f32
}

#[test]
#[ignore = "needs a GPU"]
fn lit_outlines_go_into_a_cast_shadow_with_their_surface() {
    // The slab's shadow over the sphere's top takes the line on its top into the shadow tone with the surface,
    // where with shadows off it stays lit.
    let lit = line_under_the_slab(&lined_canopy(RenderSettings::default(), "off", false));
    let shadowed = line_under_the_slab(&lined_canopy(desktop(), "on", false));
    let ratio = shadowed / lit;
    assert!((ratio - SHADE[1]).abs() < 0.08, "the shade tone's share of the lit line: {shadowed} / {lit}");
}

#[test]
#[ignore = "needs a GPU"]
fn lines_take_the_cascades_shadow_in_one_read_on_every_filter() {
    // M6 P2: a hull's line takes the cascades in one compare read, on the desktops' 5 × 5 tent and the phones'
    // 3 × 3 alike, and no other character's shadow; the path before it (`HullShadow::Both`, the tent and the
    // received slots) stays a switch away. Either way the line under the slab goes into the shade tone with its
    // surface, the slab's shadow being the cascades'. With the slab a character, its shadow is a received one: on
    // desktop from its map and on phones from its capsule, it takes the line into the shade tone under `both` and
    // leaves it lit under the one read, so an arm left unwired or swapped fails here. The arms differ only on the
    // line's pixels and the edge pixels it shares with its sphere, since the switch reaches no surface's program.
    let lit = line_under_the_slab(&lined_canopy(RenderSettings::default(), "off", false));
    let switches = CharacterSwitches { hull_shadow: HullShadow::Both, ..CharacterSwitches::SHIPPING };
    for (tier, settings) in [("desktop", receiving(desktop(), 4)), ("mobile", receiving(mobile(), 2))] {
        let before = RenderSettings { character_switches: switches, ..settings };
        for (arm, settings) in [("one", settings), ("both", before)] {
            let ratio = line_under_the_slab(&lined_canopy(settings, &format!("{tier}-{arm}"), false)) / lit;
            assert!(
                (ratio - SHADE[1]).abs() < 0.08,
                "{tier} {arm}: the shade tone's share of the lit line: {ratio}"
            );
        }
        let one = lined_canopy(settings, &format!("{tier}-one-received"), true);
        let both = lined_canopy(before, &format!("{tier}-both-received"), true);
        let (one_line, both_line) = (line_under_the_slab(&one) / lit, line_under_the_slab(&both) / lit);
        assert!(one_line > 0.9, "{tier}: the one read takes no other character's shadow: {one_line}");
        assert!(
            (both_line - SHADE[1]).abs() < 0.08,
            "{tier}: `both` takes the slab's shadow into the shade tone: {both_line}"
        );
        // A pixel the line shows in or touches, in either frame.
        let by_line = |x: usize, y: usize| {
            let near = |at: usize| at.saturating_sub(1)..(at + 2).min(SIZE as usize);
            near(x).any(|x| near(y).any(|y| shows_line(one.linear(x, y)) || shows_line(both.linear(x, y))))
        };
        let mut kept = 0;
        for (index, (a, b)) in one.pixels.iter().zip(&both.pixels).enumerate() {
            let (x, y) = (index % SIZE as usize, index / SIZE as usize);
            if a != b {
                assert!(by_line(x, y), "{tier}: ({x}, {y}) {a:?} {b:?}, off the line");
            } else if !by_line(x, y) {
                kept += 1;
            }
        }
        assert!(kept > (SIZE * SIZE / 2) as usize, "{tier}: the frame's other pixels: {kept}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_face_takes_the_environments_shadow_whole() {
    // An upright square facing the camera, lit from the front by its rig, and a wall in front of
    // it whose shadow's edge (the light from the front and above) runs down the square's middle.
    // Drawn as a body, the square splits along that edge, per pixel. Drawn as a face, it takes
    // the shadow whole: one tone over the whole face, the shade where the wall covers its head,
    // the lit tone where it doesn't, never the edge across it.
    let wall = |harness: &mut Harness, edge: f32| {
        let width = 4.0;
        harness.cuboid(Vec3::new(edge - width * 0.5, -1.0, 3.0), Vec3::new(width, 4.0, 0.2))
    };
    let mut tones = Vec::new();
    for edge in [-1.5, 0.0, 1.5] {
        for face in [false, true] {
            let mut harness = Harness::new(desktop());
            harness.sun_toward(Vec3::new(0.0, 0.25, 1.0).normalize());
            let map = harness.lit_face_map();
            let document = if face { face_surface() } else { surface(0.0) };
            let material = harness.material(&document, &[(SDF, &map)]);
            let square = harness.mesh(&upright_square(), material);
            let id = harness.add_mesh(square, Mat4::from_scale(Vec3::splat(0.5)));
            // The rig lights it from the front; its head (the face pass's probe) is its center.
            harness.character(id, CharacterBody::default(), Some(Vec3::ZERO));
            let mut lighting =
                CharacterLighting::unstyled(DirectionalLight { direction: Vec3::NEG_Z, ..harness.sun });
            lighting.gi.head = Some(Vec3::ZERO);
            harness.characters[0].lighting = lighting;
            wall(&mut harness, edge);
            harness.camera = looking(Vec3::new(0.0, 0.0, 2.0), Vec3::ZERO);
            let frame = harness.render();
            frame.dump(&format!("face-{edge}-{face}"));
            let left = frame.at(Vec3::new(-0.3, 0.0, 0.0));
            let right = frame.at(Vec3::new(0.3, 0.0, 0.0));
            tones.push((edge, face, left, right));
            if face {
                let whole = (0..3).all(|c| (left[c] - right[c]).abs() < 0.01);
                assert!(whole, "edge at {edge}: the face takes the shadow whole: {left:?} vs {right:?}");
            }
        }
    }
    let tone = |edge: f32, face: bool| {
        tones.iter().find(|t| t.0 == edge && t.1 == face).map(|t| (t.2, t.3)).expect("rendered")
    };
    // The body splits down the middle where the edge crosses it.
    let (left, right) = tone(0.0, false);
    assert!(is_shaded(left) && is_lit(right), "the body splits: {left:?} | {right:?}");
    // The face is lit with its head in the light, shaded with it covered.
    assert!(is_lit(tone(-1.5, true).0), "uncovered: lit");
    assert!(is_shaded(tone(1.5, true).0), "covered: shade");
}

/// A renderer for a head at the origin, with a low sun and the camera both in front of it, so
/// [`head_wall`] covers the head from the sun, out of the camera's sight.
fn head_stage() -> Harness {
    let mut harness = Harness::new(desktop());
    harness.sun_toward(Vec3::new(0.0, 0.25, 1.0).normalize());
    harness.camera = looking(Vec3::new(0.0, 0.0, 2.0), Vec3::ZERO);
    harness
}

/// A wall between the [`head_stage`]'s sun and the head at the origin.
fn head_wall(harness: &mut Harness) -> InstanceId {
    harness.cuboid(Vec3::new(0.0, -1.0, 3.0), Vec3::new(5.0, 4.0, 0.2))
}

/// An eye square at the origin, half a meter to a side, listed as a character with its head there.
fn add_eye(harness: &mut Harness, body: CharacterBody) -> InstanceId {
    let eye = harness.add(&upright_square(), &eye_surface(), Mat4::from_scale(Vec3::splat(0.25)));
    harness.character(eye, body, Some(Vec3::ZERO));
    eye
}

/// A face square placed by `place`, listed as a character with its head at the origin.
fn add_face(harness: &mut Harness, body: CharacterBody, place: Mat4) -> InstanceId {
    let map = harness.lit_face_map();
    let material = harness.material(&face_surface(), &[(SDF, &map)]);
    let square = harness.mesh(&upright_square(), material);
    let face = harness.add_mesh(square, place);
    harness.character(face, body, Some(Vec3::ZERO));
    face
}

#[test]
#[ignore = "needs a GPU"]
fn eyes_take_the_environments_shadow_with_no_face_in_the_frame() {
    // Eyes read what the face pass writes as a face does (own review RS2-1), so it runs for them
    // alone: a character whose head is body-shaded under a helmet or a mask, or whose face mesh a
    // game hides. Gated on faces, this eye stayed lit under the wall unless some other
    // character's face happened to draw.
    let tone = |covered: bool| {
        let mut harness = head_stage();
        add_eye(&mut harness, CharacterBody::default());
        if covered {
            head_wall(&mut harness);
        }
        let frame = harness.render();
        frame.dump(&format!("eye-alone-{covered}"));
        frame.at(Vec3::ZERO)
    };
    let (open, covered) = (tone(false), tone(true));
    assert!(is_lit(open), "uncovered: lit: {open:?}");
    assert!(is_shaded(covered), "covered: shade: {covered:?}");
}

#[test]
#[ignore = "needs a GPU"]
fn eyes_follow_the_environments_shadow_after_their_face_stops_drawing() {
    // A face and its eye draw together; then the face stops drawing, and the shadow on their head
    // comes or goes. Entries upload only when they change, so what the face pass wrote last stays
    // until something writes it again. As one character (a body that casts, so one entry) the eye
    // would hold it for good if the pass stopped with the face. As two (the default body, an entry
    // each) the face's leaving rewrites the entries, which would light the eye under the wall.
    let body = |shared: bool| {
        if shared { CharacterBody::capsule(Vec3::ZERO, Vec3::ZERO, 0.2) } else { CharacterBody::default() }
    };
    let behind = Mat4::from_scale_rotation_translation(Vec3::splat(0.5), Quat::IDENTITY, Vec3::NEG_Z * 0.1);
    // Enough frames for any cached cascade to take the wall's change.
    let settled = |harness: &mut Harness| {
        for _ in 0..4 {
            harness.render();
        }
        harness.render()
    };
    for shared in [true, false] {
        let mut harness = head_stage();
        let eye = add_eye(&mut harness, body(shared));
        let face = add_face(&mut harness, body(shared), behind);
        let wall = head_wall(&mut harness);
        let tone = harness.render().at(Vec3::ZERO);
        assert!(is_shaded(tone), "one character {shared}, the face draws under the wall: {tone:?}");
        harness.removed.push(face);
        harness.characters.retain(|character| character.id == eye);
        let tone = harness.render().at(Vec3::ZERO);
        assert!(is_shaded(tone), "one character {shared}, the face left: {tone:?}");
        harness.removed.push(wall);
        let tone = settled(&mut harness).at(Vec3::ZERO);
        assert!(is_lit(tone), "one character {shared}, the wall left too: {tone:?}");

        let mut harness = head_stage();
        let eye = add_eye(&mut harness, body(shared));
        let face = add_face(&mut harness, body(shared), behind);
        let tone = harness.render().at(Vec3::ZERO);
        assert!(is_lit(tone), "one character {shared}, the face draws in the open: {tone:?}");
        harness.removed.push(face);
        harness.characters.retain(|character| character.id == eye);
        let tone = harness.render().at(Vec3::ZERO);
        assert!(is_lit(tone), "one character {shared}, the face left: {tone:?}");
        head_wall(&mut harness);
        let tone = settled(&mut harness).at(Vec3::ZERO);
        assert!(is_shaded(tone), "one character {shared}, a wall arrived: {tone:?}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn shadows_with_nothing_casting_leave_the_frame_as_without_them() {
    // Receivers return 1 where nothing occludes them (to an ulp under fast math, M6 S3), so a lit
    // scene draws the same tones with shadows on as with them off: no pixel turns to shade or back.
    // The shaders with shadows are other code, so a split's edge pixel may round a few steps
    // differently.
    let frame = |settings: RenderSettings| {
        let mut harness = Harness::new(settings);
        harness.ground();
        let sphere = harness.add(&sphere(), &surface(0.0), Mat4::from_translation(Vec3::new(1.5, 1.0, -2.0)));
        harness.character(sphere, CharacterBody::default(), None);
        harness.sun_toward(toward(60.0, 30.0));
        harness.camera = looking(Vec3::new(0.0, 2.0, 4.0), Vec3::new(0.5, 0.5, -2.0));
        harness.render()
    };
    let off = frame(RenderSettings::default());
    let on = frame(desktop());
    assert!(!off.stats.shadows.enabled && on.stats.shadows.enabled);
    let (mut differing, mut turned) = (0, 0);
    for y in 0..SIZE as usize {
        for x in 0..SIZE as usize {
            let index = y * SIZE as usize + x;
            let (a, b) = (off.pixels[index], on.pixels[index]);
            differing += usize::from(a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 1));
            let (a, b) = (off.linear(x, y), on.linear(x, y));
            turned += usize::from((is_lit(a) && is_shaded(b)) || (is_shaded(a) && is_lit(b)));
        }
    }
    assert_eq!(turned, 0, "{turned} pixels changed tone");
    assert!(differing <= 4, "{differing} pixels differ by more than a step");
}

#[test]
#[ignore = "needs a GPU"]
fn environment_surfaces_take_every_shadow_tinted() {
    // The environment shader's ground (W4's `cast_shadow` hook) under a box, an environment
    // caster, and a character sphere, which casts its own map on desktop and its capsule on
    // phones: both shadows fall on it, and in them the key light keeps the frame's shadow tint,
    // never black. The tint colors them as time of day sets it.
    let (center, height) = (Vec3::new(-1.0, 0.0, 1.5), 8.0);
    let n_dot_l = toward(45.0, 0.0).y;
    for (name, settings) in [("desktop", desktop()), ("mobile", mobile())] {
        let mut harness = Harness::new(settings);
        let place = Mat4::from_scale(Vec3::new(100.0, 1.0, 100.0));
        harness.add(&ground(), &environment(), place);
        let size = Vec3::new(1.0, 2.0, 1.0);
        harness.add(
            &cuboid(),
            &environment(),
            Mat4::from_scale_rotation_translation(size, Quat::IDENTITY, Vec3::ZERO),
        );
        let at = Vec3::new(0.0, 1.0, 3.0);
        let sphere = harness.add(
            &sphere(),
            &surface(0.0),
            Mat4::from_scale_rotation_translation(Vec3::splat(0.5), Quat::IDENTITY, at),
        );
        harness.character(sphere, CharacterBody::capsule(at, at, 0.5), None);
        harness.sun_toward(toward(45.0, 0.0));
        harness.camera = top_down(center, height);
        for tint in [Vec3::new(0.4, 0.45, 0.65), Vec3::new(0.6, 0.35, 0.3)] {
            harness.shadow_tint = tint;
            let frame = harness.render();
            frame.dump(&format!("environment-{name}-{:.1}", tint.x));
            let shadowed = (tint * ALBEDO).to_array();
            let lit = ((tint + (Vec3::ONE - tint) * n_dot_l) * ALBEDO).to_array();
            let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 0.03);
            // The box's shadow, 2 m toward −X; the sphere's, 1 m toward −X of it (a 45° light).
            for point in [Vec3::new(-1.5, 0.0, 0.0), Vec3::new(-1.0, 0.0, 3.0)] {
                let rgb = frame.at(point);
                assert!(near(rgb, shadowed), "{name}: {point} shows {rgb:?}, not the tinted {shadowed:?}");
            }
            for point in [Vec3::new(-1.5, 0.0, 1.5), Vec3::new(1.5, 0.0, 0.0)] {
                let rgb = frame.at(point);
                assert!(near(rgb, lit), "{name}: {point} shows {rgb:?}, not lit {lit:?}");
            }
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn shadows_hold_still_under_temporal_aa() {
    // A shadowed scene under temporal AA, held still while it converges: the jittered frames
    // sample the same smooth shadow field, so once converged, a frame barely differs from the
    // last.
    let settings = RenderSettings { msaa: Msaa::Off, temporal: true, ..desktop() };
    let mut harness = Harness::new(settings);
    harness.ground();
    harness.cuboid(Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.8, 2.5, 0.8));
    harness.cuboid(Vec3::new(-2.0, 0.0, -6.0), Vec3::new(1.0, 4.0, 1.0));
    let sphere = harness.add(
        &sphere(),
        &surface(0.0),
        Mat4::from_scale_rotation_translation(Vec3::splat(0.5), Quat::IDENTITY, Vec3::new(1.2, 0.5, 0.0)),
    );
    harness.character(
        sphere,
        CharacterBody::capsule(Vec3::new(1.2, 0.5, 0.0), Vec3::new(1.2, 0.5, 0.0), 0.5),
        None,
    );
    harness.sun_toward(toward(35.0, 40.0));
    harness.camera = looking(Vec3::new(1.0, 2.5, 5.0), Vec3::new(0.0, 0.5, -2.0));
    for _ in 0..46 {
        harness.complete();
    }
    let a = harness.render().pixels;
    let b = harness.render().pixels;
    let steps: Vec<u32> =
        a.iter().zip(&b).flat_map(|(a, b)| (0..3).map(move |c| u32::from(a[c].abs_diff(b[c])))).collect();
    let mean = steps.iter().sum::<u32>() as f32 / steps.len() as f32;
    let moving = a.iter().zip(&b).filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 2)).count();
    eprintln!("converged frame-to-frame change: mean {mean:.4} steps, {moving} pixels over 2");
    assert!(mean < 0.06, "mean change {mean} steps");
    assert!(moving < (SIZE * SIZE / 400) as usize, "{moving} pixels change by more than 2 steps");
}

#[test]
#[ignore = "needs a GPU"]
fn an_edited_shadows_wgsl_rebuilds_the_shadow_passes() {
    // Hot reload (M1 A8): `shadows.wgsl` is a program of its own, whose edits rebuild the face
    // pass and every caster built so far on the layouts they had; `frame.wgsl`, which holds the
    // receivers, rebuilds them too. A comment draws the same frame; an edit the pipelines refuse
    // keeps the ones the renderer has.
    let (center, height) = (Vec3::new(-1.45, 0.0, 0.0), 4.0);
    let mut harness = box_scene(desktop(), center, height);
    let character = harness.add(&sphere(), &surface(0.0), Mat4::from_translation(Vec3::new(-3.0, 1.0, 0.0)));
    harness.character(
        character,
        CharacterBody::capsule(Vec3::new(-3.0, 1.0, 0.0), Vec3::new(-3.0, 1.0, 0.0), 1.0),
        Some(Vec3::new(-3.0, 1.5, 0.0)),
    );
    let before = harness.render();
    let comment = |sources: &ShaderSources, file: ShaderFile| {
        let mut edited = sources.clone();
        edited.set(file, format!("{}\n// edited\n", sources.get(file)));
        edited
    };
    let shadows = comment(&ShaderSources::compiled_in(), ShaderFile::Shadows);
    let update = harness.renderer.set_shader_sources(&shadows).expect("a valid edit");
    assert_eq!(
        update,
        ShaderUpdate { programs: 1, pipelines: 3 },
        "the face pass, the quantized meshes' caster and the spot tiles' clear (M5 L16)"
    );
    assert_eq!(harness.render().pixels, before.pixels, "a comment draws the same frame");
    // The receivers live in frame.wgsl: every program with it, the shadow passes', foliage's (M1
    // W6), the ambient passes' (M1 W5), the debug views' (M1 F5), the effects' (M2 E2), the effect
    // meshes' (M5 L5), the ground decals' (M5 L7), the rain's (M6 W6), the water's (M6 W3b), terrain's (M6 W13a),
    // the stateless particles' (M6 N8b), light beams' (M6 V10), the screen-space reflections' march (M6 W10) and
    // froxel fog's (M6 V14a) included.
    let frame = comment(&shadows, ShaderFile::Frame);
    let update = harness.renderer.set_shader_sources(&frame).expect("a valid edit");
    assert_eq!(update.programs, 21);
    assert_eq!(harness.render().pixels, before.pixels);
    // A renamed entry point validates but no pipeline can build from it: refused, and the
    // shadows go on drawing with what the renderer has.
    let mut renamed = frame.clone();
    renamed
        .set(ShaderFile::Shadows, frame.get(ShaderFile::Shadows).replace("fn cs_face_shadow", "fn cs_faces"));
    let error = harness.renderer.set_shader_sources(&renamed).expect_err("no entry point");
    assert!(matches!(error, ShaderError::Pipeline { .. }), "{error}");
    assert_eq!(harness.render().pixels, before.pixels);
}

/// How many pixels of `a` and `b` differ.
fn differing(a: &Frame, b: &Frame) -> usize {
    a.pixels.iter().zip(&b.pixels).filter(|(a, b)| a != b).count()
}

#[test]
#[ignore = "needs a GPU"]
fn a_frame_lost_before_its_passes_run_leaves_no_stale_shadow() {
    // The slab is the only environment caster: the ground and the sphere are characters, whose
    // default bodies cast nothing of their own. A frame that removes it is prepared and lost
    // before its passes run (M1 review RA-001): the frames after still clear its shadow from the
    // cascades, and draw what a renderer that never saw the slab draws.
    let scene = || {
        let mut scene = canopy(desktop());
        let sphere = scene.sphere;
        scene.harness.character(InstanceId(0), CharacterBody::default(), None);
        scene.harness.character(sphere, CharacterBody::default(), None);
        scene
    };
    let mut fresh = scene();
    let slab = fresh.slab;
    fresh.harness.added.retain(|instance| instance.id != slab);
    let expected = fresh.harness.render();
    assert!(expected.lit_at(fresh.probe), "nothing shadows the sphere: {:?}", expected.at(fresh.probe));
    for loss in LOSSES {
        let mut scene = scene();
        let before = scene.harness.render();
        assert!(before.shaded_at(scene.probe), "{loss:?}: the slab's shadow: {:?}", before.at(scene.probe));
        let slab = scene.slab;
        scene.harness.removed.push(slab);
        scene.harness.lose(loss);
        for index in 0..5 {
            let after = scene.harness.render();
            after.dump(&format!("lost-removal-{loss:?}-{index}"));
            let (probe, stats) = (after.at(scene.probe), after.stats.shadows);
            assert_eq!(differing(&after, &expected), 0, "{loss:?}, frame {index}: {probe:?}, {stats:?}");
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_lost_frame_that_moves_the_cascades_has_them_drawn_with_the_next() {
    // Seen from 60 m, the far box's shadow lies in the cached cascades. A frame that steps the
    // key light, or cuts to a camera a meter and a half over, fits every cascade anew and is
    // lost before drawing them (M1 review RA-001): the next frame draws them all, as a renderer
    // new to that light or camera does, rather than sampling a map drawn for the old ones.
    let height = 60.0;
    let stepped = toward(50.0, 20.0);
    let elsewhere = top_down(Vec3::new(-4.5, 0.0, 1.0), height);
    for loss in LOSSES {
        for cut in [false, true] {
            let mut harness = far_box_scene(desktop(), height);
            far_box(&mut harness, height);
            far_box(&mut harness, height);
            if cut {
                (harness.camera, harness.cut) = (elsewhere, true);
            } else {
                harness.sun_toward(stepped);
            }
            harness.lose(loss);
            let frame = harness.render();
            let mut fresh = far_box_scene(desktop(), height);
            (fresh.camera, fresh.sun) = (harness.camera, harness.sun);
            let expected = fresh.render();
            frame.dump(&format!("lost-moved-{loss:?}-{cut}"));
            let what = if cut { "a cut" } else { "a light step" };
            let got = (frame.stats.shadows.cascades_drawn, differing(&frame, &expected));
            assert_eq!(got, (4, 0), "{loss:?}, {what}: (cascades drawn, pixels differing)");
        }
    }
}

/// Shadow settings in range can still ask for more than a device has: a limit is the device's, and
/// the character atlas is several tiles a side. `Renderer::new` says so as an error rather than
/// tripping the device's validation (review REN-003), and turns away only maps it would make.
#[test]
#[ignore = "needs a GPU"]
fn shadow_maps_past_the_devices_limit_are_an_error() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let desc = GpuContextDesc { max_texture_side: Some(4096), ..GpuContextDesc::default() };
    let gpu = GpuContext::new(&instance, &desc, None).expect("device");
    assert_eq!(gpu.device().limits().max_texture_dimension_2d, 4096);
    let make = |shadows| {
        let settings = RenderSettings { shadows: Some(shadows), ..RenderSettings::default() };
        Renderer::new(&gpu, FORMAT, settings)
    };
    let shadows = ShadowSettings::default();
    let refused = |settings: ShadowSettings, what: &str, expected: (u32, u32)| match make(settings) {
        Err(RenderError::ShadowMapTooLarge { width, height, limit: 4096, .. }) => {
            assert_eq!((width, height), expected, "{what}");
        }
        Err(other) => panic!("{what}: {other}"),
        Ok(_) => panic!("{what}: made"),
    };

    // Tiles of 2048 make an atlas of 8192 × 4096, and of 1024 one that just fits.
    refused(ShadowSettings { character_resolution: 2048, ..shadows }, "the atlas", (8192, 4096));
    make(ShadowSettings { character_resolution: 1024, ..shadows }).expect("an atlas of 4096 × 2048");
    // Off, it asks for nothing, whatever its tiles.
    let unused = ShadowSettings { character_shadow: false, character_resolution: 4096, ..shadows };
    make(unused).expect("no atlas");
    // Cascades take one texture a side.
    refused(ShadowSettings { resolution: 8192, ..shadows }, "the cascades", (8192, 8192));
    make(ShadowSettings { resolution: 4096, ..shadows }).expect("cascades of 4096");

    // What's out of range on any device comes back as an error too, from a renderer made directly.
    let no_cascades = make(ShadowSettings { cascades: 0, ..shadows });
    assert!(matches!(no_cascades, Err(RenderError::InvalidSettings { field: "shadows.cascades", .. })));
}

// Characters shadowing each other (M5 L12). A card facing +Z at the origin is the receiver, lit by
// a sun low behind the camera; the casters stand between them, behind the camera and out of its
// sight, so only their shadows show on the card.

/// The camera on the card, between it and the casters.
fn party_stage(settings: RenderSettings) -> Harness {
    let mut harness = Harness::new(settings);
    harness.sun_toward(Vec3::new(0.0, 0.2, 1.0).normalize());
    harness.camera = looking(Vec3::new(0.0, 0.0, 2.0), Vec3::ZERO);
    harness
}

/// The receiving card, 2 m a side, drawn with `document` and listed as a character with a body.
fn party_card(harness: &mut Harness, document: &AnimeCharacterMaterial) -> InstanceId {
    let card = harness.add(&upright_square(), document, Mat4::IDENTITY);
    let body = CharacterBody::capsule(Vec3::new(0.0, -0.5, 0.0), Vec3::new(0.0, 0.5, 0.0), 0.7);
    harness.character(card, body, None);
    card
}

/// A caster: a slab a meter wide and 2 m tall, centred `x` across and `z` toward the light, listed
/// as a character with its own body.
fn party_slab(harness: &mut Harness, x: f32, z: f32) -> InstanceId {
    let slab = harness.cuboid(Vec3::new(x, -1.0, z), Vec3::new(1.0, 2.0, 0.1));
    let body = CharacterBody::capsule(Vec3::new(x, -0.5, z), Vec3::new(x, 0.5, z), 0.6);
    harness.character(slab, body, None);
    slab
}

/// `settings` with characters receiving up to `others` other characters' shadows.
fn receiving(settings: RenderSettings, others: u32) -> RenderSettings {
    let shadows = settings.shadows.map(|shadows| ShadowSettings { others, ..shadows });
    RenderSettings { shadows, ..settings }
}

/// `settings` with characters reading at most `received_maps` of the shadows they receive from the
/// casters' maps, the rest from their capsules (M6 P1).
fn reading_maps(settings: RenderSettings, received_maps: u32) -> RenderSettings {
    let shadows = settings.shadows.map(|shadows| ShadowSettings { received_maps, ..shadows });
    RenderSettings { shadows, ..settings }
}

#[test]
#[ignore = "needs a GPU"]
fn a_character_darkens_another_only_where_it_stands_between_it_and_the_light() {
    // A slab 3 m toward the light over the card's left half: the left half takes its shadow, in
    // the shade tone, from its tile on desktop and its capsule on phones, and the right half stays
    // lit. With no other characters received, or the slab off to the side, the card is lit
    // throughout, byte for byte as a character alone.
    let (left, right) = (Vec3::new(-0.45, 0.0, 0.0), Vec3::new(0.45, 0.0, 0.0));
    for (name, settings, maps, capsules) in [("desktop", desktop(), 2, 0), ("mobile", mobile(), 0, 2)] {
        let frame_reading = |others: u32, maps: u32, slab: Option<f32>| {
            let mut harness = party_stage(reading_maps(receiving(settings, others), maps));
            party_card(&mut harness, &surface(0.0));
            if let Some(x) = slab {
                party_slab(&mut harness, x, 3.0);
            }
            harness.render()
        };
        let frame = |others: u32, slab: Option<f32>| frame_reading(others, 4, slab);
        let cast = frame(4, Some(-0.5));
        cast.dump(&format!("party-cast-{name}"));
        assert!(cast.shaded_at(left), "{name}: the slab's shadow: {:?}", cast.at(left));
        assert!(cast.lit_at(right), "{name}: lit beside it: {:?}", cast.at(right));
        let stats = cast.stats.shadows;
        assert_eq!((stats.character_maps, stats.capsules), (maps, capsules));
        // The card takes the slab's; the slab's sphere reaches past the card's, so it takes the
        // card's too, a lookup that finds the card behind it and reads 1.
        let received = (stats.received_from_maps, stats.received_from_capsules);
        let taken = if maps > 0 { received.0 } else { received.1 };
        assert!((1..=2).contains(&taken) && received.0 + received.1 == taken, "{name}: {received:?}");
        // Read past the cap (M6 P1), the slab's map gives way to its capsule, packed past those that
        // cast: the card takes its shadow all the same, and on phones, which read capsules alone,
        // nothing changes.
        let past = frame_reading(4, 0, Some(-0.5));
        let stats = past.stats.shadows;
        assert_eq!((stats.received_from_maps, stats.received_from_capsules), (0, received.0 + received.1));
        assert!(past.shaded_at(left), "{name}: the slab's capsule's shadow: {:?}", past.at(left));
        assert!(past.lit_at(right), "{name}: lit beside it, past the cap: {:?}", past.at(right));
        assert_eq!(past.pixels == cast.pixels, maps == 0, "{name}: only a map read past the cap changes");

        let alone = frame(4, None);
        assert!(alone.lit_at(left) && alone.lit_at(right), "{name}: alone, lit");
        assert_eq!(
            (alone.stats.shadows.received_from_maps, alone.stats.shadows.received_from_capsules),
            (0, 0)
        );
        for (what, other) in
            [("none received", frame(0, Some(-0.5))), ("the slab aside", frame(4, Some(-6.0)))]
        {
            let stats = other.stats.shadows;
            assert_eq!((stats.received_from_maps, stats.received_from_capsules), (0, 0), "{name}: {what}");
            assert!(other.pixels == alone.pixels, "{name}: {what} draws as a character alone");
        }
        let own_alone = frame(0, None);
        assert!(own_alone.pixels == alone.pixels, "{name}: a character alone draws as before");
    }
}

/// The card map of [`floating_card`]: white, its left half (u below ½) clear.
fn half_clear(harness: &Harness) -> GpuTexture {
    let texels: Vec<[u16; 4]> = (0..16 * 16)
        .map(|i| {
            let alpha = if i % 16 < 8 { 0.0 } else { 1.0 };
            [1.0, 1.0, 1.0, alpha].map(|c: f32| f16::from_f32(c).to_bits())
        })
        .collect();
    let desc = TextureDesc {
        format: TextureFormat::Rgba16Float,
        width: 16,
        height: 16,
        mip_level_count: 1,
        swizzle: Swizzle::IDENTITY,
    };
    let bytes: &[u8] = bytemuck::cast_slice(&texels);
    GpuTexture::upload(&harness.gpu, &Texture { desc, levels: vec![bytes] }, "card").expect("texture")
}

/// How [`floating_card`] lists its card.
#[derive(Clone)]
enum Listed {
    /// A plain instance, casting into the cascades.
    Plain,
    /// A character with a body, `drive`n and at `opacity`, casting into its own tile (boxed: a drive
    /// holds its expression binds, M6 A21).
    Character(Box<MaterialDrive>, f32),
}

/// A card a meter square floating 1 m over a ground drawn with `ground` at the origin under a sun
/// from 45° above +X, so its shadow falls a meter toward −X, seen from above; drawn with `document`
/// over [`half_clear`], and listed as `listed` says.
fn floating_card(
    document: &AnimeCharacterMaterial,
    listed: Listed,
    ground_surface: &AnimeCharacterMaterial,
) -> Frame {
    const MAP: &str = "2b7c1d9e-4f3a-4e8b-9c6d-5a1f0e2d3c4b";
    let mut harness = Harness::new(desktop());
    harness.add(&ground(), ground_surface, Mat4::from_scale(Vec3::new(100.0, 1.0, 100.0)));
    let map = half_clear(&harness);
    let document = AnimeCharacterMaterial { base_color_map: Some(id(MAP)), ..document.clone() };
    let material = harness.material(&document, &[(MAP, &map)]);
    let mesh = harness.mesh(&ground(), material);
    let place = Mat4::from_scale_rotation_translation(Vec3::new(0.5, 1.0, 0.5), Quat::IDENTITY, Vec3::Y);
    let card = harness.add_mesh(mesh, place);
    if let Listed::Character(drive, opacity) = listed {
        let body = CharacterBody::capsule(Vec3::new(-0.2, 1.0, 0.0), Vec3::new(0.2, 1.0, 0.0), 0.4);
        harness.character(card, body, None);
        harness.characters[0].drive = *drive;
        harness.characters[0].opacity = opacity;
    }
    harness.sun_toward(toward(45.0, 0.0));
    harness.camera = top_down(Vec3::new(-1.0, 0.0, 0.0), 5.0);
    harness.render()
}

#[test]
#[ignore = "needs a GPU"]
fn a_masked_card_casts_its_cutout() {
    // The card's left half is clear. Alpha-tested, it casts only its right half's shadow, into its
    // character's tile and, as a plain instance, into the cascades; opaque, it casts both halves.
    let (kept, cut) = (Vec3::new(-0.75, 0.0, 0.0), Vec3::new(-1.25, 0.0, 0.0));
    let masked = AnimeCharacterMaterial { alpha: AlphaMode::Mask { cutoff: 0.5 }, ..surface(0.0) };
    for listed in [Listed::Character(Box::new(MaterialDrive::NONE), 1.0), Listed::Plain] {
        let character = matches!(listed, Listed::Character(..));
        let frame = floating_card(&masked, listed.clone(), &surface(-0.95));
        frame.dump(&format!("masked-card-{character}"));
        assert!(frame.shaded_at(kept), "{character}: the kept half's shadow: {:?}", frame.at(kept));
        assert!(frame.lit_at(cut), "{character}: none of the clear half: {:?}", frame.at(cut));
        let opaque = floating_card(&surface(0.0), listed, &surface(-0.95));
        assert!(opaque.shaded_at(kept) && opaque.shaded_at(cut), "{character}: opaque, the whole card's");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_dissolving_or_see_through_character_casts_through_its_cut() {
    // The opaque card (its map's clear half counts only with a cutoff) over a softly split ground,
    // whose tone follows the light reaching it: its shadow lightens as it dissolves and as its
    // region draws a share of its pixels, and none is left when it's dissolved or faded all the
    // way. A proximity fade partway leaves its shadow whole.
    let soft =
        AnimeCharacterMaterial { light_split: LightSplit { threshold: 0.0, softness: 2.0 }, ..surface(0.0) };
    let shadow = |document: &AnimeCharacterMaterial, dissolve: f32, opacity: f32| {
        let drive = MaterialDrive { dissolve, ..MaterialDrive::NONE };
        let frame = floating_card(document, Listed::Character(Box::new(drive), opacity), &soft);
        frame.dump(&format!("cut-card-{dissolve}-{opacity}"));
        let center = frame.pixel_of(Vec3::new(-1.0, 0.0, 0.0)).expect("in view");
        let reach = frame.pixel_of(Vec3::new(-0.6, 0.0, 0.0)).expect("in view").0 - center.0;
        let (mut sum, mut n) = (0.0, 0.0);
        for y in center.1 - reach..center.1 + reach {
            for x in center.0 - reach..center.0 + reach {
                sum += frame.linear(x, y)[0];
                n += 1.0;
            }
        }
        (frame.pixels, sum / n)
    };
    let (lit_pixels, lit) = shadow(&surface(0.0), 1.0, 1.0);
    let darkness = |document: &AnimeCharacterMaterial, dissolve: f32, opacity: f32| {
        let (pixels, tone) = shadow(document, dissolve, opacity);
        (pixels, lit - tone)
    };
    let (_, whole) = darkness(&surface(0.0), 0.0, 1.0);
    let (_, dissolving) = darkness(&surface(0.0), 0.5, 1.0);
    let mut half_drawn = surface(0.0);
    half_drawn.regions[0].opacity = 0.5;
    let (_, see_through) = darkness(&half_drawn, 0.0, 1.0);
    let (_, fading) = darkness(&surface(0.0), 0.0, 0.5);
    let (faded, _) = darkness(&surface(0.0), 0.0, 0.0);
    eprintln!("lit {lit}: darkened by whole {whole}, dissolving {dissolving}, see-through {see_through}");
    assert!(whole > 0.2, "the whole card's shadow: {whole}");
    for (what, part) in [("dissolving", dissolving), ("see-through", see_through)] {
        assert!(part > whole * 0.15 && part < whole * 0.85, "{what}: through its cut: {part} of {whole}");
    }
    assert_eq!(fading, whole, "a proximity fade leaves the shadow whole");
    assert!(faded == lit_pixels, "faded all the way as dissolved all the way: no shadow");
}

#[test]
#[ignore = "needs a GPU"]
fn a_receivers_casters_trade_its_slot_without_a_pop() {
    // One slot, two slabs: one 3 m toward the light over the card's left half, the other over its
    // right half walking from 3.7 m to 2.3 m in centimetre steps, past it. The walker takes the
    // slot from the other as it comes nearer along the light, the halves' shadows trading through
    // a fade on a softly split card: no frame moves either half's tone by more than a fade's step.
    let soft =
        AnimeCharacterMaterial { light_split: LightSplit { threshold: 0.0, softness: 1.0 }, ..surface(0.0) };
    let mut harness = party_stage(receiving(desktop(), 1));
    party_card(&mut harness, &soft);
    party_slab(&mut harness, -0.5, 3.0);
    let material = harness.material(&surface(-0.2), &[]);
    let slab = harness.mesh(&cuboid(), material);
    let walker = InstanceId(1000);
    let half = |frame: &Frame, x: f32| {
        let (mut sum, mut n) = (0.0, 0);
        for step in 0..9 {
            for y in [-0.4, 0.0, 0.4] {
                sum += frame.at(Vec3::new(x + (step as f32 - 4.0) * 0.04, y, 0.0))[0];
                n += 1;
            }
        }
        sum / n as f32
    };
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for step in 0..=140 {
        let z = 3.7 - step as f32 * 0.01;
        let at = Vec3::new(0.5, -1.0, z);
        let transform = Mat4::from_scale_rotation_translation(Vec3::new(1.0, 2.0, 0.1), Quat::IDENTITY, at);
        harness.added.push(MeshInstance { id: walker, mesh: slab, transform });
        let body = CharacterBody::capsule(Vec3::new(0.5, -0.5, z), Vec3::new(0.5, 0.5, z), 0.6);
        harness.character(walker, body, None);
        let frame = harness.render();
        left.push(half(&frame, -0.45));
        right.push(half(&frame, 0.45));
    }
    let (first, last) = (0, left.len() - 1);
    let range = (left[last] - left[first]).abs().max((right[last] - right[first]).abs());
    eprintln!("left {} to {}, right {} to {}", left[first], left[last], right[first], right[last]);
    assert!(left[last] > left[first] + 0.1, "the left half comes out of shadow: {left:?}");
    assert!(right[last] + 0.1 < right[first], "the right half goes into it: {right:?}");
    for tones in [&left, &right] {
        let most = tones.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(0.0, f32::max);
        assert!(most < 0.2 * range, "a step of {most} in a trade of {range}: {tones:?}");
    }
}
