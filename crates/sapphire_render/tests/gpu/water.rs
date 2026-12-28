//! The water surface's tests that need a GPU (M6 W3b): its depth bands and alpha match the CPU model
//! (`sapphire_assets::material::band_color` and `depth_alpha`) within 0.02, its foam lies along the shore and
//! nowhere past its width, its sparkles' light holds within 1% as the view turns by a quarter of a pixel, its
//! underside draws only from below, a renderer without water builds no water pipeline (and one that declared
//! water builds nothing when a body comes), a body draws on every shipped tier, and where the main pass loads the
//! scene prepass's depth (M6 F5) it draws in the fog cards' pass, the same as with the main pass's own, and an
//! opaque wall standing in it meets the water where the scene's depth says, within 0.03 of the model. And its
//! waves (M6 H1a): `waves.wgsl` moves a point and slopes the surface as the CPU's twin does
//! (`sapphire_look::water::ResolvedWaves`), within 1e-3 m and 1e-3 of slope, and a calm sea draws a wavy body as
//! one without waves, to the byte, where a storm moves it. And the sea's grid (M6 H1b): each ring's outer edge lies
//! on the next ring's coarser edge as drawn, bit for bit at rest and in a storm (no crack), and a grazing view of an
//! opaque sea leaves no background pixel below its horizon; the grid moves as the twin does near the eye, the
//! stitched border vertices among them, within 1e-3 m, and lies at rest past its fade; a lake builds no grid
//! pipeline, a declared sea builds nothing at its upload, and a sea draws its rings and skirt on every shipped tier,
//! Mobile-Low's summing no wave. And running water (M6 H3b): a body whose info texture holds a fast current over a
//! shallow bed near the shore foams there and its foam rides with the clock, a fall draws its bands only where the
//! water runs, and the same body drawn still, or with no current, draws as still water to the byte. And rain on
//! water (M6 H6): the rain's rings bend open water and none under the shelter map's roof, which draws as a dry
//! frame to the byte; Mobile-Low rings none; a dry frame draws as one with the rings and whitecaps off, to the byte,
//! as does a sea's share up to half; a storm's share greys and darkens the bands as the CPU says, and breaks
//! whitecaps on its waves' crests. And ring events at points (M6 W5): a ring bends the water about where it
//! started and nowhere past its crest, a wake's ring less ahead of its swimmer than behind, the tier's most are drawn
//! and the rest counted, and no event draws as a renderer that compiles them out; and a swimmer's back just under
//! the surface takes no contact foam, while what stands through the surface keeps its line. And the characters'
//! planar reflection (M6 W11): on Mobile-High a character over the water shows in it where its mirror image lies
//! and nowhere else; Desktop-High draws the same with it on or off, and with no water or no character Mobile-High's
//! mirror makes nothing and draws as off. And froxel fog over water (M6 V14b): a lake's pixel takes the air's light
//! down to its surface, from a lamp above it, and none from a lamp below it that lights the bed where no water is.
//! And the sun's caustics (M6 H4), in `water/caustics.rs`. Run with
//! `cargo test -p sapphire_render --test gpu water:: -- --ignored --test-threads=1`.
//!
//! Post shows linear values as they are; the sky, the hemisphere and the key are set per test so a pixel holds
//! only the light the test reads.

mod caustics;

use std::sync::Arc;

use crate::{look_tiers::passthrough, srgb_to_linear};
use glam::{Mat4, Vec2, Vec3};
use sapphire_assets::material::{
    AlphaMode, AnimeCharacterMaterial, CharacterRegion, DepthBands, DetailNormal, EnvironmentMaterial, Foam,
    GerstnerWave, LightSplit, Material, MaterialDocument, Outline, Rim, Ripples, Sparkles, WaterMaterial,
    Waves, band_color, depth_alpha,
};
use sapphire_assets::mesh::{
    MaterialSlot, Mesh, PositionFormat, Submesh, VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags,
};
use sapphire_assets::texture::Swizzle;
use sapphire_look::water::{MAX_WAVES, ResolvedWaves, SeaState, ShoreMap, ShoreTrain};
use sapphire_look::{Celestial, Precipitation, PrecipitationKind};
use sapphire_render::graph::{FrameGraph, GraphExecutor};
use sapphire_render::precipitation::encode_height;
use sapphire_render::quality::{TierId, TierTable};
use sapphire_render::water::storm_share;
use sapphire_render::{
    AmbientLight, CameraData, CharacterBody, CharacterFace, CharacterInstance, CharacterLighting,
    DirectionalLight, Fog, FramePacket, FramePacketRing, FroxelAir, HeightFog, InstanceId, LightKind,
    LocalLight, MainDepth, MaterialDrive, MaterialHandle, MeshInstance, Msaa, PipelineInventory, PostEffects,
    PostParams, PrecipitationFrame, PrecipitationSettings, RenderSettings, RenderStats, Renderer, RingEvent,
    ScreenReflections, ShaderFile, ShaderSources, ShelterMap, SkyGradient, Underwater, VfxBend,
    VfxDistortion, ViewData, WaterFall, WaterFalls, WaterHandle, WaterInfo, WaterLook, WaterSettings,
    WaterSurface, Weather,
};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};
use sapphire_zone::water::drawn::{INLAND, InfoTexel, OPEN_SEA, read, texel};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub(super) const SIDE: u32 = 128;
pub(super) const FOV: f32 = 0.9;
/// The lake's half side, metres: a square of four strips one metre wide, each its own depth and shore.
pub(super) const HALF: f32 = 2.0;

/// No MSAA or temporal AA: a single frame shows all of it.
pub(super) fn settings() -> RenderSettings {
    RenderSettings { msaa: Msaa::Off, ..RenderSettings::default() }
}

/// A flat, still water material: no ripples, no reflection, no sparkles and no foam, so what's drawn is the band
/// times its alpha.
pub(super) fn still() -> WaterMaterial {
    WaterMaterial {
        ripple_strength: 0.0,
        reflection: 0.0,
        foam: Foam { width: 0.0, ..Foam::default() },
        sparkles: Sparkles { intensity: 0.0, ..Sparkles::default() },
        ..WaterMaterial::default()
    }
}

/// A UV sphere of `radius` about the origin, its normals outward.
fn ball(radius: f32) -> (Vec<Vertex>, Vec<u32>) {
    const RINGS: u32 = 24;
    const SEGMENTS: u32 = 32;
    let mut vertices = Vec::new();
    for ring in 0..=RINGS {
        let theta = std::f32::consts::PI * ring as f32 / RINGS as f32;
        for segment in 0..=SEGMENTS {
            let phi = std::f32::consts::TAU * segment as f32 / SEGMENTS as f32;
            let n = Vec3::new(theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin());
            vertices.push(Vertex {
                position: (n * radius).to_array(),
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

/// The lake's mesh: a square `HALF` metres from its middle to each side at height 0, cut into `cuts` squares a
/// side, counter-clockwise from above; and its info texture, a texel a metre, whose columns (along x) hold
/// `strips`: the depth in tenths of a metre, and the shore distance in quarters of one about 128.
pub(super) struct Lake {
    vertices: Vec<[f32; 5]>,
    pub(super) indices: Vec<u32>,
    texels: Vec<InfoTexel>,
    /// Its info texture's flow scale: 0, still water, unless [`Lake::running`] gives it a current.
    flow_scale: f32,
    /// Its surface's height: 0 but where [`Self::at_height`] moved it.
    height: f32,
    /// Where [`Lake::standing`] stood it up as a fall's face, its plane's z.
    at_z: Option<f32>,
    /// Where [`Lake::moved`] moved it: its middle.
    offset: Vec3,
}

impl Lake {
    pub(super) fn new(strips: [(u8, u8); 4], cuts: u32) -> Self {
        let mut vertices = Vec::new();
        for j in 0..=cuts {
            for i in 0..=cuts {
                let (u, v) = (i as f32 / cuts as f32, j as f32 / cuts as f32);
                vertices.push([-HALF + 2.0 * HALF * u, 0.0, -HALF + 2.0 * HALF * v, u, v]);
            }
        }
        let mut indices = Vec::new();
        let at = |i: u32, j: u32| j * (cuts + 1) + i;
        for j in 0..cuts {
            for i in 0..cuts {
                // Counter-clockwise seen from above (+y), x to the right and z toward the viewer.
                let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                indices.extend([a, d, c, a, c, b]);
            }
        }
        let side = (2.0 * HALF) as usize;
        let texels = (0..side * side).map(|index| {
            let (depth, shore) = strips[index % side];
            texel(f32::from(depth) * 0.1, (f32::from(shore) - 128.0) * 0.25, [0.0; 2])
        });
        Self {
            vertices,
            indices,
            texels: texels.collect(),
            flow_scale: 0.0,
            height: 0.0,
            at_z: None,
            offset: Vec3::ZERO,
        }
    }

    /// The same flat square moved by `by` (M6 W11): beside another, or at another height.
    pub(super) fn moved(mut self, by: Vec3) -> Self {
        for vertex in &mut self.vertices {
            vertex[0] += by.x;
            vertex[1] += by.y;
            vertex[2] += by.z;
        }
        self.offset += by;
        self
    }

    /// The same water running along +z at `speed` metres a second, every texel (M6 H3b).
    pub(super) fn running(mut self, speed: f32) -> Self {
        for held in &mut self.texels {
            let [depth, shore, ..] = read(*held);
            *held = texel(depth, shore, [0.0, speed]);
        }
        self.flow_scale = speed;
        self
    }

    /// The same lake with its surface at `height`.
    pub(super) fn at_height(mut self, height: f32) -> Self {
        for vertex in &mut self.vertices {
            vertex[1] = height;
        }
        self.height = height;
        self
    }

    pub(super) fn surface(&self) -> WaterSurface<'_> {
        let side = (2.0 * HALF) as u32;
        WaterSurface {
            vertices: &self.vertices,
            indices: &self.indices,
            bounds: match self.at_z {
                Some(z) => (Vec3::new(-HALF, -HALF, z), Vec3::new(HALF, HALF, z)),
                None => (
                    self.offset + Vec3::new(-HALF, self.height, -HALF),
                    self.offset + Vec3::new(HALF, self.height, HALF),
                ),
            },
            info: WaterInfo {
                origin: [self.offset.x - HALF, self.offset.z - HALF],
                texel: 1.0,
                width: side,
                height: side,
                texels: &self.texels,
                flow_scale: self.flow_scale,
            },
        }
    }

    /// The same square stood up as a fall's face at `z`, facing +z (toward the viewer): turned a quarter about x, so
    /// its −z edge is its top, `HALF` above 0, and its winding faces the viewer.
    fn standing(mut self, z: f32) -> Self {
        for vertex in &mut self.vertices {
            let [x, _, depth, u, v] = *vertex;
            *vertex = [x, -depth, z, u, v];
        }
        self.at_z = Some(z);
        self
    }

    /// The middle of strip `index`, on the surface.
    pub(super) fn strip(index: usize) -> Vec3 {
        Vec3::new(-HALF + 0.5 + index as f32, 0.0, 0.0)
    }
}

/// Deep everywhere, far from any shore.
pub(super) const OPEN: [(u8, u8); 4] = [(40, 200); 4];

#[derive(Clone, Copy)]
pub(super) struct Light {
    /// The hemisphere's colour, sky and ground alike.
    pub(super) ambient: f32,
    pub(super) sky: Vec3,
    pub(super) key: f32,
    pub(super) key_direction: Vec3,
}

/// The hemisphere at 1 and nothing else: what's drawn is the band times its alpha.
pub(super) const AMBIENT: Light =
    Light { ambient: 1.0, sky: Vec3::ZERO, key: 0.0, key_direction: Vec3::NEG_Y };

pub(super) struct Frame {
    pub(super) pixels: Vec<[u8; 4]>,
    pub(super) camera: CameraData,
    pub(super) stats: RenderStats,
}

impl Frame {
    pub(super) fn at(&self, point: Vec3) -> Vec3 {
        let ndc = (self.camera.proj * self.camera.view).project_point3(point);
        let (x, y) = ((ndc.x + 1.0) * 0.5 * SIDE as f32, (1.0 - ndc.y) * 0.5 * SIDE as f32);
        let pixel = self.pixels[(y as u32 * SIDE + x as u32) as usize];
        Vec3::new(srgb_to_linear(pixel[0]), srgb_to_linear(pixel[1]), srgb_to_linear(pixel[2]))
    }

    /// The frame's light: every pixel's channels, linear, summed.
    fn light(&self) -> f64 {
        let channels = self.pixels.iter().flat_map(|pixel| pixel[..3].iter().copied());
        channels.map(|value| f64::from(srgb_to_linear(value))).sum()
    }

    /// Pixels with anything drawn.
    pub(super) fn covered(&self) -> usize {
        self.pixels.iter().filter(|pixel| pixel[..3].iter().any(|&value| value > 2)).count()
    }
}

/// What a test adds to a frame's packet (`Harness::fill`).
pub(super) type Fill = fn(&mut FramePacket);

pub(super) struct Harness {
    pub(super) gpu: Arc<GpuContext>,
    pub(super) renderer: Renderer,
    graph: GraphExecutor,
    packets: FramePacketRing,
    target: wgpu::Texture,
    pub(super) camera: CameraData,
    light: Light,
    time: f64,
    /// The sea's share (M6 H1a): calm unless a test raises it.
    sea: f32,
    /// Every body drawn still (M6 H3b).
    still_water: bool,
    /// The water the camera is in (M6 W4): none unless a test puts it under.
    underwater: Option<Underwater>,
    /// The fog over the frame (M6 H4): none unless a test lays some.
    fog: Fog,
    /// How far into the night the frame is (M6 H4): day unless a test says.
    day_night: f32,
    /// The sun and the moon in the sky (M6 H4): the sun overhead unless a test sets it.
    celestial: Celestial,
    /// The screen effects (M6 H4): none unless a test asks.
    effects: PostEffects,
    /// A bend over the frame (M6 H4): none unless a test lays one.
    bend: Option<VfxDistortion>,
    /// What falls and the shelter over it (M6 H6): dry unless a test rains.
    precipitation: PrecipitationFrame,
    /// The weather's wetness inputs (M5 L4): dry unless a test wets the frame.
    weather: Weather,
    /// Rings spreading from points (M6 W5): none unless a test marks the water.
    ring_events: Vec<RingEvent>,
    /// The characters listed each frame (M6 W11): none unless a test stands one.
    characters: Vec<CharacterInstance>,
    /// Opaque instances added with the next frame.
    added: Vec<MeshInstance>,
    /// What a test adds to each frame's packet last (M6 V14b: fog and froxel fog, lamps).
    pub(super) fill: Fill,
    /// The opaque instances added so far, the next one's ID.
    instances: u64,
}

impl Harness {
    pub(super) fn new(settings: RenderSettings, light: Light) -> Self {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
        Self::on(gpu, settings, light)
    }

    pub(super) fn on(gpu: Arc<GpuContext>, settings: RenderSettings, light: Light) -> Self {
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
            gpu,
            renderer,
            graph: GraphExecutor::new(),
            packets: FramePacketRing::new(),
            target,
            // Straight down over the lake's middle, x to the right.
            camera: CameraData::look_at(Vec3::new(0.0, 6.0, 0.0), Vec3::ZERO, Vec3::NEG_Z, FOV, 1.0, 0.05),
            light,
            time: 0.0,
            sea: 0.0,
            still_water: false,
            underwater: None,
            fog: Fog::default(),
            day_night: 0.0,
            celestial: Celestial::default(),
            effects: PostEffects::default(),
            bend: None,
            precipitation: PrecipitationFrame::default(),
            weather: Weather::DRY,
            ring_events: Vec::new(),
            characters: Vec::new(),
            added: Vec::new(),
            fill: |_| {},
            instances: 0,
        }
    }

    pub(super) fn material<D: MaterialDocument>(&mut self, document: &D) -> MaterialHandle {
        let swizzles = vec![Swizzle::IDENTITY; document.textures().len()];
        let bytes = Material::from_document(document, &swizzles).expect("valid").to_cooked().expect("cook");
        self.renderer.upload_material(Material::read(&bytes).expect("read"), |_| None).expect("upload")
    }

    fn lake(&mut self, lake: &Lake, material: Option<MaterialHandle>) -> WaterHandle {
        let look =
            WaterLook { material, probe: None, shore_margin: 0.0, shown: true, ..WaterLook::default() };
        self.body(lake, look)
    }

    /// `lake` uploaded as a body drawn with `look`: frozen, say (M6 V6, the `ice::` family).
    pub(super) fn body(&mut self, lake: &Lake, look: WaterLook) -> WaterHandle {
        self.renderer.upload_water(lake.surface(), look).expect("a body")
    }

    fn draw(&mut self) {
        self.draw_reading(None);
    }

    /// A frame, copying the scene prepass's depth into `depth` where it's given (rows top to bottom, a `f32` a
    /// pixel).
    fn draw_reading(&mut self, depth: Option<&wgpu::Buffer>) {
        let scope = self.gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        let packet = self.packets.begin();
        packet.views.push(ViewData::new(self.camera));
        packet.sun = DirectionalLight {
            direction: self.light.key_direction,
            color: Vec3::ONE,
            intensity: self.light.key,
        };
        packet.sky = SkyGradient { zenith: self.light.sky, horizon: self.light.sky, ground: self.light.sky };
        let ambient = Vec3::splat(self.light.ambient);
        packet.ambient = AmbientLight { sky: ambient, ground: ambient, intensity: 1.0 };
        packet.time_seconds = self.time;
        packet.sea = self.sea;
        packet.still_water = self.still_water;
        packet.underwater = self.underwater;
        packet.fog = self.fog;
        packet.celestial = self.celestial;
        packet.precipitation = self.precipitation.clone();
        packet.weather = self.weather;
        packet.ring_events.clone_from(&self.ring_events);
        packet.characters.extend_from_slice(&self.characters);
        packet.post = PostParams { effects: self.effects, ..passthrough() };
        packet.day_night = self.day_night;
        packet.vfx.distortions.extend(self.bend);
        packet.instances.changed.append(&mut self.added);
        (self.fill)(packet);
        self.renderer.prepare(&self.gpu, self.packets.current());
        let view = self.target.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        let targets = self.renderer.record(&mut graph, target).expect("a view and a target");
        if let Some(buffer) = depth {
            let texture = targets.depth;
            graph.add_pass("read back depth").side_effect().read(texture).record(move |ctx| {
                let texture = ctx.texture(texture);
                ctx.encoder.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        aspect: wgpu::TextureAspect::DepthOnly,
                        ..texture.as_image_copy()
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(SIDE * 4),
                            rows_per_image: Some(SIDE),
                        },
                    },
                    texture.size(),
                );
            });
        }
        self.graph.execute(&self.gpu, graph).expect("a valid graph");
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
    }

    pub(super) fn settle(&mut self, frames: u32) -> Frame {
        for _ in 0..frames {
            self.draw();
        }
        Frame { pixels: self.read_back(), camera: self.camera, stats: self.renderer.stats() }
    }

    /// One more frame, with the scene prepass's depth read back: each pixel's, rows top to bottom.
    pub(super) fn settle_reading_depth(&mut self) -> (Frame, Vec<f32>) {
        const _: () = assert!((SIDE * 4).is_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT));
        let buffer = self.gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(SIDE * SIDE * 4),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.draw_reading(Some(&buffer));
        let frame = Frame { pixels: self.read_back(), camera: self.camera, stats: self.renderer.stats() };
        buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        self.gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let depth = {
            let mapped = buffer.get_mapped_range(..).expect("mapped");
            mapped.as_chunks::<4>().0.iter().map(|&bytes| f32::from_le_bytes(bytes)).collect()
        };
        buffer.unmap();
        (frame, depth)
    }

    /// Stands a character at `center`: a ball of `radius`, flat `rgb` without rim or outline, listed with a body
    /// from its bottom to its top (M6 W11).
    fn character(&mut self, center: Vec3, radius: f32, rgb: Vec3) {
        let document = AnimeCharacterMaterial {
            base_color: rgb.extend(1.0).to_array(),
            light_split: LightSplit { threshold: 0.0, softness: 0.02 },
            regions: vec![CharacterRegion { shade_color: [1.0; 3], ..CharacterRegion::default() }],
            rim: Rim { strength: 0.0, ..Rim::default() },
            outline: Outline { width: 0.0, ..Outline::default() },
            ..AnimeCharacterMaterial::default()
        };
        let (vertices, indices) = ball(radius);
        let swizzles = vec![Swizzle::IDENTITY; document.textures().len()];
        let placeholder = Material::from_document(&document, &swizzles).expect("valid");
        let count = indices.len() as u32;
        let mesh = Mesh::from_vertices(
            &vertices,
            indices,
            vec![Submesh { first_index: 0, index_count: count, material: 0 }],
            vec![MaterialSlot::embedded("ball", placeholder)],
            PositionFormat::Float32,
        );
        let material = self.material(&document);
        let bytes = mesh.to_cooked().expect("cook");
        let mesh = self
            .renderer
            .upload_mesh(Mesh::read(&bytes).expect("a valid mesh"), &[material])
            .expect("upload");
        let id = InstanceId(self.instances);
        self.instances += 1;
        self.added.push(MeshInstance { id, mesh, transform: Mat4::from_translation(center) });
        let sun = DirectionalLight {
            direction: self.light.key_direction,
            color: Vec3::ONE,
            intensity: self.light.key,
        };
        self.characters.push(CharacterInstance {
            id,
            lighting: CharacterLighting::unstyled(sun),
            face: CharacterFace::default(),
            body: CharacterBody {
                base: center - Vec3::Y * radius,
                top: center + Vec3::Y * radius,
                radius,
                ..CharacterBody::default()
            },
            opacity: 1.0,
            drive: MaterialDrive::NONE,
        });
    }

    /// Stands an opaque wall in the lake: a quad facing +z at `z`, `half_width` from x = 0 each way, from `bottom`
    /// to `top`, drawn with the default environment material.
    fn wall(&mut self, z: f32, half_width: f32, span: (f32, f32)) {
        self.wall_of(&EnvironmentMaterial::default(), z, half_width, span);
    }

    /// [`Self::wall`] drawn with `document`.
    pub(super) fn wall_of(
        &mut self,
        document: &EnvironmentMaterial,
        z: f32,
        half_width: f32,
        (bottom, top): (f32, f32),
    ) {
        let corners = [
            Vec3::new(-half_width, bottom, z),
            Vec3::new(half_width, bottom, z),
            Vec3::new(half_width, top, z),
            Vec3::new(-half_width, top, z),
        ];
        self.quad(corners, Vec3::Z, document);
    }

    /// Lays an opaque floor facing up at `y`, `half_width` from x = 0 each way, from `near` to `far` along z, drawn
    /// with the default environment material.
    fn floor(&mut self, y: f32, half_width: f32, (near, far): (f32, f32)) {
        let corners = [
            Vec3::new(-half_width, y, near),
            Vec3::new(half_width, y, near),
            Vec3::new(half_width, y, far),
            Vec3::new(-half_width, y, far),
        ];
        self.quad(corners, Vec3::Y, &EnvironmentMaterial::default());
    }

    /// Adds an opaque quad over `corners`, counter-clockwise seen from where `normal` points, drawn with `document`.
    fn quad(&mut self, corners: [Vec3; 4], normal: Vec3, document: &EnvironmentMaterial) {
        let corner = |at: Vec3| Vertex {
            position: at.into(),
            normal: normal.into(),
            outline_normal: normal.into(),
            uv: [0.0, 0.0],
            color: VERTEX_COLOR_NEUTRAL,
            flags: VertexFlags::NONE,
        };
        let vertices = corners.map(corner);
        let swizzles = vec![Swizzle::IDENTITY; document.textures().len()];
        let placeholder = Material::from_document(document, &swizzles).expect("valid");
        let mesh = Mesh::from_vertices(
            &vertices,
            vec![0, 1, 2, 0, 2, 3],
            vec![Submesh { first_index: 0, index_count: 6, material: 0 }],
            vec![MaterialSlot::embedded("quad", placeholder)],
            PositionFormat::Float32,
        );
        let material = self.material(document);
        let bytes = mesh.to_cooked().expect("cook");
        let mesh = self
            .renderer
            .upload_mesh(Mesh::read(&bytes).expect("a valid mesh"), &[material])
            .expect("upload");
        self.added.push(MeshInstance { id: InstanceId(self.instances), mesh, transform: Mat4::IDENTITY });
        self.instances += 1;
    }

    /// Changes the tier in place (M4 T3), as the stage does: built on the warm-up's threads, then taken.
    fn change_tier(&mut self, settings: RenderSettings) {
        let mut build = self.renderer.build_tier(&self.gpu, settings).expect("builds");
        for _ in 0..600 {
            if build.is_ready() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        self.renderer.take_tier(build, None).expect("taken");
    }

    fn read_back(&self) -> Vec<[u8; 4]> {
        let padded = (SIDE * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(padded * SIDE),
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
                    rows_per_image: Some(SIDE),
                },
            },
            self.target.size(),
        );
        self.gpu.queue().submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        self.gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let mapped = buffer.get_mapped_range(..).expect("mapped");
        let mut pixels = Vec::with_capacity((SIDE * SIDE) as usize);
        for row in mapped.chunks(padded as usize) {
            for pixel in row[..(SIDE * 4) as usize].chunks(4) {
                pixels.push([pixel[0], pixel[1], pixel[2], pixel[3]]);
            }
        }
        pixels
    }
}

/// Each strip's colour over the black beyond it is its band at its depth times its alpha, as the CPU model says,
/// with the bed's band and without it (the phones').
#[test]
#[ignore = "needs a GPU"]
fn depth_bands_and_alpha_match_the_cpu_model() {
    // 0.2, 0.6, 1.4 and 3 metres deep, far from the shore.
    let strips = [(2, 200), (6, 200), (14, 200), (30, 200)];
    let lake = Lake::new(strips, 4);
    let document = still();
    let params = document.gpu_params(&[Swizzle::IDENTITY; 2]);
    for bed_band in [true, false] {
        let mut settings = settings();
        settings.water.bed_band = bed_band;
        let mut harness = Harness::new(settings, AMBIENT);
        let material = harness.material(&document);
        harness.lake(&lake, Some(material));
        let frame = harness.settle(2);
        for (index, &(depth, _)) in strips.iter().enumerate() {
            let depth = f32::from(depth) * 0.1;
            let alpha = depth_alpha(&params, depth);
            let expected = Vec3::from(band_color(&params, depth, bed_band)) * alpha;
            let drawn = frame.at(Lake::strip(index));
            let off = (drawn - expected).abs().max_element();
            assert!(off <= 0.02, "bed band {bed_band}, {depth} m: drawn {drawn}, the model's {expected}");
        }
    }
}

/// A band map's row stands in for the authored bands: a second material's map moves the colour, and the authored
/// bands are what draws without one. (Proved by the model above for the authored bands; here the material with
/// another deep colour draws it.)
#[test]
#[ignore = "needs a GPU"]
fn a_body_draws_its_own_material_and_the_renderers_without_one() {
    let lake = Lake::new([(40, 200); 4], 4);
    let mut harness = Harness::new(settings(), AMBIENT);
    let red =
        WaterMaterial { bands: DepthBands { deep: [0.6, 0.02, 0.02], ..DepthBands::default() }, ..still() };
    let material = harness.material(&red);
    let body = harness.lake(&lake, Some(material));
    let own = harness.settle(2).at(Lake::strip(1));
    assert!(own.x > 0.4 && own.z < 0.1, "the body's own deep red: {own}");
    harness.renderer.set_water_look(
        body,
        WaterLook { material: None, probe: None, shore_margin: 0.0, shown: true, ..WaterLook::default() },
    );
    let default = harness.settle(1).at(Lake::strip(1));
    let deep = DepthBands::default().deep;
    assert!(
        default.z > default.x && (default.z - deep[2]).abs() < 0.08,
        "the renderer's own deep blue: {default}"
    );
}

/// A river mouth overlaps its lake. Both layers are translucent and their beds give them different colours.
#[test]
#[ignore = "needs a GPU"]
fn overlapping_water_blends_in_zone_order_across_reversed_uploads() {
    let mut harness = Harness::new(settings(), AMBIENT);
    let material = Some(harness.material(&WaterMaterial { clear_depth: 8.0, ..still() }));
    let look = WaterLook { material, shown: true, ..WaterLook::default() };
    let shallows = Lake::new([(10, 200); 4], 4);
    let lake = Lake::new([(40, 200); 4], 4).moved(Vec3::X);
    let first = harness.body(&shallows, look);
    let second = harness.body(&lake, look);
    harness.renderer.set_ordered_water_look(first, look, 1);
    harness.renderer.set_ordered_water_look(second, look, 2);
    let ordered = harness.settle(2);
    assert_eq!(ordered.stats.water.draws, 2);

    harness.renderer.set_ordered_water_look(second, look, 0);
    assert_ne!(ordered.at(Vec3::ZERO), harness.settle(1).at(Vec3::ZERO), "the blend depends on order");
    harness.renderer.set_water_look(first, look);
    harness.renderer.set_water_look(second, look);
    assert!(ordered.pixels == harness.settle(1).pixels, "ordinary looks restore slot order");

    assert!(harness.renderer.free_water(first));
    assert!(harness.renderer.free_water(second));
    let deep = harness.body(&lake, look);
    let shallow = harness.body(&shallows, look);
    harness.renderer.set_ordered_water_look(shallow, look, 1);
    harness.renderer.set_ordered_water_look(deep, look, 2);
    harness.renderer.set_ordered_water_look(first, look, 0); // The stale handle no longer owns this slot.
    assert!(ordered.pixels == harness.settle(1).pixels, "reversed uploads must draw the same frame");
}

/// Foam lies where the water moves (M6 H8a): along the shore of a fast current, whole on the shore line and none two
/// metres out, its band alone there; and none at all on still water, or along a slow current's bank.
#[test]
#[ignore = "needs a GPU"]
fn foam_lies_along_the_shore_alone() {
    // At the shore, a quarter metre out, two metres out and four: G is the signed shore distance, 4 per metre.
    let strips = [(40, 128), (40, 129), (40, 136), (40, 144)];
    let lake = Lake::new(strips, 4);
    let document = WaterMaterial {
        foam: Foam { color: [0.0, 1.0, 0.0], width: 0.5, softness: 0.2 },
        bands: DepthBands { deep: [0.3, 0.0, 0.3], ..DepthBands::default() },
        ..still()
    };
    let mut harness = Harness::new(settings(), AMBIENT);
    let material = harness.material(&document);
    let still = harness.lake(&lake, Some(material));
    let calm = harness.settle(2);
    harness.renderer.free_water(still);
    let slow = harness.lake(&Lake::new(strips, 4).running(1.0), Some(material));
    let slowly = harness.settle(2);
    harness.renderer.free_water(slow);
    for index in 0..4 {
        for (frame, name) in [(&calm, "still water"), (&slowly, "a slow current")] {
            let seen = frame.at(Lake::strip(index));
            assert!(seen.y < 0.1 * seen.x.max(0.1), "{name} draws no foam in strip {index}: {seen}");
        }
    }
    harness.lake(&Lake::new(strips, 4).running(3.0), Some(material));
    let frame = harness.settle(2);
    let at = |index| frame.at(Lake::strip(index));
    assert!(at(0).y > 0.9 && at(0).x < 0.05, "foam on the shore line: {}", at(0));
    assert!(at(1).y > 0.9, "foam a quarter metre out: {}", at(1));
    for index in [2, 3] {
        assert!(at(index).y < 0.02 && at(index).x > 0.2, "no foam past its width: {}", at(index));
    }
}

/// Sparkles glint where the sun's reflection meets the eye, and the frame's light holds within 1% as the view
/// turns by a quarter of a pixel: they're filtered to the pixel's footprint, not points that flicker. The water
/// reflects nothing else and its body is black, so the frame's light is the sparkles' alone; the surface is flat,
/// so the sun's lobe is smooth across it, and no glint is bright enough to clip.
#[test]
#[ignore = "needs a GPU"]
fn sparkles_hold_their_light_under_quarter_pixel_turns() {
    let lake = Lake::new(OPEN, 16);
    let document = WaterMaterial {
        bands: DepthBands { deep: [0.0, 0.0, 0.0], ..DepthBands::default() },
        reflection: 0.0,
        ripple_strength: 0.0,
        foam: Foam { width: 0.0, ..Foam::default() },
        sparkles: Sparkles { size: 0.12, threshold: 0.82, intensity: 0.8 },
        ..WaterMaterial::default()
    };
    // The eye above and south of the lake, the sun north of it at the same height, mirrored in the surface.
    let eye = Vec3::new(0.0, 3.0, 4.0);
    let toward_eye = eye.normalize();
    let toward_sun = Vec3::new(toward_eye.x, toward_eye.y, -toward_eye.z);
    let light = Light { ambient: 0.0, sky: Vec3::ZERO, key: 1.0, key_direction: -toward_sun };
    let mut harness = Harness::new(settings(), light);
    let material = harness.material(&document);
    harness.lake(&lake, Some(material));
    let mut lights = Vec::new();
    // A quarter of a pixel's angle at a time, about the view's own axis, side to side.
    let step = FOV / SIDE as f32 / 4.0;
    for turn in 0..4 {
        let yaw = Mat4::from_rotation_y(step * turn as f32);
        let target = eye + yaw.transform_vector3(Vec3::ZERO - eye);
        harness.camera = CameraData::look_at(eye, target, Vec3::Y, FOV, 1.0, 0.05);
        lights.push(harness.settle(1).light());
    }
    assert!(lights[0] > 1.0, "the sparkles and the highlight shine: {lights:?}");
    let (low, high) =
        lights.iter().fold((f64::MAX, 0.0f64), |(low, high), &light| (low.min(light), high.max(light)));
    assert!(high / low - 1.0 < 0.01, "the light holds within 1%: {lights:?}");
}

/// The renderer's own ripples drift on past a whole repeat of their size: over the step their two layers finish one
/// in, both 10 s in, a still lake and a running one change no more than over any other step as long. They show, and
/// move: ten steps change more than one.
#[test]
#[ignore = "needs a GPU"]
fn ripples_drift_on_past_a_whole_repeat() {
    // The lake's UV is 0 to 1 across it, so a repeat is a quarter of it and a tenth of a repeat passes a second.
    let document = WaterMaterial {
        ripples: [
            Ripples { size: 0.25, scroll: [0.025, 0.025] },
            Ripples { size: 0.25, scroll: [-0.025, 0.025] },
        ],
        ripple_strength: 1.0,
        reflection: 1.0,
        ..still()
    };
    for speed in [0.0, 0.2] {
        let mut harness = Harness::new(settings(), Light { ambient: 0.0, ..AMBIENT });
        harness.camera = CameraData::look_at(Vec3::new(0.0, 1.5, 4.0), Vec3::ZERO, Vec3::Y, FOV, 1.0, 0.05);
        // A sky bright overhead and black at the horizon, so a ripple's lean shows in what it reflects.
        harness.fill = |packet| packet.sky.zenith = Vec3::splat(4.0);
        let material = harness.material(&document);
        harness.lake(&Lake::new(OPEN, 4).running(speed), Some(material));
        let mut at = |time: f64| {
            harness.time = time;
            harness.settle(1).pixels
        };
        let mut change = |from: f64, to: f64| {
            let (from, to) = (at(from), at(to));
            let moved = from.iter().zip(&to).map(|(a, b)| u64::from(a[0].abs_diff(b[0]))).sum::<u64>();
            moved as f64 / from.len() as f64
        };
        let step = 1.0 / 60.0;
        let usual = change(8.0 - 0.5 * step, 8.0 + 0.5 * step);
        let far = change(8.0 - 5.0 * step, 8.0 + 5.0 * step);
        assert!(usual > 0.0 && far > 2.0 * usual, "{speed} m/s: a step changes {usual}, ten {far}");
        let past = change(10.0 - 0.5 * step, 10.0 + 0.5 * step);
        assert!(
            past < 1.5 * usual,
            "{speed} m/s: the step past a repeat changes {past}, a usual one {usual}"
        );
    }
}

/// The renderer's own ripples drift on over the hour the shaders' clock wraps at: over the step across it, the first
/// and a later one, a still lake and a running one change no more than over any other step as long.
#[test]
#[ignore = "needs a GPU"]
fn ripples_drift_on_over_the_clocks_hour() {
    // The lake's UV is 0 to 1 across it, so a repeat is a quarter of it and a tenth of a repeat passes a second.
    let document = WaterMaterial {
        ripples: [
            Ripples { size: 0.25, scroll: [0.025, 0.025] },
            Ripples { size: 0.25, scroll: [-0.025, 0.025] },
        ],
        ripple_strength: 1.0,
        reflection: 1.0,
        ..still()
    };
    for speed in [0.0, 0.2] {
        let mut harness = Harness::new(settings(), Light { ambient: 0.0, ..AMBIENT });
        harness.camera = CameraData::look_at(Vec3::new(0.0, 1.5, 4.0), Vec3::ZERO, Vec3::Y, FOV, 1.0, 0.05);
        // A sky bright overhead and black at the horizon, so a ripple's lean shows in what it reflects.
        harness.fill = |packet| packet.sky.zenith = Vec3::splat(4.0);
        let material = harness.material(&document);
        harness.lake(&Lake::new(OPEN, 4).running(speed), Some(material));
        // What the step about `time` changes, codes a pixel.
        let mut change = |time: f64| {
            let [from, to] = [-0.5, 0.5].map(|half| {
                harness.time = time + half / 60.0;
                harness.settle(1).pixels
            });
            let moved = from.iter().zip(&to).map(|(a, b)| u64::from(a[0].abs_diff(b[0]))).sum::<u64>();
            moved as f64 / from.len() as f64
        };
        let usual = change(1_808.0);
        assert!(usual > 0.0, "{speed} m/s: the ripples move");
        for hours in [1.0, 5.0] {
            let over = change(hours * 3_600.0);
            assert!(
                over < 2.0 * usual,
                "{speed} m/s: the step over hour {hours} changes {over}, a usual one {usual}"
            );
        }
    }
}

/// From above, the surface draws and the underside doesn't; from below, the underside alone; a camera at the
/// surface's height draws both. Each draw counts its triangles, the surface's bank copy's too (M6 H8a).
#[test]
#[ignore = "needs a GPU"]
fn the_underside_draws_only_from_below() {
    let lake = Lake::new(OPEN, 4);
    let mut harness = Harness::new(settings(), AMBIENT);
    harness.lake(&lake, None);
    let above = harness.settle(2);
    assert_eq!((above.stats.water.draws, above.stats.water.underside_draws), (1, 0));
    // WARP draws no bank (`water::draws_no_bank`).
    let banks = u32::from(!sapphire_render::water::draws_no_bank(&harness.gpu.adapter().get_info()));
    assert_eq!(above.stats.water.bank_draws, banks);
    assert_eq!(above.stats.water.triangles, u64::from(1 + banks) * (lake.indices.len() as u64 / 3));
    assert!(above.covered() > 100, "the surface drawn from above");
    assert!(above.stats.water.bound_pixels > 0);

    // A metre under, looking up and out past Snell's window's edge: the black sky shows inside the window, the
    // deep band, lit by the hemisphere's ground, past it.
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, -1.0, 0.0), Vec3::new(1.5, 0.0, 0.0), Vec3::Y, FOV, 1.0, 0.05);
    let below = harness.settle(1);
    assert_eq!((below.stats.water.draws, below.stats.water.underside_draws), (0, 1));
    assert!(below.covered() > 100, "the underside drawn from below: {} pixels", below.covered());

    // Beside the lake, looking along it at its height: the bounds' height holds the eye, so both draw, and the
    // surface's triangles, edge on, cover nothing.
    harness.camera = CameraData::look_at(Vec3::new(0.0, 0.0, 6.0), Vec3::ZERO, Vec3::Y, FOV, 1.0, 0.05);
    let level = harness.settle(1);
    assert_eq!((level.stats.water.draws, level.stats.water.underside_draws), (1, 1));
}

/// With the bank off (M6 H8c's `--water-bank off`, the arm that prices the copy alone) the surface draws one
/// instance: no bank draw and half the triangles, through the same pipelines.
#[test]
#[ignore = "needs a GPU"]
fn the_bank_off_draws_the_surface_alone() {
    let lake = Lake::new(OPEN, 4);
    let bank_off = RenderSettings { water: WaterSettings { bank: false, ..settings().water }, ..settings() };
    let mut harness = Harness::new(bank_off, AMBIENT);
    harness.lake(&lake, None);
    let frame = harness.settle(2);
    assert_eq!((frame.stats.water.draws, frame.stats.water.bank_draws), (1, 0));
    assert_eq!(frame.stats.water.triangles, lake.indices.len() as u64 / 3);
    assert_eq!(frame.stats.water.pipelines, 2, "the surface's and the underside's, as with the bank");
    assert!(frame.covered() > 100, "the surface drawn");
}

/// A renderer that never saw water has no water pipeline after its frames; a body's upload builds the two; a
/// renderer whose load declared water built them then, and the body builds nothing. The body's info texture is
/// its bytes in the stats; freed, it draws no more.
#[test]
#[ignore = "needs a GPU"]
fn a_renderer_without_water_builds_no_water_pipeline() {
    let mut harness = Harness::new(settings(), AMBIENT);
    let frame = harness.settle(2);
    assert_eq!(frame.stats.water.pipelines, 0, "no water pipeline without water");
    assert_eq!(frame.stats.water.bodies, 0);
    let lake = Lake::new(OPEN, 4);
    let body = harness.lake(&lake, None);
    let frame = harness.settle(1);
    assert_eq!(frame.stats.water.pipelines, 2, "the surface's and the underside's");
    assert_eq!(frame.stats.water.info_bytes, 4 * 4 * 8, "four by four texels of four half floats");
    assert!(harness.renderer.free_water(body));
    let frame = harness.settle(1);
    assert_eq!((frame.stats.water.bodies, frame.stats.water.draws), (0, 0));
    assert!(!harness.renderer.free_water(body), "a freed handle frees nothing");

    let gpu = harness.gpu.clone();
    let mut declared = Harness::on(gpu, settings(), AMBIENT);
    let built = declared.renderer.prewarm(&PipelineInventory { water: true, ..PipelineInventory::default() });
    assert!(built >= 2, "the water's two pipelines prewarmed: {built}");
    let before = declared.renderer.stats().pipelines;
    declared.lake(&lake, None);
    let frame = declared.settle(1);
    assert_eq!(
        frame.stats.pipelines.first_use_builds, before.first_use_builds,
        "a declared body builds nothing"
    );
    assert_eq!(frame.stats.water.draws, 1);
}

#[test]
#[ignore = "needs a GPU"]
fn only_the_first_valid_surface_builds_the_shared_water_passes() {
    let mut config = settings();
    config.temporal = true;
    config.water.refraction = true;
    config.water.caustics = sapphire_render::WaterCaustics::Dive;
    let lake = Lake::new(OPEN, 4);
    let look = WaterLook { shown: true, ..Default::default() };
    let shared = |harness: &Harness| {
        let built = harness.renderer.built_pipelines();
        ["water refraction copy", "water dive"]
            .map(|name| built.iter().filter(|p| p.pipeline.contains(name)).count())
    };
    let mut inland = Harness::new(config, AMBIENT);
    let mut wrong_size = lake.surface();
    wrong_size.info.texels = &wrong_size.info.texels[..1];
    assert!(inland.renderer.upload_water(wrong_size, look).is_err());
    let mut partial = lake.surface();
    partial.indices = &partial.indices[..2];
    assert!(inland.renderer.upload_water(partial, look).is_err());
    assert_eq!(shared(&inland), [0, 0]);
    inland.lake(&lake, None);
    assert_eq!(shared(&inland), [1, 1]);
    inland.renderer.upload_sea(-1.0, None, look).expect("a sea");
    assert_eq!(shared(&inland), [1, 1]);

    let mut ocean = Harness::on(inland.gpu.clone(), config, AMBIENT);
    ocean.renderer.upload_sea(-1.0, None, look).expect("a sea");
    assert_eq!(shared(&ocean), [1, 1]);
    ocean.lake(&lake, None);
    assert_eq!(shared(&ocean), [1, 1]);

    // Declaring either surface in a prewarm turns on underwater fog. Hold those
    // shader constants fixed while adding the other surface to the inventory.
    let mut warm = Harness::on(inland.gpu.clone(), config, AMBIENT);
    warm.renderer.prewarm(&PipelineInventory { ocean: true, ..Default::default() });
    assert_eq!(shared(&warm), [1, 1]);
    warm.renderer.prewarm(&PipelineInventory { water: true, ..Default::default() });
    warm.lake(&lake, None);
    assert_eq!(shared(&warm), [1, 1]);
}

/// Every shipped tier's renderer draws a body, each with its own constants (the desktops reading the scene
/// prepass's depth under temporal AA), without a validation error.
#[test]
#[ignore = "needs a GPU"]
fn a_body_draws_on_every_tier() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let lake = Lake::new([(2, 128), (6, 136), (14, 200), (255, 200)], 4);
    let table = TierTable::shipped();
    for tier in table.tiers() {
        let mut harness = Harness::on(gpu.clone(), tier.render_settings(), AMBIENT);
        harness.lake(&lake, None);
        let frame = harness.settle(3);
        assert_eq!(frame.stats.water.draws, 1, "{:?}", tier.id);
        assert!(frame.covered() > 100, "{:?} draws the lake", tier.id);
    }
}

/// Where the main pass loads the scene prepass's depth and writes its stencil (`MainDepth::FromPrepass`, M6 F5)
/// and the water samples that depth (temporal AA, no MSAA), the water draws in a pass of its own after the main
/// one: without a validation error, once, and over the same pixels, within 1%, as where the main pass has its own depth.
#[test]
#[ignore = "needs a GPU"]
fn a_body_draws_apart_where_the_main_pass_loads_the_prepass_depth() {
    let lake = Lake::new([(2, 128), (6, 136), (14, 200), (255, 200)], 4);
    let taa = RenderSettings { temporal: true, msaa: Msaa::Off, ..RenderSettings::default() };
    let mut covered = Vec::new();
    for main_depth in [MainDepth::Own, MainDepth::FromPrepass] {
        let mut harness = Harness::new(RenderSettings { main_depth, ..taa }, AMBIENT);
        harness.lake(&lake, None);
        let frame = harness.settle(3);
        assert_eq!(frame.stats.water.draws, 1, "{main_depth:?}");
        covered.push(frame.covered());
    }
    assert!(covered[0] > 100, "{covered:?}");
    assert!(
        covered[0].abs_diff(covered[1]) * 100 <= covered[0],
        "the same pixels drawn either way: {covered:?}"
    );
}

/// An opaque wall standing in a deep lake, drawn in the same frame under temporal AA, where the water reads the
/// scene prepass's depth (a fix after its review): above the waterline the wall is untouched, and below it each pixel
/// is the CPU model's water over the wall, its depth the water's thickness down to the wall (`through`, the drop from
/// where the ray meets the surface to where it meets the wall), within 0.03. So the water's edge meets the wall where
/// its depth says, and fades in from it without a seam. Pixels within 0.06 m of the waterline (about two pixels) aren't
/// judged: the temporal filter's jitter spans them.
#[test]
#[ignore = "needs a GPU"]
fn water_meets_an_opaque_wall_where_the_scene_depth_says() {
    const WALL: f32 = -0.5;
    const LINE: f32 = 0.06;
    let eye = Vec3::new(0.0, 2.5, 3.0);
    let taa = RenderSettings { temporal: true, msaa: Msaa::Off, ..RenderSettings::default() };
    let mut harness = Harness::new(taa, AMBIENT);
    harness.camera = CameraData::look_at(eye, Vec3::new(0.0, 0.0, WALL), Vec3::Y, FOV, 1.0, 0.05);
    let document = still();
    let params = document.gpu_params(&[Swizzle::IDENTITY; 2]);
    let material = harness.material(&document);
    harness.wall(WALL, 1.0, (-1.5, 1.0));
    let body = harness.lake(&Lake::new(OPEN, 4), Some(material));
    let look = |shown| WaterLook {
        material: Some(material),
        probe: None,
        shore_margin: 0.0,
        shown,
        ..WaterLook::default()
    };
    harness.renderer.set_water_look(body, look(false));
    let under = harness.settle(32);
    assert_eq!((under.stats.water.shown, under.stats.water.draws), (0, 0), "the lake held unshown");
    harness.renderer.set_water_look(body, look(true));
    let drawn = harness.settle(32);
    assert_eq!((drawn.stats.water.shown, drawn.stats.water.draws), (1, 1));

    let world_from_clip = (drawn.camera.proj * drawn.camera.view).inverse();
    let linear = |pixel: [u8; 4]| {
        Vec3::new(srgb_to_linear(pixel[0]), srgb_to_linear(pixel[1]), srgb_to_linear(pixel[2]))
    };
    let (mut above, mut below) = (0, 0);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let ndc = Vec3::new(
                (x as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0,
                1.0 - (y as f32 + 0.5) / SIDE as f32 * 2.0,
                0.5,
            );
            let dir = (world_from_clip.project_point3(ndc) - eye).normalize();
            // Where the ray meets the wall, well inside it.
            let on_wall = eye + dir * ((WALL - eye.z) / dir.z);
            if on_wall.x.abs() > 0.8 || !(-1.3..0.8).contains(&on_wall.y) {
                continue;
            }
            let index = (y * SIDE + x) as usize;
            let (wall, seen) = (linear(under.pixels[index]), linear(drawn.pixels[index]));
            if on_wall.y > LINE {
                // Above the waterline: the wall, untouched.
                above += 1;
                let off = (seen - wall).abs().max_element();
                assert!(off <= 0.01, "{on_wall} above the waterline: {seen} over the wall's {wall}");
            } else if on_wall.y < -LINE {
                // Below it: the water over the wall, as thick as the drop to it.
                let on_surface = eye + dir * (-eye.y / dir.y);
                if on_surface.x.abs() > HALF - 0.2 || on_surface.z.abs() > HALF - 0.2 {
                    continue;
                }
                below += 1;
                let depth = (-on_wall.y).min(4.0);
                let alpha = depth_alpha(&params, depth);
                let expected = Vec3::from(band_color(&params, depth, true)) * alpha + wall * (1.0 - alpha);
                let off = (seen - expected).abs().max_element();
                assert!(off <= 0.03, "{on_wall}, {depth} m through: drawn {seen}, the model's {expected}");
            }
        }
    }
    assert!(above > 50 && below > 50, "{above} pixels above the waterline, {below} below");
}

/// Foam against what stands in the water (M6 W4): under temporal AA, whose scene prepass the water reads, an opaque
/// wall standing in a deep lake far from any shore takes the material's foam line where the ray runs through less
/// water to it than the line's width, and nowhere else: against the same lake with no foam line, the pixels that
/// change all look through less than 0.6 m of water onto the wall (the line is a 0.35 m run along the ray, about
/// 0.2 m down the wall at this camera's slope, and the jitter spans a little more), and there are some.
#[test]
#[ignore = "needs a GPU"]
fn foam_rings_what_stands_in_the_water() {
    const WALL: f32 = -0.5;
    let eye = Vec3::new(0.0, 2.5, 3.0);
    let taa = RenderSettings { temporal: true, msaa: Msaa::Off, ..RenderSettings::default() };
    let draw = |width: f32| {
        let mut harness = Harness::new(taa, AMBIENT);
        harness.camera = CameraData::look_at(eye, Vec3::new(0.0, 0.0, WALL), Vec3::Y, FOV, 1.0, 0.05);
        let document = WaterMaterial { foam: Foam { width, ..Foam::default() }, ..still() };
        let material = harness.material(&document);
        harness.wall(WALL, 1.0, (-1.5, 1.0));
        harness.lake(&Lake::new(OPEN, 4).running(3.0), Some(material));
        harness.settle(16)
    };
    let (bare, foamed) = (draw(0.0), draw(0.35));
    let world_from_clip = (bare.camera.proj * bare.camera.view).inverse();
    let (mut ringed, mut stray) = (0, Vec::new());
    for y in 0..SIDE {
        for x in 0..SIDE {
            let index = (y * SIDE + x) as usize;
            let moved = (0..3).any(|c| bare.pixels[index][c].abs_diff(foamed.pixels[index][c]) > 2);
            if !moved {
                continue;
            }
            let ndc = Vec3::new(
                (x as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0,
                1.0 - (y as f32 + 0.5) / SIDE as f32 * 2.0,
                0.5,
            );
            let dir = (world_from_clip.project_point3(ndc) - eye).normalize();
            let on_wall = eye + dir * ((WALL - eye.z) / dir.z);
            if on_wall.x.abs() < 1.05 && (-0.6..0.1).contains(&on_wall.y) {
                ringed += 1;
            } else {
                stray.push((x, y, on_wall));
            }
        }
    }
    eprintln!("foam along the wall's foot: {ringed} pixels; {} elsewhere", stray.len());
    assert!(ringed > 20, "foam along the wall's foot: {ringed} pixels");
    assert!(stray.is_empty(), "{} pixels elsewhere: {:?}", stray.len(), &stray[..stray.len().min(8)]);
}

/// Foam takes the ray's whole run through the water, not its run across (M6 W4 r3): seen at 60° above the
/// horizon, a block whose top lies 0.4 m under the surface is at least 0.4 m of water away along every ray, more
/// than the 0.35 m line, so no pixel changes against the same lake with no foam line (measured across, its top
/// would be about 0.23 m away and foam). The same block standing up through the surface still takes the line
/// along its front face's foot.
#[test]
#[ignore = "needs a GPU"]
fn foam_leaves_what_stays_under_the_surface() {
    const FRONT: f32 = 0.8;
    let elevation = 60.0_f32.to_radians();
    let eye = Vec3::new(0.0, 3.0 * elevation.sin(), 3.0 * elevation.cos());
    let taa = RenderSettings { temporal: true, msaa: Msaa::Off, ..RenderSettings::default() };
    let draw = |top: f32, width: f32| {
        let mut harness = Harness::new(taa, AMBIENT);
        harness.camera = CameraData::look_at(eye, Vec3::ZERO, Vec3::Y, FOV, 1.0, 0.05);
        let document = WaterMaterial { foam: Foam { width, ..Foam::default() }, ..still() };
        let material = harness.material(&document);
        // The block's front face toward the camera and its top: its sides and back are hidden from here.
        harness.wall(FRONT, FRONT, (-1.5, top));
        let corners = [
            Vec3::new(-FRONT, top, FRONT),
            Vec3::new(FRONT, top, FRONT),
            Vec3::new(FRONT, top, -FRONT),
            Vec3::new(-FRONT, top, -FRONT),
        ];
        harness.quad(corners, Vec3::Y, &EnvironmentMaterial::default());
        harness.lake(&Lake::new(OPEN, 4).running(3.0), Some(material));
        harness.settle(16)
    };
    let foamed = |top: f32| {
        let (bare, foamed) = (draw(top, 0.0), draw(top, 0.35));
        bare.pixels
            .iter()
            .zip(&foamed.pixels)
            .filter(|(bare, foamed)| (0..3).any(|c| bare[c].abs_diff(foamed[c]) > 2))
            .count()
    };
    let (under, through) = (foamed(-0.4), foamed(0.3));
    eprintln!("foam: {under} pixels over the block under the surface, {through} around the block through it");
    assert_eq!(under, 0, "the block under the surface takes no foam");
    assert!(through > 20, "the block through the surface takes the line: {through} pixels");
}

/// Screen-space reflections on water (M6 W10): on a renderer that traces, a still lake with no probe (the sky is
/// black) mirrors the lit wall standing in it where the ray from its rest surface meets the wall, on a dry frame:
/// Fresnel's share of the wall's light over a renderer that doesn't trace; where the ray passes over the wall's top
/// into the sky, it reads the sky as that renderer does; and the counted march marches the lake's pixels, hits and
/// fallbacks both.
#[test]
#[ignore = "needs a GPU"]
fn a_lake_mirrors_the_wall_standing_in_it() {
    const WALL: f32 = -0.5;
    const TOP: f32 = 0.3;
    let eye = Vec3::new(0.0, 0.8, 3.0);
    let scene = |screen_reflections| {
        let settings = RenderSettings {
            temporal: true,
            msaa: Msaa::Off,
            screen_reflections,
            measure_pixels: true,
            ..RenderSettings::default()
        };
        let mut harness = Harness::new(settings, AMBIENT);
        harness.camera = CameraData::look_at(eye, Vec3::new(0.0, 0.0, WALL), Vec3::Y, FOV, 1.0, 0.05);
        let mirror = harness.material(&WaterMaterial { reflection: 1.0, ..still() });
        harness.wall(WALL, 1.0, (-1.5, TOP));
        harness.lake(&Lake::new(OPEN, 4), Some(mirror));
        // The counters read back a few frames late: the read-back's poll maps the readbacks in flight; the next
        // frame reads the newest, at worst the third counted.
        harness.settle(14);
        harness.settle(2)
    };
    let (traced, plain) = (scene(ScreenReflections::Half), scene(ScreenReflections::Off));
    let stats = traced.stats.screen_reflections;
    assert!(stats.ran && stats.water && !plain.stats.screen_reflections.enabled, "{stats:?}");
    // The ray from (0, 0, z) climbs as the view ray falls: it meets the wall's plane at 0.8 (z + 0.5) / (3 − z).
    let height = |z: f32| eye.y * (z - WALL) / (eye.z - z);
    for z in [0.0, 0.2] {
        assert!(height(z) < TOP - 0.05);
        let point = Vec3::new(0.0, 0.0, z);
        let (mirror, sky) = (traced.at(point), plain.at(point));
        assert!(
            mirror.element_sum() > sky.element_sum() + 0.05,
            "the wall in the lake at z {z}: {mirror} over {sky}"
        );
    }
    for z in [0.8, 1.2] {
        assert!(height(z) > TOP + 0.1);
        let point = Vec3::new(0.0, 0.0, z);
        let (open, sky) = (traced.at(point), plain.at(point));
        assert!(
            (open - sky).abs().max_element() < 0.01,
            "the sky over the wall at z {z}: {open} against {sky}"
        );
    }
    let counted = stats.counted;
    assert!(counted.frame >= 2 && counted.hits > 0 && counted.fallbacks > 0, "{counted:?}");
    assert_eq!(counted.hits + counted.fallbacks, counted.marched);
}

/// Screen-space reflections on a fall (M6 W10's round-3 read): water's rays start on its rest surface only where it
/// faces up as a puddle must to ask, by the normal the march rebuilds from the rest depth. A fall's face stood
/// before a lit rock: a ray leaving the face as if it faced up would run on into the rock behind it and show the
/// rock in the fall. The face starts nothing, and the water nearer than the prepass decides its pixel: on a wet
/// frame the pool's bed behind the face asks as a puddle, and a ray from the bed would climb into the rock as well
/// (round 3's fresh read). Dry and wet, it marches no pixel and draws as on a renderer that doesn't trace.
#[test]
#[ignore = "needs a GPU"]
fn a_ray_from_a_falls_face_never_meets_the_rock_behind_it() {
    const ROCK: f32 = -0.3;
    // The pool's bed behind the face, between it and the rock: on a wet frame it asks as a puddle.
    const BED: f32 = -0.5;
    let eye = Vec3::new(0.0, 0.5, 3.0);
    let scene = |screen_reflections, weather| {
        let settings = RenderSettings {
            temporal: true,
            msaa: Msaa::Off,
            screen_reflections,
            measure_pixels: true,
            ..RenderSettings::default()
        };
        let mut harness = Harness::new(settings, AMBIENT);
        harness.camera = CameraData::look_at(eye, Vec3::ZERO, Vec3::Y, FOV, 1.0, 0.05);
        harness.weather = weather;
        let mirror = harness.material(&WaterMaterial { reflection: 1.0, ..still() });
        harness.wall(ROCK, 3.0, (-3.0, 3.0));
        harness.floor(BED, 3.0, (-0.02, ROCK));
        harness.lake(&Lake::new(OPEN, 4).standing(0.0), Some(mirror));
        // The counters read back a few frames late: the read-back's poll maps the readbacks in flight; the next
        // frame reads the newest, at worst the third counted.
        harness.settle(14);
        harness.settle(2)
    };
    let wet = Weather { wetness: 1.0, puddles: 1.0, ..Weather::DRY };
    for (weather, case) in [(Weather::DRY, "dry"), (wet, "wet")] {
        let (traced, plain) =
            (scene(ScreenReflections::Half, weather), scene(ScreenReflections::Off, weather));
        let stats = traced.stats.screen_reflections;
        // The fall draws its surface, so the rest depth is drawn and the pass runs.
        assert!(stats.ran && stats.water, "{case}: {stats:?}");
        // The face covers the frame. Wet, the bed behind it asks in the prepass; the water nearer it decides.
        let counted = stats.counted;
        assert!(
            counted.frame >= 2 && counted.marched == 0,
            "{case}: a fall's face marches nothing: {counted:?}"
        );
        // Reflected about "up", the view ray to (x, y, 0) would climb on into −z and meet the rock 0.3 m behind,
        // and so would a ray from the bed.
        for point in [Vec3::ZERO, Vec3::new(0.5, 0.3, 0.0), Vec3::new(-0.5, -0.4, 0.0)] {
            let (fall, plain) = (traced.at(point), plain.at(point));
            assert!(
                (fall - plain).abs().max_element() < 0.01,
                "{case}: the fall's face at {point}: {fall} against {plain}"
            );
        }
    }
}

/// A storm on a small lake (M6 H1a): four waves 2.6 to 7 m long across each other, their fold sum about 0.7, and
/// two detail normals.
fn stormy() -> Waves {
    let wave = |direction, wavelength, amplitude| GerstnerWave {
        direction,
        wavelength,
        amplitude,
        steepness: 0.8,
        speed: None,
    };
    Waves {
        gerstner: vec![
            wave([1.0, 0.3], 7.0, 0.3),
            wave([0.4, 1.0], 5.0, 0.2),
            wave([-0.8, 1.0], 3.6, 0.12),
            wave([1.0, -0.6], 2.6, 0.06),
        ],
        details: vec![
            DetailNormal { direction: [0.2, 1.0], wavelength: 0.9, amplitude: 0.01, speed: None },
            DetailNormal { direction: [-1.0, 0.3], wavelength: 0.6, amplitude: 0.006, speed: Some(0.4) },
        ],
    }
}

/// `waves.wgsl`'s sums run in a compute pass over points that arrive through storage, so the compiler folds none of
/// the maths under test: each point's rest position, its time and the waves it sums.
struct WaveSampler {
    gpu: GpuContext,
    pipeline: wgpu::ComputePipeline,
}

impl WaveSampler {
    fn new() -> Self {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        // The water program's order, as it joins them: frame.wgsl (clouds.wgsl after it, M6 V16) and
        // materials.wgsl (`Waves`), then waves.wgsl.
        let source = format!(
            "{}
@group(3) @binding(0) var<uniform> tested: Waves;
@group(3) @binding(1) var<storage, read> points: array<vec4<f32>>;
@group(3) @binding(2) var<storage, read_write> results: array<vec4<f32>>;
@compute @workgroup_size(1)
fn cs_waves(@builtin(global_invocation_id) id: vec3<u32>) {{
    let point = points[id.x];
    let count = u32(point.w);
    results[2u * id.x] = vec4<f32>(waves_displacement(tested, count, point.xy, point.z), 0.0);
    results[2u * id.x + 1u] = vec4<f32>(waves_slope(tested, count, point.xy, point.z, 0.0), 0.0, 0.0);
}}
",
            ShaderFile::join_compiled_in(&[ShaderFile::Frame, ShaderFile::Materials, ShaderFile::Waves]),
        );
        let module = gpu.device().create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wave sampler"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = gpu.device().create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("wave sampler"),
            layout: None,
            module: &module,
            entry_point: Some("cs_waves"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { gpu, pipeline }
    }

    /// The GPU's displacement and slope at each point (rest x, rest z, time, waves summed).
    fn sample(&self, waves: &ResolvedWaves, points: &[[f32; 4]]) -> Vec<(Vec3, Vec2)> {
        let (device, queue) = (self.gpu.device(), self.gpu.queue());
        let buffer = |size: usize, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: size as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let bytes = 2 * size_of_val(points);
        let uniforms =
            buffer(size_of::<ResolvedWaves>(), wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        let inputs = buffer(size_of_val(points), wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        let results = buffer(bytes, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        let read = buffer(bytes, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        queue.write_buffer(&uniforms, 0, bytemuck::bytes_of(waves));
        queue.write_buffer(&inputs, 0, bytemuck::cast_slice(points));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(3),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: inputs.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: results.as_entire_binding() },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(3, &group, &[]);
            pass.dispatch_workgroups(points.len() as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&results, 0, &read, 0, read.size());
        queue.submit([encoder.finish()]);
        read.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let values: Vec<[f32; 4]> = {
            let mapped = read.get_mapped_range(..).expect("mapped");
            bytemuck::pod_collect_to_vec(&mapped[..])
        };
        read.unmap();
        values
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[moved, slope]| (Vec3::from_slice(&moved[..3]), Vec2::new(slope[0], slope[1])))
            .collect()
    }
}

/// GPU against CPU (M6 H1a): the water shader's displacement and slope, at 64 rest points across 200 m and at three
/// times (an hour's wrap among them), for a storm, half a storm and each tier's count of waves, within 1e-3 m and
/// 1e-3 of slope of the twin's.
#[test]
#[ignore = "needs a GPU"]
fn the_gpu_moves_and_slopes_the_surface_as_the_twin_does() {
    const TOLERANCE: f32 = 1e-3;
    let sampler = WaveSampler::new();
    let set = stormy().set().expect("valid").resolve();
    for share in [1.0, 0.5] {
        for limit in [MAX_WAVES, 3, 2] {
            let waves = SeaState { storm: set, share }.waves(limit);
            let mut points = Vec::new();
            for time in [0.0_f32, 41.37, 3599.9] {
                for index in 0..64 {
                    let at = Vec2::new((index % 8) as f32 * 27.1 - 100.0, (index / 8) as f32 * 25.3 - 90.0);
                    points.push([at.x, at.y, time, limit as f32]);
                }
            }
            let drawn = sampler.sample(&waves, &points);
            let mut worst = (0.0_f32, 0.0_f32);
            for (point, (moved, slope)) in points.iter().zip(&drawn) {
                let rest = Vec2::new(point[0], point[1]);
                let twin = (waves.displacement(rest, point[2]), waves.slope(rest, point[2]));
                worst = (worst.0.max(moved.distance(twin.0)), worst.1.max(slope.distance(twin.1)));
                assert!(
                    moved.distance(twin.0) <= TOLERANCE && slope.distance(twin.1) <= TOLERANCE,
                    "{share} of a storm, {limit} waves, {point:?}: the GPU's {moved} and {slope}, the twin's {twin:?}"
                );
            }
            assert!(waves.max_amplitude() > 0.1, "the waves move the surface");
            eprintln!("{share} of a storm, {limit} waves: within {} m and {} of slope", worst.0, worst.1);
        }
    }
}

/// A calm sea draws a body with waves as the same body without them, to the byte, and sums none; a storm moves it
/// against the same body without waves in the same storm (both greyed and roughened alike, M6 H6, so what moves is
/// the waves), sums the tier's count and grows what its bounds cover.
#[test]
#[ignore = "needs a GPU"]
fn a_calm_sea_draws_a_wavy_body_flat_and_a_storm_moves_it() {
    let lake = Lake::new([(10, 200), (20, 200), (30, 200), (40, 200)], 16);
    let flat_document = WaterMaterial { reflection: 0.0, ..WaterMaterial::default() };
    let wavy_document = WaterMaterial { waves: stormy(), ..flat_document.clone() };
    let mut settings = settings();
    settings.water.waves = 3;
    let draw = |document: &WaterMaterial, sea: f32| {
        let mut harness = Harness::new(settings, AMBIENT);
        harness.camera =
            CameraData::look_at(Vec3::new(0.0, 3.0, 4.0), Vec3::new(0.0, 0.0, -0.5), Vec3::Y, FOV, 1.0, 0.05);
        harness.time = 12.5;
        harness.sea = sea;
        let material = harness.material(document);
        harness.lake(&lake, Some(material));
        harness.settle(2)
    };
    // Both calm: a storm's share greys a flat body too (M6 H6).
    let flat = draw(&flat_document, 0.0);
    let calm = draw(&wavy_document, 0.0);
    assert_eq!(calm.stats.water.waves, 0, "a calm sea sums none");
    assert!(calm.pixels == flat.pixels, "a calm sea draws as no waves");
    let storm = draw(&wavy_document, 1.0);
    assert_eq!(storm.stats.water.waves, 3, "the tier's three of four");
    assert!(storm.stats.water.bound_pixels > calm.stats.water.bound_pixels, "the bounds grow by the waves");
    let storm_flat = draw(&flat_document, 1.0);
    assert_eq!(storm_flat.stats.water.waves, 0, "no waves to sum");
    let moved = storm.pixels.iter().zip(&storm_flat.pixels).filter(|(a, b)| a != b).count();
    // The flat twin in the same storm greys and darkens alike, so what moves is the waves' alone: a body whose
    // waves didn't draw would move none against it.
    assert!(moved > storm.pixels.len() / 8, "a storm moves the surface: {moved} pixels");
}

/// The sea's grid (M6 H1b): `ocean_grid.wgsl`'s vertices run in a compute pass, every lattice vertex of every ring,
/// so the test reads where the vertex stage stands them.
struct GridSampler {
    gpu: GpuContext,
    pipeline: wgpu::ComputePipeline,
}

/// What a grid sample is asked: the eye (x, z), the time, the waves summed.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct GridAsk {
    eye: [f32; 2],
    time: f32,
    count: u32,
    cells: u32,
    rings: u32,
    pad: [u32; 2],
}

impl GridSampler {
    fn new() -> Self {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        // The water program's order, as it joins them: frame.wgsl (clouds.wgsl after it, M6 V16),
        // materials.wgsl (`Waves`), waves.wgsl, then ocean_grid.wgsl.
        let source = format!(
            "{}
struct GridAsk {{
    eye: vec2<f32>,
    time: f32,
    count: u32,
    cells: u32,
    rings: u32,
    pad: vec2<u32>,
}}
@group(3) @binding(0) var<uniform> tested: Waves;
@group(3) @binding(1) var<uniform> ask: GridAsk;
@group(3) @binding(2) var<storage, read> rings: array<vec4<f32>>;
@group(3) @binding(3) var<storage, read_write> results: array<vec4<f32>>;
@compute @workgroup_size(1)
fn cs_grid(@builtin(global_invocation_id) id: vec3<u32>) {{
    let side = ask.cells + 1u;
    let ring = id.x / (side * side);
    let index = id.x % (side * side);
    let point = ocean_point(index, rings[ring], ask.cells, tested, ask.count, ask.eye, ask.time);
    results[2u * id.x] = vec4<f32>(point.rest, 0.0, 0.0);
    results[2u * id.x + 1u] = vec4<f32>(point.moved, 0.0);
}}
",
            ShaderFile::join_compiled_in(&[
                ShaderFile::Frame,
                ShaderFile::Materials,
                ShaderFile::Waves,
                ShaderFile::OceanGrid,
            ]),
        );
        let module = gpu.device().create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("grid sampler"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = gpu.device().create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("grid sampler"),
            layout: None,
            module: &module,
            entry_point: Some("cs_grid"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { gpu, pipeline }
    }

    /// Every lattice vertex of each of `rings` (records as the renderer places them), ring after ring: its rest
    /// point and how far the waves move it.
    fn sample(&self, waves: &ResolvedWaves, ask: GridAsk, rings: &[[f32; 4]]) -> Vec<(Vec2, Vec3)> {
        let (device, queue) = (self.gpu.device(), self.gpu.queue());
        let buffer = |size: usize, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: size as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let vertices = rings.len() * ((ask.cells + 1) * (ask.cells + 1)) as usize;
        let bytes = vertices * 2 * 16;
        let uniform = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let tested = buffer(size_of::<ResolvedWaves>(), uniform);
        let asked = buffer(size_of::<GridAsk>(), uniform);
        let records = buffer(size_of_val(rings), wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        let results = buffer(bytes, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        let read = buffer(bytes, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        queue.write_buffer(&tested, 0, bytemuck::bytes_of(waves));
        queue.write_buffer(&asked, 0, bytemuck::bytes_of(&ask));
        queue.write_buffer(&records, 0, bytemuck::cast_slice(rings));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(3),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: tested.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: asked.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: records.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: results.as_entire_binding() },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(3, &group, &[]);
            pass.dispatch_workgroups(vertices as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&results, 0, &read, 0, read.size());
        queue.submit([encoder.finish()]);
        read.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let values: Vec<[f32; 4]> = {
            let mapped = read.get_mapped_range(..).expect("mapped");
            bytemuck::pod_collect_to_vec(&mapped[..])
        };
        read.unmap();
        values
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[rest, moved]| (Vec2::new(rest[0], rest[1]), Vec3::from_slice(&moved[..3])))
            .collect()
    }
}

/// The rings about `eye` as the renderer places them (`water::grid::Rings`): ring `k`'s squares `spacing × 2^k`,
/// its middle the eye snapped down to twice that, its corner `cells / 2` squares before it; 1 where a coarser
/// ring follows.
fn ring_records(eye: Vec2, rings: usize, cells: u32, spacing: f32) -> Vec<[f32; 4]> {
    (0..rings)
        .map(|k| {
            let step = spacing * (1 << k) as f32;
            let snap = |at: f32| (at / (2.0 * step)).floor() * (2.0 * step) - (cells / 2) as f32 * step;
            [snap(eye.x), snap(eye.y), step, if k + 1 < rings { 1.0 } else { 0.0 }]
        })
        .collect()
}

/// A swell over the sea: four waves 6 to 14 m across each other, their fold sum about 0.6, long enough for the
/// innermost rings and short enough that the outer ones fade them.
fn swell() -> Waves {
    let wave = |direction, wavelength, amplitude| GerstnerWave {
        direction,
        wavelength,
        amplitude,
        steepness: 0.7,
        speed: None,
    };
    Waves {
        gerstner: vec![
            wave([1.0, 0.3], 14.0, 0.34),
            wave([0.4, 1.0], 11.0, 0.3),
            wave([-0.8, 1.0], 8.0, 0.2),
            wave([1.0, -0.6], 6.0, 0.1),
        ],
        details: Vec::new(),
    }
}

/// No crack between rings (M6 H1b): each ring's outer edge, as the GPU stands it, lies on the next ring's coarser
/// edge's vertices, bit for bit: an even vertex where the coarser ring's own vertex stands, an odd one on its
/// even neighbour before it, so the edge has no T-junction. At rest and at a storm, four rings of 16 squares about
/// eyes that snap each ring differently, at two times.
#[test]
#[ignore = "needs a GPU"]
fn the_seas_rings_meet_without_a_crack() {
    let sampler = GridSampler::new();
    let (cells, count, spacing) = (16_u32, 4, 1.0);
    let set = swell().set().expect("valid").resolve();
    let side = cells + 1;
    let mut worst = 0.0_f32;
    for share in [0.0, 1.0] {
        let waves = SeaState { storm: set, share }.waves(MAX_WAVES);
        for eye in [Vec2::new(0.3, -0.2), Vec2::new(5.1, 2.7), Vec2::new(-13.9, 7.2), Vec2::new(41.0, -33.0)]
        {
            for time in [3.0, 1799.4] {
                let records = ring_records(eye, count, cells, spacing);
                let ask =
                    GridAsk { eye: eye.into(), time, count: 4, cells, rings: count as u32, pad: [0; 2] };
                let points = sampler.sample(&waves, ask, &records);
                let at = |ring: usize, i: u32, j: u32| {
                    points[ring * (side * side) as usize + (j * side + i) as usize]
                };
                let surface = |(rest, moved): (Vec2, Vec3)| Vec3::new(rest.x, 0.0, rest.y) + moved;
                for ring in 0..count - 1 {
                    let [x, z, step, _] = records[ring];
                    let [cx, cz, coarse, _] = records[ring + 1];
                    // The coarser ring's vertex at a world rest point on its lattice.
                    let coarse_at = |rest: Vec2| {
                        let (i, j) = (((rest.x - cx) / coarse) as u32, ((rest.y - cz) / coarse) as u32);
                        let found = at(ring + 1, i, j);
                        assert_eq!(found.0, rest, "the coarser ring has a vertex at {rest}");
                        surface(found)
                    };
                    for t in 0..4 * cells {
                        let along = t % cells;
                        let (i, j) = match t / cells {
                            0 => (along, 0),
                            1 => (cells, along),
                            2 => (cells - along, cells),
                            _ => (0, cells - along),
                        };
                        let fine = at(ring, i, j);
                        let lattice = Vec2::new(x + i as f32 * step, z + j as f32 * step);
                        // An odd vertex stands on its neighbour before it along the edge, an even one where it is.
                        let across = if t / cells % 2 == 0 { Vec2::X } else { Vec2::Y } * step;
                        let rest = if (if t / cells % 2 == 0 { i } else { j }) % 2 == 1 {
                            lattice - across
                        } else {
                            lattice
                        };
                        assert_eq!(fine.0, rest);
                        let lies = coarse_at(rest);
                        let gap = surface(fine).distance(lies);
                        worst = worst.max(gap);
                        assert_eq!(
                            surface(fine),
                            lies,
                            "{share} of a storm, eye {eye}, ring {ring} at ({i}, {j}): {gap} m"
                        );
                    }
                }
                if share > 0.0 {
                    let moved = points.iter().map(|(_, moved)| moved.length()).fold(0.0, f32::max);
                    assert!(moved > 0.2, "a storm moves the grid: {moved}");
                }
            }
        }
    }
    eprintln!("the rings' edges meet exactly, {worst} m apart at worst");
}

/// The grid moves as the twin does (M6 H1b), within H1a's 1e-3 m, at every vertex inside the fade, `cells / 16`
/// wavelengths of its shortest wave from the eye, a ring's stitched border vertices among them; past twice that of
/// its longest, it lies at rest.
#[test]
#[ignore = "needs a GPU"]
fn the_seas_grid_moves_as_the_twin_does_near_the_eye() {
    const TOLERANCE: f32 = 1e-3;
    let sampler = GridSampler::new();
    let (cells, count, spacing) = (32_u32, 5, 0.5);
    let waves = SeaState { storm: swell().set().expect("valid").resolve(), share: 1.0 }.waves(MAX_WAVES);
    let eye = Vec2::new(3.3, -7.9);
    let time = 41.37;
    let records = ring_records(eye, count, cells, spacing);
    let ask = GridAsk { eye: eye.into(), time, count: 4, cells, rings: count as u32, pad: [0; 2] };
    let points = sampler.sample(&waves, ask, &records);
    let fade = cells as f32 / 16.0;
    let (near, far) = (fade * 6.0, 2.0 * fade * 14.0);
    let (mut inside, mut outside, mut worst) = (0, 0, 0.0_f32);
    for &(rest, moved) in &points {
        let reach = rest.distance(eye);
        if reach < near {
            let gap = moved.distance(waves.displacement(rest, time));
            worst = worst.max(gap);
            assert!(
                gap <= TOLERANCE,
                "{rest}: the grid's {moved}, the twin's {}",
                waves.displacement(rest, time)
            );
            inside += 1;
        } else if reach > far {
            assert_eq!(moved, Vec3::ZERO, "{rest} lies at rest");
            outside += 1;
        }
    }
    assert!(inside > 100 && outside > 100, "{inside} near, {outside} far");
    eprintln!("within {worst} m at {inside} vertices near the eye; {outside} far at rest");
}

/// The sea through the renderer (M6 H1b): a renderer with a lake alone builds the bodies' two pipelines and no grid;
/// a sea builds the grid's two; a load that declared the sea builds nothing at its upload. On every shipped tier a
/// storm's sea draws its rings and skirt from above, without a validation error, summing the tier's waves, and
/// Mobile-Low's none; from below, the underside.
#[test]
#[ignore = "needs a GPU"]
fn a_sea_draws_through_its_own_pipelines_on_every_tier() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let sea_look = |material| WaterLook {
        material,
        probe: None,
        shore_margin: 0.0,
        shown: true,
        ..WaterLook::default()
    };

    let mut harness = Harness::on(gpu.clone(), settings(), AMBIENT);
    harness.lake(&Lake::new(OPEN, 4), None);
    let frame = harness.settle(1);
    assert_eq!((frame.stats.water.pipelines, frame.stats.water.grid_draws), (2, 0), "no grid for a lake");
    harness.renderer.upload_sea(-1.0, None, sea_look(None)).expect("a sea");
    let frame = harness.settle(1);
    assert_eq!(frame.stats.water.pipelines, 4, "the grid's two beside the lake's");

    let mut declared = Harness::on(gpu.clone(), settings(), AMBIENT);
    let built = declared.renderer.prewarm(&PipelineInventory { ocean: true, ..PipelineInventory::default() });
    assert!(built >= 2, "the grid's two pipelines prewarmed: {built}");
    let before = declared.renderer.stats().pipelines;
    declared.renderer.upload_sea(-1.0, None, sea_look(None)).expect("a sea");
    let frame = declared.settle(1);
    assert_eq!(
        frame.stats.pipelines.first_use_builds, before.first_use_builds,
        "a declared sea builds nothing"
    );
    assert_eq!(frame.stats.water.pipelines, 2, "the grid's alone");

    let wavy = WaterMaterial { waves: swell(), ..still() };
    for tier in TierTable::shipped().tiers() {
        let settings = tier.render_settings();
        let ocean = settings.water.ocean;
        let mut harness = Harness::on(gpu.clone(), settings, AMBIENT);
        harness.camera = CameraData::look_at(
            Vec3::new(0.0, 4.0, 0.0),
            Vec3::new(0.0, -1.0, -12.0),
            Vec3::Y,
            FOV,
            1.0,
            0.05,
        );
        harness.sea = 1.0;
        let material = harness.material(&wavy);
        let sea = harness.renderer.upload_sea(-1.0, None, sea_look(Some(material))).expect("a sea");
        let frame = harness.settle(3);
        let water = frame.stats.water;
        assert_eq!(
            water.grid_draws,
            u32::from(ocean.rings) + 1,
            "{:?}: a draw a ring and the skirt",
            tier.id
        );
        let expected = if ocean.waves { settings.water.wave_count() as u32 } else { 0 };
        assert_eq!(water.waves, expected, "{:?}: the waves summed", tier.id);
        assert!(water.grid_vertices > 1000, "{:?}: {} vertices", tier.id, water.grid_vertices);
        assert!(
            frame.covered() > (SIDE * SIDE / 3) as usize,
            "{:?} draws the sea: {}",
            tier.id,
            frame.covered()
        );
        // From below, the underside alone.
        harness.camera = CameraData::look_at(
            Vec3::new(0.0, -6.0, 0.0),
            Vec3::new(0.0, 0.0, -12.0),
            Vec3::Y,
            FOV,
            1.0,
            0.05,
        );
        let frame = harness.settle(1);
        assert_eq!((frame.stats.water.draws, frame.stats.water.underside_draws), (0, 1), "{:?}", tier.id);
        assert!(harness.renderer.free_water(sea));
    }
}

/// The rings' joins leave no pinhole (M6 H1b, the review's T-junction question): a still, opaque sea seen at a
/// grazing angle, 2.5 m over it toward the horizon, about eyes that snap the rings differently and at a storm,
/// covers every pixel below its horizon in each column, so no ring's edge lets the cleared background through.
#[test]
#[ignore = "needs a GPU"]
fn the_seas_rings_leave_no_pinhole_at_a_grazing_angle() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let look = |material| WaterLook {
        material,
        probe: None,
        shore_margin: 0.0,
        shown: true,
        ..WaterLook::default()
    };
    let mut harness = Harness::on(gpu, settings(), AMBIENT);
    let opaque = WaterMaterial { clear_depth: 0.1, waves: swell(), ..still() };
    let material = harness.material(&opaque);
    harness.renderer.upload_sea(-1.0, None, look(Some(material))).expect("a sea");
    let (mut columns, mut holes) = (0, 0);
    for (share, eye) in [
        (0.0, Vec3::new(0.3, 1.5, -0.2)),
        (0.0, Vec3::new(13.7, 1.5, 5.1)),
        (1.0, Vec3::new(-6.6, 1.5, 21.9)),
    ] {
        harness.sea = share;
        for turn in [0.0_f32, 0.7, 1.9] {
            let ahead = Vec3::new(turn.sin(), 0.0, -turn.cos()) * 100.0;
            harness.camera = CameraData::look_at(eye, eye + ahead - Vec3::Y * 3.0, Vec3::Y, FOV, 1.0, 0.05);
            let frame = harness.settle(1);
            assert_eq!(frame.stats.water.grid_draws, 8, "the rings and the skirt");
            let drawn =
                |x: u32, y: u32| frame.pixels[(y * SIDE + x) as usize][..3].iter().any(|&value| value > 2);
            for x in 0..SIDE {
                let Some(top) = (0..SIDE).find(|&y| drawn(x, y)) else { continue };
                columns += 1;
                holes += (top..SIDE).filter(|&y| !drawn(x, y)).count();
            }
        }
    }
    assert!(columns > 9 * SIDE as usize / 2, "the sea fills the views' columns: {columns}");
    assert_eq!(holes, 0, "background pixels below the sea's horizon");
}

/// Running water (M6 H3b): over a shallow bed a metre from the shore, a current of 3.5 m/s foams by the river
/// cook's rapids rule and its foam rides on with the clock, while the same body still (no current, or the frame's
/// `still_water`) draws as still water to the byte and never moves; a fall's sheet and the foam where it lands
/// (M6 H8b) draw only where the water runs. The material draws no shore foam, no ripples and no reflection, so foam
/// is all that's added.
#[test]
#[ignore = "needs a GPU"]
fn running_water_foams_by_its_rapids_and_rides_the_clock() {
    // Half a metre deep, a metre from the shore, in every strip.
    let strips = [(5, 132); 4];
    let document = WaterMaterial {
        foam: Foam { color: [0.0, 1.0, 0.0], width: 0.0, softness: 0.2 },
        bands: DepthBands { middle: [0.3, 0.0, 0.3], deep: [0.3, 0.0, 0.3], ..DepthBands::default() },
        ..still()
    };
    let draw = |lake: &Lake, falls: &[WaterFall], time: f64, still_water: bool| {
        let mut harness = Harness::new(settings(), AMBIENT);
        harness.time = time;
        harness.still_water = still_water;
        let material = harness.material(&document);
        let look = WaterLook {
            material: Some(material),
            shown: true,
            falls: WaterFalls::new(falls),
            ..WaterLook::default()
        };
        harness.renderer.upload_water(lake.surface(), look).expect("a body");
        harness.settle(2)
    };
    let still_lake = Lake::new(strips, 4);
    let running_lake = Lake::new(strips, 4).running(3.5);
    let still = draw(&still_lake, &[], 1.0, false);
    assert_eq!(still.stats.water.flowing, 0);
    let running = draw(&running_lake, &[], 1.0, false);
    assert_eq!(running.stats.water.flowing, 1, "a body with a current flows");
    let green = |frame: &Frame| frame.pixels.iter().filter(|pixel| pixel[1] > pixel[0] + 40).count();
    assert_eq!(green(&still), 0, "still water draws no foam here");
    assert!(green(&running) > running.pixels.len() / 50, "rapids foam: {} pixels", green(&running));
    let later = draw(&running_lake, &[], 1.37, false);
    assert!(later.pixels != running.pixels, "its foam rides on with the clock");
    assert!(draw(&still_lake, &[], 1.37, false).pixels == still.pixels, "still water holds");
    let held = draw(&running_lake, &[], 1.0, true);
    assert_eq!(held.stats.water.flowing, 0);
    assert!(held.pixels == still.pixels, "drawn still, a running body is still water to the byte");
    // A slow current over the same bed foams nowhere: under the rapids' least speed.
    let slow = draw(&Lake::new(strips, 4).running(1.4), &[], 1.0, false);
    assert_eq!(green(&slow), 0, "a slow current draws no rapids");
    // A fall over the lake's middle (its `v` runs 0 to 1 across it) draws its sheet there and its foam past it, and
    // none on still water.
    let fall = WaterFall { along: [0.45, 0.55], width: [20.0, 20.0] };
    let falling = draw(&Lake::new(strips, 4).running(1.4), &[fall], 1.0, false);
    assert!(
        green(&falling) > falling.pixels.len() / 20,
        "a fall's sheet and foam: {} pixels",
        green(&falling)
    );
    let still_fall = draw(&still_lake, &[fall], 1.0, false);
    assert!(still_fall.pixels == still.pixels, "still water draws no fall");
}

/// A plane beach falling 1 in 8 to the east from its waterline at x = 0, at 2 m texels from x = -40 to +72 and
/// z = -32 to +32, its ring land beside the sand and open sea elsewhere, as the sea's coast cooks it (M6 H2): its
/// origin, texel, size and texels.
fn beach() -> ([f32; 2], f32, (u32, u32), Vec<InfoTexel>) {
    let (size, width, height) = (2.0_f32, 56_u32, 32_u32);
    let origin = [-40.0, -32.0];
    let mut texels = Vec::new();
    for j in 0..height {
        for i in 0..width {
            let x = origin[0] + (i as f32 + 0.5) * size;
            let ring = i == 0 || j == 0 || i == width - 1 || j == height - 1;
            let edge = if x < 0.0 { INLAND } else { OPEN_SEA };
            texels.push(if ring { edge } else { texel(x / 8.0, x, [0.0; 2]) });
        }
    }
    (origin, size, (width, height), texels)
}

/// The coast (M6 H2): `waves.wgsl`'s shore waves run in a compute pass over points from storage, the coast's info
/// texture read as the sea's vertex stage reads it.
struct ShoreSampler {
    gpu: GpuContext,
    pipeline: wgpu::ComputePipeline,
}

/// The coast's placement and train, and how much of each breaker's own wave the grid keeps, as a sample reads
/// them.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Coast {
    placement: [f32; 4],
    train: [f32; 4],
}

impl ShoreSampler {
    fn new() -> Self {
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let source = format!(
            "{}
@group(3) @binding(0) var<uniform> tested: Waves;
@group(3) @binding(1) var<storage, read> points: array<vec4<f32>>;
@group(3) @binding(2) var<storage, read_write> results: array<vec4<f32>>;
@group(3) @binding(3) var coast_map: texture_2d<f32>;
@group(3) @binding(4) var<uniform> coast: array<vec4<f32>, 2>;
@compute @workgroup_size(1)
fn cs_shore(@builtin(global_invocation_id) id: vec3<u32>) {{
    let point = points[id.x];
    let count = u32(point.w);
    let info = shore_info(coast_map, coast[0], point.xy);
    let train = coast[1].xy;
    let keep = coast[1].z;
    let swell = waves_displacement(tested, count, point.xy, point.z);
    let slope = waves_slope(tested, count, point.xy, point.z, 0.0);
    results[2u * id.x] = vec4<f32>(shore_moved(swell, info, train, point.z, keep), info.depth);
    results[2u * id.x + 1u] = vec4<f32>(shore_slope(slope, info, train, point.z, keep), info.shore, 0.0);
}}
",
            ShaderFile::join_compiled_in(&[ShaderFile::Frame, ShaderFile::Materials, ShaderFile::Waves]),
        );
        let module = gpu.device().create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shore sampler"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = gpu.device().create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("shore sampler"),
            layout: None,
            module: &module,
            entry_point: Some("cs_shore"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { gpu, pipeline }
    }

    /// The GPU's displacement and slope at the coast at each point (rest x, rest z, time, waves summed), each
    /// breaker's own wave kept by `keep` (the grid's fade with distance), and the map's depth and shore distance
    /// there.
    fn sample(
        &self,
        waves: &ResolvedWaves,
        coast: (&ShoreMap, ShoreTrain),
        points: &[[f32; 4]],
        keep: f32,
    ) -> Vec<(Vec3, Vec2, Vec2)> {
        use wgpu::util::DeviceExt;
        let (device, queue) = (self.gpu.device(), self.gpu.queue());
        let (map, train) = coast;
        let buffer = |size: usize, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: size as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let bytes = 2 * size_of_val(points);
        let uniforms =
            buffer(size_of::<ResolvedWaves>(), wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        let inputs = buffer(size_of_val(points), wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        let results = buffer(bytes, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        let read = buffer(bytes, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let placed = buffer(size_of::<Coast>(), wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        queue.write_buffer(&uniforms, 0, bytemuck::bytes_of(waves));
        queue.write_buffer(&inputs, 0, bytemuck::cast_slice(points));
        let (width, height) = map.size();
        let placement = sapphire_look::water::info_placement(map.origin(), map.texel(), width, height);
        let coast = Coast { placement, train: [train.amplitude, train.cycles, keep, 0.0] };
        queue.write_buffer(&placed, 0, bytemuck::bytes_of(&coast));
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("coast"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            bytemuck::cast_slice(map.texels()),
        );
        let view = texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(3),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: inputs.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: results.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 4, resource: placed.as_entire_binding() },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(3, &group, &[]);
            pass.dispatch_workgroups(points.len() as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&results, 0, &read, 0, read.size());
        queue.submit([encoder.finish()]);
        read.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let values: Vec<[f32; 4]> = {
            let mapped = read.get_mapped_range(..).expect("mapped");
            bytemuck::pod_collect_to_vec(&mapped[..])
        };
        read.unmap();
        values
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[moved, slope]| {
                (Vec3::from_slice(&moved[..3]), Vec2::new(slope[0], slope[1]), Vec2::new(moved[3], slope[2]))
            })
            .collect()
    }
}

/// GPU against CPU at the coast (M6 H2): the sea's shore waves and swash, at rest points from the sand out past the
/// shallows across the break and at five times, at a storm and half one, within 1e-3 m and 1e-3 of slope of the
/// twin's; and the height the twin reads where the GPU moved each point is the GPU's own, within 1e-3 m, as a
/// swimmer's bob reads it, the map read as the twin reads it. Far off, where the grid fades the breakers' own
/// waves out, the sea's waves still give way to them whole, so the open swell never crosses the waterline at any
/// distance; and outside the band the map reads its nearest edge texel, as the twin's does: land on its landward
/// side, where the sea rests under the sand, and open sea elsewhere.
#[test]
#[ignore = "needs a GPU"]
fn the_gpu_breaks_the_sea_on_its_coast_as_the_twin_does() {
    const TOLERANCE: f32 = 1e-3;
    let sampler = ShoreSampler::new();
    let (origin, texel, size, texels) = beach();
    let map = ShoreMap::new(origin, texel, size, texels).expect("whole");
    let storm = swell().set().expect("valid").resolve();
    for share in [1.0, 0.5] {
        let state = SeaState { storm, share };
        let (waves, train) = (state.waves(MAX_WAVES), state.shore());
        assert!(train.amplitude > 0.0);
        let mut points = Vec::new();
        for time in [0.0_f32, 3.3, 7.9, 41.37, 3599.9] {
            for index in 0..80 {
                let at = Vec2::new(index as f32 * 0.9 - 10.0, (index % 7) as f32 * 3.1 - 9.0);
                points.push([at.x, at.y, time, MAX_WAVES as f32]);
            }
        }
        let drawn = sampler.sample(&waves, (&map, train), &points, 1.0);
        let mut worst = (0.0_f32, 0.0_f32, 0.0_f32);
        let mut broke = 0;
        for (point, (moved, slope, read)) in points.iter().zip(&drawn) {
            let rest = Vec2::new(point[0], point[1]);
            let time = point[2];
            let info = map.at(rest);
            assert!(
                read.distance(Vec2::new(info.depth, info.shore)) <= TOLERANCE,
                "{point:?}: {read} {info:?}"
            );
            let twin = (
                waves.displacement_at_coast((&map, train), rest, time),
                waves.slope_at_coast((&map, train), rest, time),
            );
            let ground = rest + Vec2::new(moved.x, moved.z);
            let height = waves.height_at_coast((&map, train), ground, time);
            worst = (
                worst.0.max(moved.distance(twin.0)),
                worst.1.max(slope.distance(twin.1)),
                worst.2.max((height - moved.y).abs()),
            );
            assert!(
                moved.distance(twin.0) <= TOLERANCE && slope.distance(twin.1) <= TOLERANCE,
                "{share} of a storm, {point:?}: the GPU's {moved} and {slope}, the twin's {twin:?}"
            );
            assert!(
                (height - moved.y).abs() <= TOLERANCE,
                "{share}, {point:?}: the twin reads {height}, the GPU {moved}"
            );
            broke += usize::from(moved.distance(waves.displacement(rest, time)) > 0.05);
        }
        assert!(broke > points.len() / 4, "the breakers move the coast: {broke} of {}", points.len());
        let faded = sampler.sample(&waves, (&map, train), &points, 0.0);
        let mut held = 0;
        for (point, (moved, slope, _)) in points.iter().zip(&faded) {
            let (rest, time) = (Vec2::new(point[0], point[1]), point[2]);
            let info = map.at(rest);
            let give = 1.0 - train.breaker(&info, time).envelope;
            let swell = waves.displacement(rest, time);
            let left = (swell * give + Vec3::Y * train.lift(&info, time), waves.slope(rest, time) * give);
            assert!(
                moved.distance(left.0) <= TOLERANCE && slope.distance(left.1) <= TOLERANCE,
                "{share}, {point:?}, faded: the GPU's {moved} and {slope}, the swell's giving way {left:?}"
            );
            held += usize::from(give < 0.1 && swell.length() > 0.05);
        }
        assert!(held > points.len() / 10, "the swell gives way far off: {held} of {}", points.len());
        // Outside the band the shader reads its nearest edge texel, as the twin does: on its landward side the
        // land, where the sea rests under the sand however flat the beach; elsewhere open sea, whose waves are the
        // open sea's.
        let (land, open) = (Vec2::new(0.0, -32.0), Vec2::new(32.0, 32.0));
        let outside = [
            ((-45.0, 0.0), land),
            ((-41.0, 10.0), land),
            ((-20.0, -35.0), land),
            ((-200.0, 5.0), land),
            ((80.0, 0.0), open),
            ((10.0, 40.0), open),
            ((60.0, -50.0), open),
        ];
        let points: Vec<[f32; 4]> =
            outside.iter().map(|&((x, z), _)| [x, z, 7.9, MAX_WAVES as f32]).collect();
        for (((point, reads), (moved, slope, read)), at) in
            outside.iter().zip(sampler.sample(&waves, (&map, train), &points, 1.0)).zip(&points)
        {
            assert!(read.distance(*reads) <= 1e-4, "{point:?}: {read}");
            let rest = Vec2::from(*point);
            let twin = waves.displacement_at_coast((&map, train), rest, at[2]);
            assert!(moved.distance(twin) <= TOLERANCE, "{point:?}: the GPU's {moved}, the twin's {twin}");
            let expected = if *reads == land { Vec3::ZERO } else { waves.displacement(rest, at[2]) };
            assert!(moved.distance(expected) <= TOLERANCE, "{point:?}: {moved}");
            if *reads == land {
                assert!(slope.length() <= TOLERANCE, "{point:?}: {slope}");
            }
        }
        eprintln!(
            "{share} of a storm at the coast: within {} m, {} of slope and {} m of height",
            worst.0, worst.1, worst.2
        );
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_seas_bank_copies_its_rings_but_leaves_one_skirt_per_side() {
    let (origin, texel, (width, height), texels) = beach();
    let coast = WaterInfo { origin, texel, width, height, texels: &texels, flow_scale: 0.0 };
    let look = WaterLook { shown: true, shore_margin: 1.0, ..Default::default() };
    let mut harness = Harness::new(settings(), AMBIENT);
    let empty = harness.settle(2).stats.passes.main.triangles;
    for map in [None, Some(coast)] {
        let sea = harness.renderer.upload_sea(0.0, map, look).expect("sea");
        for y in [2.0, 0.0, -2.0] {
            harness.camera = CameraData::look_at(Vec3::Y * y, Vec3::NEG_Z, Vec3::Y, FOV, 1.0, 0.05);
            let stats = harness.settle(2).stats;
            assert!(stats.water.grid_draws > 0);
            assert_eq!(stats.water.triangles, stats.passes.main.triangles - empty);
        }
        assert!(harness.renderer.free_water(sea));
    }
}

/// The sea with its coast through the renderer (M6 H2): on every shipped tier a storm's sea over the beach draws
/// from above without a validation error, its coast's texture in its vertex stage, and moves near the shore as it
/// doesn't without; looking down past the band's landward side, where no ground covers it, the sea is drawn, its
/// pixels reading open sea there (the band's ring of land would draw it see-through); with shore waves off, its
/// coast's texture isn't uploaded, the sea drawn to the byte as one with no coast.
#[test]
#[ignore = "needs a GPU"]
fn a_sea_breaks_on_its_coast_on_every_tier() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let look = |material| WaterLook {
        material,
        probe: None,
        shore_margin: 1.0,
        shown: true,
        ..WaterLook::default()
    };
    let (origin, texel, (width, height), texels) = beach();
    let coast = WaterInfo { origin, texel, width, height, texels: &texels, flow_scale: 0.0 };
    let wavy = WaterMaterial { waves: swell(), ..still() };
    for tier in TierTable::shipped().tiers() {
        let settings = tier.render_settings();
        let seaward = (Vec3::new(-6.0, 3.0, 0.0), Vec3::new(8.0, -1.0, 0.0));
        let draw_from =
            |(eye, target): (Vec3, Vec3), settings: RenderSettings, coast: Option<WaterInfo<'_>>| {
                let mut harness = Harness::on(gpu.clone(), settings, AMBIENT);
                harness.camera = CameraData::look_at(eye, target, Vec3::Y, FOV, 1.0, 0.05);
                harness.sea = 1.0;
                let material = harness.material(&wavy);
                harness.renderer.upload_sea(0.0, coast, look(Some(material))).expect("a sea");
                harness.settle(3)
            };
        let draw = |settings, coast| draw_from(seaward, settings, coast);
        let with = draw(settings, Some(coast));
        let without = draw(settings, None);
        let mut off = settings;
        off.water.ocean.shore = false;
        let (off, bare) = (draw(off, Some(coast)), draw(off, None));
        assert_eq!(off.pixels, bare.pixels, "{:?}: shore waves off upload no coast", tier.id);
        let moved = with.pixels.iter().zip(&without.pixels).filter(|(a, b)| a != b).count();
        assert!(moved > 100, "{:?}: the coast draws: {moved} pixels", tier.id);
        assert!(with.covered() > (SIDE * SIDE / 4) as usize, "{:?}: {}", tier.id, with.covered());
        let inland =
            draw_from((Vec3::new(-70.0, 6.0, 0.0), Vec3::new(-80.0, 0.0, 0.0)), settings, Some(coast));
        let covered = inland.covered();
        assert!(
            covered > (SIDE * SIDE / 2) as usize,
            "{:?}: the sea past the land's edge: {covered}",
            tier.id
        );
    }
}

/// The desktops' refraction (M6 W4), under temporal AA with no MSAA, the main pass's depth its own or the scene
/// prepass's: a frame with a surface in view takes one half-sized copy of the scene's colour (its bytes in the
/// stats) and builds the copy's pipeline beside the pair; one looking at the sky, or at the underside alone from
/// below, takes none. Over nothing but black, the bent picture is the frame it replaces, so the lake covers the same
/// pixels, within 1%, and the same light, within 2%, as with refraction off; and none of it is a validation error.
#[test]
#[ignore = "needs a GPU"]
fn refraction_copies_the_scene_only_with_a_surface_in_view() {
    let lake = Lake::new([(2, 128), (6, 136), (14, 200), (255, 200)], 4);
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    for main_depth in [MainDepth::Own, MainDepth::FromPrepass] {
        let taa = RenderSettings { temporal: true, msaa: Msaa::Off, main_depth, ..RenderSettings::default() };
        let water = WaterSettings { refraction: true, ..WaterSettings::default() };
        let mut frames = Vec::new();
        for settings in [taa, RenderSettings { water, ..taa }] {
            let mut harness = Harness::on(gpu.clone(), settings, AMBIENT);
            harness.lake(&lake, None);
            let frame = harness.settle(3);
            let refracts = settings.water.refraction;
            assert_eq!(frame.stats.water.draws, 1, "{main_depth:?}");
            assert_eq!(frame.stats.water.refraction_copies, u32::from(refracts), "{main_depth:?}");
            let half = u64::from(SIDE.div_ceil(2));
            assert_eq!(frame.stats.water.refraction_bytes, u64::from(refracts) * half * half * 8);
            assert_eq!(frame.stats.water.pipelines, 2 + u32::from(refracts), "the copy's beside the pair");
            // With its own depth the main pass splits for the copy alone (M6 H4b).
            if frame.stats.main_depth == MainDepth::Own {
                let split = frame.stats.passes.main.split_render_passes;
                assert_eq!(split, u32::from(refracts), "{main_depth:?}: split for the copy alone");
            }
            frames.push((frame.covered(), frame.light()));

            // Looking up at the empty sky: no surface drawn, no copy.
            harness.camera = CameraData::look_at(
                Vec3::new(0.0, 6.0, 0.0),
                Vec3::new(0.0, 12.0, 4.0),
                Vec3::Y,
                FOV,
                1.0,
                0.05,
            );
            let sky = harness.settle(1);
            assert_eq!(sky.stats.water.draws + sky.stats.water.underside_draws, 0);
            assert_eq!((sky.stats.water.refraction_copies, sky.stats.water.refraction_bytes), (0, 0));

            // Looking straight up close enough to straddle all four side planes.
            harness.camera = CameraData::look_at(Vec3::Y, Vec3::Y * 2.0, Vec3::Z, FOV, 1.0, 0.05);
            let rear = harness.settle(1);
            assert_eq!(rear.stats.water.bound_pixels, 0);
            assert_eq!((rear.stats.water.draws, rear.stats.water.refraction_copies), (0, 0));

            // From below, the underside alone: no copy either.
            harness.camera = CameraData::look_at(
                Vec3::new(0.0, -1.0, 0.0),
                Vec3::new(1.5, 0.0, 0.0),
                Vec3::Y,
                FOV,
                1.0,
                0.05,
            );
            let below = harness.settle(1);
            assert_eq!((below.stats.water.draws, below.stats.water.underside_draws), (0, 1));
            assert_eq!(below.stats.water.refraction_copies, 0);
            if below.stats.main_depth == MainDepth::Own {
                assert_eq!(below.stats.passes.main.split_render_passes, 0, "no copy, no split");
            }
        }
        let ((off_covered, off_light), (on_covered, on_light)) = (frames[0], frames[1]);
        assert!(off_covered > 100, "{frames:?}");
        assert!(off_covered.abs_diff(on_covered) * 100 <= off_covered, "{main_depth:?}: {frames:?}");
        assert!((off_light - on_light).abs() <= off_light * 0.02, "{main_depth:?}: {frames:?}");
    }
}

/// The environment's alpha-tested surfaces in the scene prepass (M6 Z3, from its review of the frame): where the water
/// refracts it draws, and the fog cards with it, in a pass of their own that tests the scene prepass's depth, which
/// drew those surfaces uncut, so in their holes the water failed its test and the dry bed showed. A card cut wholly
/// away (its alpha under its cutoff everywhere) a metre over a refracting lake leaves the frame and the scene prepass's
/// depth those of the lake alone, byte for byte. Asked for the prepass's depth on a device that can take it, the lake
/// alone takes it and the frame with the card keeps its own, as the card's variant has no `Equal` twin.
#[test]
#[ignore = "needs a GPU"]
fn the_water_shows_through_an_alpha_tested_cards_holes_where_it_refracts() {
    let lake = Lake::new([(2, 128), (6, 136), (14, 200), (255, 200)], 4);
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let mut settings =
        RenderSettings { temporal: true, msaa: Msaa::Off, shadows: None, ..RenderSettings::default() };
    settings.water.refraction = true;
    let card = EnvironmentMaterial {
        base_color: [1.0, 1.0, 1.0, 0.0],
        alpha: AlphaMode::Mask { cutoff: 0.5 },
        ..EnvironmentMaterial::default()
    };
    let draw = |with_card: bool, settings: RenderSettings| {
        let mut harness = Harness::on(gpu.clone(), settings, AMBIENT);
        harness.lake(&lake, None);
        if with_card {
            let y = 1.0;
            let corners = [
                Vec3::new(-1.0, y, 1.0),
                Vec3::new(1.0, y, 1.0),
                Vec3::new(1.0, y, -1.0),
                Vec3::new(-1.0, y, -1.0),
            ];
            harness.quad(corners, Vec3::Y, &card);
        }
        harness.settle(3);
        harness.settle_reading_depth()
    };
    let (alone, alone_depth) = draw(false, settings);
    let (through, through_depth) = draw(true, settings);
    assert_eq!(through.stats.water.refraction_copies, 1, "the water refracts");
    let differing = alone.pixels.iter().zip(&through.pixels).filter(|(a, b)| a != b).count();
    assert!(alone.covered() > 100, "a lake in view");
    assert_eq!(differing, 0, "the water shows through the card's holes");
    let moved = alone_depth.iter().zip(&through_depth).filter(|(a, b)| a != b).count();
    assert_eq!(moved, 0, "the prepass's depth sees through the card");
    // The main pass's depth, asked for the prepass's (M6 F5), where the device has 32-bit depth with a stencil.
    if gpu.caps().depth32float_stencil8 {
        let asked = RenderSettings { main_depth: MainDepth::FromPrepass, ..settings };
        let (alone, _) = draw(false, asked);
        assert_eq!(
            alone.stats.main_depth,
            MainDepth::FromPrepass,
            "the lake alone takes the prepass's depth"
        );
        let (through, _) = draw(true, asked);
        assert_eq!(through.stats.main_depth, MainDepth::Own, "no `Equal` twin for the card");
    }
}

/// The environment's cut prepass (M6 Z3) is built at warm-up for a load that declares an alpha-tested environment
/// material: prewarmed from its key, it is built before the first frame, and a frame drawing the card over a lake
/// builds nothing on first use. A renderer that wasn't told builds it on first use, named.
#[test]
#[ignore = "needs a GPU"]
fn a_declared_alpha_tested_environment_material_builds_its_cut_prepass_at_warm_up() {
    use sapphire_assets::PipelineKey;
    use sapphire_assets::material::{MaterialFamily, MaterialFlags};
    let lake = Lake::new(OPEN, 4);
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let mut settings =
        RenderSettings { temporal: true, msaa: Msaa::Off, shadows: None, ..RenderSettings::default() };
    settings.water.refraction = true;
    let card =
        EnvironmentMaterial { alpha: AlphaMode::Mask { cutoff: 0.5 }, ..EnvironmentMaterial::default() };
    let corners = [
        Vec3::new(-1.0, 1.0, 1.0),
        Vec3::new(1.0, 1.0, 1.0),
        Vec3::new(1.0, 1.0, -1.0),
        Vec3::new(-1.0, 1.0, -1.0),
    ];
    let cut = |built: &[sapphire_render::BuiltPipeline]| {
        built.iter().filter(|built| built.pipeline.starts_with("environment prepass")).count()
    };
    // `Harness::quad`'s mesh: one slot of the card's family and flags, in floats.
    let key = PipelineKey {
        family: MaterialFamily::Environment,
        flags: MaterialFlags::ALPHA_TEST,
        format: PositionFormat::Float32,
        reflection: false,
    };
    let mut declared = Harness::on(gpu.clone(), settings, AMBIENT);
    let inventory = PipelineInventory {
        meshes: [key].into_iter().collect(),
        water: true,
        ..PipelineInventory::default()
    };
    declared.renderer.prewarm(&inventory);
    assert_eq!(cut(&declared.renderer.built_pipelines()), 1, "built at warm-up, before any frame");
    let before = declared.renderer.stats().pipelines.first_use_builds;
    declared.lake(&lake, None);
    declared.quad(corners, Vec3::Y, &card);
    declared.settle(2);
    let report = declared.renderer.first_use_report();
    assert_eq!(
        declared.renderer.stats().pipelines.first_use_builds,
        before,
        "nothing on first use: {report}"
    );
    assert_eq!(cut(&declared.renderer.built_pipelines()), 1, "and only once");

    let mut cold = Harness::on(gpu, settings, AMBIENT);
    cold.lake(&lake, None);
    cold.quad(corners, Vec3::Y, &card);
    cold.settle(1);
    let report = cold.renderer.first_use_report();
    assert!(
        report.builds.iter().any(|build| build.pipeline.starts_with("environment prepass")),
        "a first use, named: {report}"
    );
}

/// Refraction's front guard (M6 W4) over a lit, patterned bed: a stormy lake over a bed of white and black stripes
/// 0.25 m wide, 1.5 m down, seen from above and in front, with a red panel standing over the water, its foot clear of
/// the crests, every surface emissive so the light is its own. With refraction on, against the same frames with it
/// off, the stripes seen through the water move (the bed bends), and no water pixel takes the panel's red more than
/// two pixels from where the panel draws with it off (the half-sized copy's filter and the jitter span those): where
/// the slope's lean lands on the panel, which stands in front of the surface, the pixel reads its own.
#[test]
#[ignore = "needs a GPU"]
fn refraction_bends_the_bed_and_pulls_in_nothing_in_front_of_the_surface() {
    const REACH: i32 = 2;
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let glowing = |emission: [f32; 3]| EnvironmentMaterial {
        base_color: [0.0, 0.0, 0.0, 1.0],
        emission,
        emission_steady: 1.0,
        ..EnvironmentMaterial::default()
    };
    let water = WaterMaterial { waves: stormy(), clear_depth: 6.0, ..still() };
    let lake = Lake::new(OPEN, 32);
    let draw = |refraction: bool| {
        let mut settings = RenderSettings { temporal: true, msaa: Msaa::Off, ..RenderSettings::default() };
        settings.water.refraction = refraction;
        let mut harness = Harness::on(gpu.clone(), settings, AMBIENT);
        harness.camera =
            CameraData::look_at(Vec3::new(0.0, 4.0, 3.5), Vec3::new(0.0, 0.0, -0.5), Vec3::Y, FOV, 1.0, 0.05);
        harness.time = 12.5;
        harness.sea = 1.0;
        let (white, black) = (glowing([1.0; 3]), glowing([0.0; 3]));
        for stripe in 0..20 {
            let (x0, x1) = (-2.5 + 0.25 * stripe as f32, -2.25 + 0.25 * stripe as f32);
            let (z0, z1, y) = (-2.5, 2.5, -1.5);
            let corners =
                [Vec3::new(x0, y, z0), Vec3::new(x0, y, z1), Vec3::new(x1, y, z1), Vec3::new(x1, y, z0)];
            harness.quad(corners, Vec3::Y, if stripe % 2 == 0 { &white } else { &black });
        }
        let (bottom, top, z) = (1.0, 1.8, 0.5);
        let panel = [
            Vec3::new(-0.4, bottom, z),
            Vec3::new(0.4, bottom, z),
            Vec3::new(0.4, top, z),
            Vec3::new(-0.4, top, z),
        ];
        harness.quad(panel, Vec3::Z, &glowing([1.0, 0.0, 0.0]));
        let material = harness.material(&water);
        harness.lake(&lake, Some(material));
        harness.settle(8)
    };
    let (off, on) = (draw(false), draw(true));
    assert_eq!((off.stats.water.refraction_copies, on.stats.water.refraction_copies), (0, 1));
    let linear = |pixel: [u8; 4]| {
        Vec3::new(srgb_to_linear(pixel[0]), srgb_to_linear(pixel[1]), srgb_to_linear(pixel[2]))
    };
    let red = |pixel: [u8; 4]| {
        let color = linear(pixel);
        color.x > 0.1 && color.x > 2.0 * color.y.max(color.z)
    };
    let side = SIDE as i32;
    let panel_near = |x: i32, y: i32| {
        (-REACH..=REACH).any(|dy| {
            (-REACH..=REACH).any(|dx| {
                let (u, v) = (x + dx, y + dy);
                (0..side).contains(&u) && (0..side).contains(&v) && red(off.pixels[(v * side + u) as usize])
            })
        })
    };
    let (mut panel, mut leaked, mut water, mut bent) = (0, Vec::new(), 0, 0);
    for y in 0..side {
        for x in 0..side {
            let index = (y * side + x) as usize;
            let (was, seen) = (off.pixels[index], on.pixels[index]);
            if red(was) {
                panel += 1;
            } else if panel_near(x, y) {
                continue;
            } else if red(seen) {
                leaked.push((x, y));
            } else {
                water += 1;
                if (linear(seen) - linear(was)).abs().max_element() > 0.05 {
                    bent += 1;
                }
            }
        }
    }
    eprintln!("the panel {panel} pixels; {} leaked; {bent} of {water} pixels bent", leaked.len());
    assert!(panel > 200, "the panel draws: {panel} pixels");
    assert!(
        leaked.is_empty(),
        "{} pixels took the panel's red: {:?}",
        leaked.len(),
        &leaked[..leaked.len().min(16)]
    );
    assert!(bent * 10 > water, "the bed bends: {bent} of {water} pixels moved");
}

/// Under water (M6 W4) on every shipped tier: from a metre under a lake, looking up and out, the frame with the
/// water's fog (`FogStats::underwater`) draws a different picture from the same frame without it, and neither it
/// nor the frames after it build a pipeline: post's, the water's and every other family's builds stand as they did
/// above the water: a load that declares water builds the fogged pipelines with it compiled in
/// (`FOG_UNDER_WATER`), and the fog's uniforms alone draw it.
#[test]
#[ignore = "needs a GPU"]
fn going_under_water_builds_no_pipeline_on_any_tier() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let lake = Lake::new(OPEN, 4);
    let water = Underwater { surface_y: 0.0, tint: Vec3::new(0.05, 0.2, 0.25), density: 0.4, frozen: false };
    for tier in TierTable::shipped().tiers() {
        let mut harness = Harness::on(gpu.clone(), tier.render_settings(), AMBIENT);
        // A load that declares water builds the fogged pipelines with the water's fog compiled in.
        harness.renderer.prewarm(&PipelineInventory { water: true, ..PipelineInventory::default() });
        harness.lake(&lake, None);
        let above = harness.settle(3);
        assert!(!above.stats.fog.underwater, "{:?}", tier.id);
        harness.camera =
            CameraData::look_at(Vec3::new(0.0, -1.0, 0.0), Vec3::new(1.5, 0.0, 0.0), Vec3::Y, FOV, 1.0, 0.05);
        let dry = harness.settle(2);
        assert!(!dry.stats.fog.underwater, "{:?}", tier.id);
        harness.underwater = Some(water);
        let wet = harness.settle(2);
        assert!(wet.stats.fog.underwater, "{:?}: the water's fog", tier.id);
        assert_eq!(wet.stats.water.underside_draws, 1, "{:?}", tier.id);
        assert!((wet.light() - dry.light()).abs() > dry.light() * 0.01, "{:?}: the fog drawn", tier.id);
        let (before, after) = (above.stats.pipelines, wet.stats.pipelines);
        assert_eq!(
            after.first_use_builds, before.first_use_builds,
            "{:?}: nothing built under water",
            tier.id
        );
        assert_eq!(after.frame_thread_builds, before.frame_thread_builds, "{:?}", tier.id);
        assert_eq!(wet.stats.water.pipelines, above.stats.water.pipelines, "{:?}", tier.id);
        assert_eq!(wet.stats.post.pipelines, above.stats.post.pipelines, "{:?}: post's", tier.id);
        assert_eq!(
            wet.stats.post.first_use_builds, above.stats.post.first_use_builds,
            "{:?}: post's",
            tier.id
        );
    }
}

/// A tier change in place under water (M6 W4): from Desktop-High to Mobile-High while the camera is in a lake whose
/// load declared water, the new tier's fogged pipelines take the water's fog with them, so its frames under water
/// build nothing; a change on a load that declared none, the camera dry, adds none, so the first frame under water
/// after it builds the fogged pipelines again with it, as a first use.
#[test]
#[ignore = "needs a GPU"]
fn a_tier_change_carries_the_waters_fog_and_adds_none_to_a_dry_load() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let tiers = TierTable::shipped();
    let (from, to) = (tiers.tiers()[0].render_settings(), tiers.tiers()[2].render_settings());
    let water = Underwater { surface_y: 0.0, tint: Vec3::new(0.05, 0.2, 0.25), density: 0.4, frozen: false };
    let lake = Lake::new(OPEN, 4);
    for declared in [true, false] {
        let mut harness = Harness::on(gpu.clone(), from, AMBIENT);
        if declared {
            harness.renderer.prewarm(&PipelineInventory { water: true, ..PipelineInventory::default() });
        }
        harness.lake(&lake, None);
        harness.camera =
            CameraData::look_at(Vec3::new(0.0, -1.0, 0.0), Vec3::new(1.5, 0.0, 0.0), Vec3::Y, FOV, 1.0, 0.05);
        harness.underwater = declared.then_some(water);
        let before = harness.settle(3);
        assert_eq!(before.stats.fog.underwater, declared);
        harness.change_tier(to);
        let builds = harness.renderer.stats().pipelines.first_use_builds;
        harness.underwater = Some(water);
        let after = harness.settle(2);
        assert!(after.stats.fog.underwater, "declared {declared}");
        let built = after.stats.pipelines.first_use_builds - builds;
        if declared {
            assert_eq!(built, 0, "the new tier's frames under water build nothing");
            assert_eq!(after.stats.pipelines.frame_thread_builds, 0);
        } else {
            assert!(built > 0, "a dry load's change adds no water's fog: its first frame under builds it");
        }
    }
}

/// Rain at its heaviest, ringing every surface it falls on (M6 H6), past `shelter`.
fn raining(shelter: Option<ShelterMap>) -> PrecipitationFrame {
    let rain = Precipitation { kind: PrecipitationKind::Rain, density: 1.0, size: 1.0, speed: 1.0 };
    PrecipitationFrame {
        layers: [Some(rain), None, None],
        shelter: shelter.map(Arc::new),
        rings: 1.0,
        water: None,
    }
}

/// A roof 3 m over the whole lake: a shelter map from -4 m to 4 m on both sides, in 0.5 m texels.
fn roofed() -> ShelterMap {
    let mut map = ShelterMap::open([-4.0, -4.0], 2.0, 16);
    map.heights.fill(encode_height(3.0));
    map
}

/// `settings` drawing no drops, so a frame shows the rain on the water alone.
fn without_drops(settings: RenderSettings) -> RenderSettings {
    RenderSettings {
        precipitation: PrecipitationSettings { drops: 0, splashes: false, ..settings.precipitation },
        ..settings
    }
}

/// Still water that reflects a bright sky whole, so a ring's tilt of the normal shows in Fresnel's share.
fn reflecting() -> WaterMaterial {
    WaterMaterial { reflection: 1.0, ..still() }
}

/// The rain on the lake from close and low, the rings' waves a few pixels wide (a pixel about 5 mm across, under
/// their fade): `settings`, at `time`, under `precipitation`.
fn rain_on_the_lake(
    gpu: &Arc<GpuContext>,
    settings: RenderSettings,
    time: f64,
    precipitation: PrecipitationFrame,
) -> Frame {
    let light = Light { ambient: 0.2, sky: Vec3::ONE, key: 0.0, key_direction: Vec3::NEG_Y };
    let mut harness = Harness::on(gpu.clone(), without_drops(settings), light);
    harness.camera = CameraData::look_at(Vec3::new(0.0, 0.6, 1.0), Vec3::ZERO, Vec3::Y, 0.3, 1.0, 0.05);
    harness.time = time;
    harness.precipitation = precipitation;
    let material = harness.material(&reflecting());
    harness.lake(&Lake::new(OPEN, 4), Some(material));
    harness.settle(2)
}

/// The rain rings open water (M6 H6), the tier's three layers, and none where the shelter map stands a roof over
/// it: there the lake draws as a dry frame's, to the byte, as a floor under a roof stays dry (W7).
#[test]
#[ignore = "needs a GPU"]
fn rain_rings_open_water_and_none_under_shelter() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let time = 10.3;
    let dry = rain_on_the_lake(&gpu, settings(), time, PrecipitationFrame::default());
    assert_eq!(dry.stats.water.rain_rings, 0, "nothing falls");
    let open = rain_on_the_lake(&gpu, settings(), time, raining(None));
    assert_eq!(open.stats.water.rain_rings, 3, "the desktops' layers");
    let ringing = open.pixels.iter().zip(&dry.pixels).filter(|(a, b)| a != b).count();
    assert!(ringing > open.pixels.len() / 50, "rings bend the open water: {ringing} pixels");
    let sheltered = rain_on_the_lake(&gpu, settings(), time, raining(Some(roofed())));
    assert!(sheltered.pixels == dry.pixels, "under the roof, as dry");
}

/// Mobile-Low rings no water in the rain, as it rings no puddle (M6 H6); and on every tier a dry frame draws water as
/// one with the rain's rings and whitecaps built off, to the byte, as does a sea's share up to half (the rain
/// preset's 0.45) with waves summed, which takes no storm's look.
#[test]
#[ignore = "needs a GPU"]
fn mobile_low_rings_no_water_and_dry_or_calm_water_draws_as_before() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let table = TierTable::shipped();
    let low = table.get(TierId::MobileLow).render_settings();
    let low = RenderSettings { water: low.water, rain_surfaces: low.rain_surfaces, ..settings() };
    let dry = rain_on_the_lake(&gpu, low, 10.3, PrecipitationFrame::default());
    let rain = rain_on_the_lake(&gpu, low, 10.3, raining(None));
    assert_eq!(rain.stats.water.rain_rings, 0);
    assert!(rain.pixels == dry.pixels, "Mobile-Low's water as dry in the rain");

    let lake = Lake::new([(10, 200), (20, 200), (30, 200), (40, 200)], 16);
    let document = WaterMaterial { waves: stormy(), ..WaterMaterial::default() };
    for tier in table.tiers() {
        let shipped = tier.render_settings();
        let before = RenderSettings {
            water: WaterSettings { rain_rings: 0, whitecaps: false, ..shipped.water },
            ..shipped
        };
        let draw = |settings: RenderSettings, sea: f32| {
            let mut harness = Harness::on(gpu.clone(), settings, AMBIENT);
            harness.camera = CameraData::look_at(
                Vec3::new(0.0, 3.0, 4.0),
                Vec3::new(0.0, 0.0, -0.5),
                Vec3::Y,
                FOV,
                1.0,
                0.05,
            );
            harness.time = 12.5;
            harness.sea = sea;
            let material = harness.material(&document);
            harness.lake(&lake, Some(material));
            harness.settle(3)
        };
        for sea in [0.0, 0.45, 0.5] {
            let now = draw(shipped, sea);
            assert!(now.pixels == draw(before, sea).pixels, "{:?} at a sea of {sea}", tier.id);
            assert_eq!(now.stats.water.rain_rings, 0, "{:?}: a dry frame walks no ring", tier.id);
        }
    }
}

/// One wave 2 m long across the sea, whose crests break white in a storm (M6 H6).
fn short_wave() -> Waves {
    Waves {
        gerstner: vec![GerstnerWave {
            direction: [1.0, 0.0],
            wavelength: 2.0,
            amplitude: 0.05,
            steepness: 0.5,
            speed: None,
        }],
        details: Vec::new(),
    }
}

/// A storm's share (M6 H6) greys and darkens the bands as `water_storm_band` says (still water, no waves: what's
/// drawn is the band times its alpha), and breaks whitecaps on the sea's waves' crests where the tier draws them:
/// a short wave's crests across the sea, white where they rise, on Desktop-High and none with whitecaps off; a
/// lake with the same waves breaks none.
#[test]
#[ignore = "needs a GPU"]
fn a_storm_greys_the_bands_and_breaks_whitecaps_on_the_crests() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let lake = Lake::new(OPEN, 32);
    let flat = |sea: f32| {
        let mut harness = Harness::on(gpu.clone(), settings(), AMBIENT);
        harness.sea = sea;
        let material = harness.material(&still());
        harness.lake(&lake, Some(material));
        harness.settle(2)
    };
    let calm = flat(0.0);
    let point = Lake::strip(1);
    for sea in [0.75, 1.0] {
        let storm = storm_share(sea);
        let band = calm.at(point);
        let grey = Vec3::splat(band.dot(Vec3::new(0.2126, 0.7152, 0.0722)));
        let expected = band.lerp(grey, 0.6 * storm) * (1.0 - 0.35 * storm);
        let seen = flat(sea).at(point);
        assert!(
            (seen - expected).abs().max_element() <= 0.01,
            "a sea of {sea}: drawn {seen}, {expected} expected"
        );
    }

    // One wave 2 m long across the sea: its crests (a share of its steepness over 0.6) break white.
    let document = WaterMaterial { waves: short_wave(), ..still() };
    let draw = |whitecaps: bool, sea: bool| {
        let water = WaterSettings { whitecaps, ..settings().water };
        let mut harness = Harness::on(gpu.clone(), RenderSettings { water, ..settings() }, AMBIENT);
        harness.sea = 1.0;
        harness.time = 3.25;
        let material = harness.material(&document);
        if sea {
            harness.camera = CameraData::look_at(
                Vec3::new(0.0, 3.0, 0.0),
                Vec3::new(0.0, -1.0, -6.0),
                Vec3::Y,
                FOV,
                1.0,
                0.05,
            );
            let look = WaterLook {
                material: Some(material),
                probe: None,
                shore_margin: 0.0,
                shown: true,
                ..WaterLook::default()
            };
            let _sea = harness.renderer.upload_sea(-1.0, None, look).expect("a sea");
            harness.settle(2)
        } else {
            harness.lake(&lake, Some(material));
            harness.settle(2)
        }
    };
    let lake_capped = draw(true, false);
    assert!(lake_capped.pixels == draw(false, false).pixels, "a lake breaks no whitecaps");
    let capped = draw(true, true);
    let bare = draw(false, true);
    let lighter = |(a, b): &(&[u8; 4], &[u8; 4])| a != b && (0..3).all(|c| a[c] >= b[c]);
    let whiter = capped.pixels.iter().zip(&bare.pixels).filter(lighter).count();
    assert!(whiter > capped.pixels.len() / 20, "whitecaps lighten the crests: {whiter} pixels");
    assert!(capped.light() > bare.light(), "the caps' foam is brighter than the storm's grey bands");
}

/// A storm's whitecaps give way to the coast's breakers as the sea's own waves do (M6 H6 over H2): looking down on
/// the beach's water about 9 to 11 m out, where the bed is some 1.2 m deep (under the breakers' 4 m) and the
/// breaker's envelope whole, the sea draws as with whitecaps off, to the byte, though with no coast the same view
/// breaks them; 44 m out, past the breakers' 30 m, they break as before.
#[test]
#[ignore = "needs a GPU"]
fn whitecaps_give_way_to_the_coasts_breakers() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let (origin, texel, (width, height), texels) = beach();
    let coast = WaterInfo { origin, texel, width, height, texels: &texels, flow_scale: 0.0 };
    let document = WaterMaterial { waves: short_wave(), ..still() };
    let draw = |x: f32, whitecaps: bool, coast: Option<WaterInfo<'_>>| {
        let water = WaterSettings { whitecaps, ..settings().water };
        let mut harness = Harness::on(gpu.clone(), RenderSettings { water, ..settings() }, AMBIENT);
        harness.sea = 1.0;
        harness.time = 3.25;
        harness.camera =
            CameraData::look_at(Vec3::new(x, 2.5, 0.0), Vec3::new(x, 0.0, 0.0), Vec3::NEG_Z, FOV, 1.0, 0.05);
        let material = harness.material(&document);
        let look = WaterLook {
            material: Some(material),
            probe: None,
            shore_margin: 1.0,
            shown: true,
            ..WaterLook::default()
        };
        let _sea = harness.renderer.upload_sea(0.0, coast, look).expect("a sea");
        harness.settle(2)
    };
    let apart = |a: Frame, b: Frame| a.pixels.iter().zip(&b.pixels).filter(|(a, b)| a != b).count();
    let threshold = (SIDE * SIDE / 20) as usize;
    let open = apart(draw(10.0, true, None), draw(10.0, false, None));
    assert!(open > threshold, "with no coast, whitecaps break near the waterline: {open} pixels");
    let near = (draw(10.0, true, Some(coast)), draw(10.0, false, Some(coast)));
    assert!(near.0.pixels == near.1.pixels, "none where the breaker is whole");
    let far = apart(draw(44.0, true, Some(coast)), draw(44.0, false, Some(coast)));
    assert!(far > threshold, "past the breakers, whitecaps break: {far} pixels");
}

/// A ring event at `at`, `age` seconds old, at full strength and a stroke's size (M6 W5).
fn ring(at: Vec3, age: f32) -> RingEvent {
    RingEvent { at, age, velocity: [0.0; 2], strength: 1.0, size: 1.0 }
}

/// Ring events at points (M6 W5): seen from 3 m straight above a still lake, a ring half a second old changes the
/// pixels in an annulus about where it started (its crest at 0.8 × 0.5 m, its packet 0.16 m each way) and nowhere
/// else; the same frame with no event draws as a renderer whose tier compiles the events out, to the byte; past the
/// tier's most the rest are counted and not drawn; and one more than a metre under the surface's height bends none.
#[test]
#[ignore = "needs a GPU"]
fn a_ring_event_bends_the_water_about_its_point_alone() {
    let eye = Vec3::new(0.0, 3.0, 0.0);
    let draw = |events: Vec<RingEvent>, ring_events: u8| {
        let water = WaterSettings { ring_events, ..settings().water };
        let mut harness = Harness::new(RenderSettings { water, ..settings() }, AMBIENT);
        harness.camera = CameraData::look_at(eye, Vec3::ZERO, Vec3::NEG_Z, FOV, 1.0, 0.05);
        harness.light =
            Light { ambient: 0.4, sky: Vec3::splat(0.8), key: 2.0, key_direction: Vec3::new(0.3, -1.0, 0.2) };
        let document = WaterMaterial { reflection: 1.0, ..still() };
        let material = harness.material(&document);
        harness.lake(&Lake::new(OPEN, 8), Some(material));
        harness.ring_events = events;
        harness.settle(2)
    };
    let none = draw(Vec::new(), 32);
    let compiled_out = draw(Vec::new(), 0);
    assert!(none.pixels == compiled_out.pixels, "no event draws as none compiled in");
    assert_eq!((none.stats.water.ring_events, none.stats.water.ring_events_dropped), (0, 0));

    let centre = Vec3::new(0.3, 0.0, -0.2);
    let ringed = draw(vec![ring(centre, 0.5)], 32);
    assert_eq!(ringed.stats.water.ring_events, 1);
    let world_from_clip = (none.camera.proj * none.camera.view).inverse();
    let (mut inside, mut stray) = (0, Vec::new());
    for y in 0..SIDE {
        for x in 0..SIDE {
            let index = (y * SIDE + x) as usize;
            if none.pixels[index] == ringed.pixels[index] {
                continue;
            }
            let ndc = Vec3::new(
                (x as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0,
                1.0 - (y as f32 + 0.5) / SIDE as f32 * 2.0,
                0.5,
            );
            let dir = (world_from_clip.project_point3(ndc) - eye).normalize();
            let on_surface = eye + dir * (-eye.y / dir.y);
            let radius = Vec2::new(on_surface.x - centre.x, on_surface.z - centre.z).length();
            // The crest at 0.4 m, the packet 0.16 m each way, and a pixel (2 cm here) and the jitter either side.
            if (0.4 - 0.16 - 0.04..0.4 + 0.16 + 0.04).contains(&radius) {
                inside += 1;
            } else {
                stray.push((x, y, radius));
            }
        }
    }
    eprintln!("a ring: {inside} pixels in its annulus, {} elsewhere", stray.len());
    assert!(inside > 50, "the ring shows: {inside} pixels");
    assert!(stray.is_empty(), "{:?}", &stray[..stray.len().min(8)]);

    let many: Vec<RingEvent> =
        (0..10).map(|index| ring(Vec3::new(-1.5 + 0.3 * index as f32, 0.0, 1.0), 0.5)).collect();
    let capped = draw(many, 8);
    assert_eq!((capped.stats.water.ring_events, capped.stats.water.ring_events_dropped), (8, 2));

    let below = draw(vec![ring(Vec3::new(centre.x, -1.2, centre.z), 0.5)], 32);
    assert!(below.pixels == none.pixels, "a ring more than a metre under the surface bends none of it");
}

/// A swimmer's back just under the surface takes no contact foam (M6 W5, W4's leftover): under temporal AA, seen at
/// 60° above the horizon, a level top 0.12 m under the surface is about 0.14 m of water away along its rays, inside
/// the 0.35 m line, so the ray's run alone would foam it; its own face, level by the prepass's neighbouring depths,
/// takes none: no pixel changes against the same lake with no foam line, but a few at its rim, where the jitter
/// meets the lake's open water. A block standing up through the surface still takes the line about its foot.
#[test]
#[ignore = "needs a GPU"]
fn foam_leaves_a_swimmers_back_just_under_the_surface() {
    const HALF_TOP: f32 = 0.6;
    let elevation = 60.0_f32.to_radians();
    let eye = Vec3::new(0.0, 3.0 * elevation.sin(), 3.0 * elevation.cos());
    let taa = RenderSettings { temporal: true, msaa: Msaa::Off, ..RenderSettings::default() };
    let draw = |top: f32, width: f32, front: bool| {
        let mut harness = Harness::new(taa, AMBIENT);
        harness.camera = CameraData::look_at(eye, Vec3::ZERO, Vec3::Y, FOV, 1.0, 0.05);
        let document = WaterMaterial { foam: Foam { width, ..Foam::default() }, ..still() };
        let material = harness.material(&document);
        if front {
            harness.wall(HALF_TOP, HALF_TOP, (-1.5, top));
        }
        let corners = [
            Vec3::new(-HALF_TOP, top, HALF_TOP),
            Vec3::new(HALF_TOP, top, HALF_TOP),
            Vec3::new(HALF_TOP, top, -HALF_TOP),
            Vec3::new(-HALF_TOP, top, -HALF_TOP),
        ];
        harness.quad(corners, Vec3::Y, &EnvironmentMaterial::default());
        harness.lake(&Lake::new(OPEN, 4).running(3.0), Some(material));
        harness.settle(16)
    };
    let foamed = |top: f32, front: bool| {
        let (bare, foamed) = (draw(top, 0.0, front), draw(top, 0.35, front));
        let back = bare.pixels.iter().zip(&foamed.pixels);
        let changed = back.filter(|(bare, foamed)| (0..3).any(|c| bare[c].abs_diff(foamed[c]) > 2)).count();
        let covered = bare.covered();
        (changed, covered)
    };
    let ((back, covered), (through, _)) = (foamed(-0.12, false), foamed(0.3, true));
    eprintln!("foam: {back} pixels over a back just under the surface, {through} about the block through it");
    assert!(covered > 2000, "the back is in view: {covered} pixels");
    assert!(back <= 16, "the back just under the surface takes no foam but at its rim: {back} pixels");
    assert!(through > 20, "the block through the surface takes the line: {through} pixels");
}

/// Mobile-High's settings with the characters' planar reflection `on` or not (M6 W11).
fn mobile_high(on: bool) -> RenderSettings {
    let settings = TierTable::shipped().get(TierId::MobileHigh).render_settings();
    assert!(settings.planar_reflection, "Mobile-High mirrors characters in water");
    RenderSettings { planar_reflection: on, ..settings }
}

/// The ball standing over the lake's far side in the planar tests: red, 0.3 m, its bottom 0.2 m over the water.
const BALL: Vec3 = Vec3::new(0.0, 0.5, -1.5);
const BALL_RADIUS: f32 = 0.3;
/// The eye looking down the lake at it: the ball's mirror image lies in the water between them.
const PLANAR_EYE: Vec3 = Vec3::new(0.0, 0.8, 3.0);

/// The planar tests' light: the hemisphere at 1 and a grey sky the water reflects, which a ball's image covers.
const PLANAR_LIGHT: Light = Light { sky: Vec3::splat(0.6), ..AMBIENT };
const RED: Vec3 = Vec3::new(1.0, 0.0, 0.0);

/// The planar tests' frame: `settings`, the lakes `lakes` (each a full mirror, still), a ball of `ball`'s colour at
/// `at` if any, seen from `PLANAR_EYE` looking at `toward`.
fn planar_frame(
    gpu: &Arc<GpuContext>,
    settings: RenderSettings,
    lakes: &[Lake],
    ball: Option<(Vec3, Vec3)>,
    toward: Vec3,
) -> Frame {
    let mut harness = Harness::on(gpu.clone(), settings, PLANAR_LIGHT);
    harness.camera = CameraData::look_at(PLANAR_EYE, toward, Vec3::Y, FOV, 1.0, 0.05);
    let mirror = harness.material(&WaterMaterial { reflection: 1.0, ..still() });
    for lake in lakes {
        harness.lake(lake, Some(mirror));
    }
    if let Some((at, rgb)) = ball {
        harness.character(at, BALL_RADIUS, rgb);
    }
    harness.settle(4)
}

/// [`planar_frame`] with the lake about the origin if `lake` and a ball of `rgb` at `BALL` if any.
fn planar_scene(gpu: &Arc<GpuContext>, settings: RenderSettings, lake: bool, ball: Option<Vec3>) -> Frame {
    let lakes = if lake { vec![Lake::new(OPEN, 4)] } else { Vec::new() };
    planar_frame(gpu, settings, &lakes, ball.map(|rgb| (BALL, rgb)), Vec3::new(0.0, 0.0, -1.0))
}

/// Where the ray from the eye to `point`'s image in the plane at height 0 meets the plane.
fn on_the_water(point: Vec3) -> Vec3 {
    at_height(point, 0.0)
}

/// Where the ray from the eye to `point`'s image under the plane y = 0 crosses the height `y`.
fn at_height(point: Vec3, y: f32) -> Vec3 {
    let image = Vec3::new(point.x, -point.y, point.z);
    PLANAR_EYE + (image - PLANAR_EYE) * ((PLANAR_EYE.y - y) / (PLANAR_EYE.y - image.y))
}

fn planar_gpu() -> Arc<GpuContext> {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"))
}

/// The characters' planar reflection (M6 W11): on Mobile-High a character standing over the lake shows in the
/// water's pixels where its mirror image lies, red over the sky's reflection, and the frame is the one without the
/// mirror everywhere else, to the byte outside the image's bounds as seen (the ball itself, the water around the
/// image and the ground beyond). The frame counts one mirrored frame, its one character and the target's bytes, a
/// quarter of the scene's pixels.
#[test]
#[ignore = "needs a GPU"]
fn a_character_over_the_water_shows_in_it_on_mobile_high_and_nowhere_else() {
    let gpu = planar_gpu();
    let (mirrored, plain) = (
        planar_scene(&gpu, mobile_high(true), true, Some(RED)),
        planar_scene(&gpu, mobile_high(false), true, Some(RED)),
    );
    assert_eq!(
        mirrored.stats.pipelines.first_use_builds, plain.stats.pipelines.first_use_builds,
        "the mirror builds no pipeline of its own"
    );
    let stats = mirrored.stats.planar_reflection;
    assert!(stats.enabled && stats.mirrored && stats.characters == 1, "{stats:?}");
    let (width, height) = mirrored.stats.scene_size;
    assert_eq!(stats.size, (width.div_ceil(2), height.div_ceil(2)));
    assert_eq!(stats.bytes, u64::from(stats.size.0) * u64::from(stats.size.1) * 8);
    let off = plain.stats.planar_reflection;
    assert!(!off.enabled && !off.mirrored && off.bytes == 0, "{off:?}");
    // The ball's image through the water: its centre's ray from the eye meets the water at z ≈ 0.23.
    let image = Vec3::new(BALL.x, -BALL.y, BALL.z);
    let crossing = PLANAR_EYE.y / (PLANAR_EYE.y - image.y);
    let surface = PLANAR_EYE + (image - PLANAR_EYE) * crossing;
    let (red, sky) = (mirrored.at(surface), plain.at(surface));
    // The ball covers the sky's reflection: its green goes, its red stays.
    assert!(
        sky.y - red.y > 0.03 && red.x - red.y > sky.x - sky.y + 0.03,
        "the ball in the water: {red} over {sky}"
    );
    // Every pixel that differs lies within the image's bounds as seen, two of the mirror's pixels out.
    let view_proj = mirrored.camera.proj * mirrored.camera.view;
    let corners = (0..8).map(|corner: u32| {
        let pick = |bit: u32| if corner >> bit & 1 == 1 { BALL_RADIUS } else { -BALL_RADIUS };
        let ndc = view_proj.project_point3(image + Vec3::new(pick(0), pick(1), pick(2)));
        Vec2::new((ndc.x + 1.0) * 0.5 * SIDE as f32, (1.0 - ndc.y) * 0.5 * SIDE as f32)
    });
    let (low, high) = corners
        .fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(low, high), at| (low.min(at), high.max(at)));
    let (low, high) = (low - 4.0, high + 4.0);
    let mut differing = 0;
    for (index, (a, b)) in mirrored.pixels.iter().zip(&plain.pixels).enumerate() {
        if a != b {
            differing += 1;
            let at = Vec2::new((index as u32 % SIDE) as f32 + 0.5, (index as u32 / SIDE) as f32 + 0.5);
            assert!(
                at.cmpge(low).all() && at.cmple(high).all(),
                "pixel {at} differs ({a:?} against {b:?}) outside the image's bounds {low} to {high}"
            );
        }
    }
    assert!(differing > 10, "the image covers pixels: {differing}");
}

/// A renderer that traces (Desktop-High) never mirrors: the setting on draws as off, to the byte, and holds
/// nothing. And Mobile-High with the setting on but no water, or water and no character, mirrors nothing, makes no
/// target and builds no pipeline more than with it off, drawing as off to the byte.
#[test]
#[ignore = "needs a GPU"]
fn the_mirror_draws_nothing_and_holds_nothing_where_it_has_nothing_to_mirror() {
    let gpu = planar_gpu();
    let desktop = TierTable::shipped().get(TierId::DesktopHigh).render_settings();
    let on = planar_scene(&gpu, RenderSettings { planar_reflection: true, ..desktop }, true, Some(RED));
    let off = planar_scene(&gpu, RenderSettings { planar_reflection: false, ..desktop }, true, Some(RED));
    assert!(!on.stats.planar_reflection.enabled && on.stats.planar_reflection.bytes == 0);
    assert!(on.pixels == off.pixels, "Desktop-High draws the same with the setting on and off");
    // With tracing off, clustered lighting still cannot use the mirror's oblique depth.
    let clustered = RenderSettings { light_path: sapphire_render::LightPath::Clustered, ..mobile_high(true) };
    let fallback = planar_scene(&gpu, clustered, true, Some(RED));
    assert!(!fallback.stats.planar_reflection.enabled);
    assert_eq!(fallback.stats.planar_reflection.bytes, 0);
    for (lake, character) in [(false, true), (true, false)] {
        let (on, off) = (
            planar_scene(&gpu, mobile_high(true), lake, character.then_some(RED)),
            planar_scene(&gpu, mobile_high(false), lake, character.then_some(RED)),
        );
        let stats = on.stats.planar_reflection;
        assert!(
            stats.enabled
                && !stats.mirrored
                && stats.characters == 0
                && stats.bytes == 0
                && stats.size == (0, 0),
            "water {lake}, character {character}: {stats:?}"
        );
        assert_eq!(
            on.stats.pipelines.first_use_builds, off.stats.pipelines.first_use_builds,
            "water {lake}, character {character}: no pipeline more"
        );
        assert!(on.pixels == off.pixels, "water {lake}, character {character}: drawn as off");
    }
}

/// The mirror covers what the water reflects (a fix after M6 W11's review): a black ball's image darkens the sky's
/// reflection where it lies, rather than adding nothing to it.
#[test]
#[ignore = "needs a GPU"]
fn a_black_character_darkens_the_waters_reflection() {
    let gpu = planar_gpu();
    let mirrored = planar_scene(&gpu, mobile_high(true), true, Some(Vec3::ZERO));
    let plain = planar_scene(&gpu, mobile_high(false), true, Some(Vec3::ZERO));
    assert!(mirrored.stats.planar_reflection.mirrored);
    let surface = on_the_water(BALL);
    let (dark, sky) = (mirrored.at(surface), plain.at(surface));
    assert!(dark.element_sum() < sky.element_sum() - 0.05, "the black ball in the water: {dark} under {sky}");
}

/// Only the mirrored body's water reads the mirror (a fix after M6 W11's review): the pond nearest the eye mirrors, and
/// a second body 0.3 m lower beside it, where the ball's image through the pond's plane lies on screen, reads none,
/// drawing as without the mirror to the byte.
#[test]
#[ignore = "needs a GPU"]
fn water_off_the_mirrors_plane_reads_none_of_it() {
    let gpu = planar_gpu();
    // The pond left of x = 0, the lower body right of it; the ball over the lower one, within reach of the pond,
    // its image through the pond's plane meeting y = 0 right of the pond and y = -0.3 within the lower body.
    let lakes = || {
        [
            Lake::new(OPEN, 4).moved(Vec3::new(-HALF, 0.0, 0.0)),
            Lake::new(OPEN, 4).moved(Vec3::new(HALF, -0.3, 0.0)),
        ]
    };
    let ball = Vec3::new(1.0, 0.5, -1.5);
    let toward = Vec3::new(0.5, 0.0, -1.0);
    let lower = at_height(ball, -0.3);
    assert!(
        (0.0..2.0 * HALF).contains(&lower.x) && (-HALF..HALF).contains(&lower.z),
        "the image's ray crosses the lower body: {lower}"
    );
    let on = planar_frame(&gpu, mobile_high(true), &lakes(), Some((ball, RED)), toward);
    let off = planar_frame(&gpu, mobile_high(false), &lakes(), Some((ball, RED)), toward);
    let stats = on.stats.planar_reflection;
    assert!(stats.mirrored && stats.characters == 1, "the pond mirrors the ball: {stats:?}");
    assert!(on_the_water(ball).x > 0.0, "the image lies off the pond");
    assert!(on.pixels == off.pixels, "the lower body draws as without the mirror");
}

#[test]
#[ignore = "needs a GPU"]
fn water_views_draw_the_coast_with_inland_bodies_and_skip_unmapped_seas() {
    use sapphire_render::DebugView;
    let (origin, texel, (width, height), texels) = beach();
    let coast = WaterInfo { origin, texel, width, height, texels: &texels, flow_scale: 0.0 };
    let look = WaterLook { shown: true, ..Default::default() };
    let mut harness = Harness::new(settings(), AMBIENT);
    harness.renderer.set_debug_view(DebugView::WaterDepth);
    let empty = harness.settle(2).stats.passes.debug.triangles;
    let sea = harness.renderer.upload_sea(0.0, Some(coast), look).expect("coastal sea");
    let depth = harness.settle(2);
    assert!(depth.stats.passes.debug.triangles > empty);
    harness.renderer.set_debug_view(DebugView::WaterShore);
    let shore = harness.settle(2);
    let side = SIDE as usize;
    let middle = side * side / 4..3 * side * side / 4;
    assert!(depth.pixels[middle.clone()] != shore.pixels[middle], "the coast shows clear of the legend");
    let lake = harness.lake(&Lake::new(OPEN, 4).at_height(0.5), None);
    assert!(harness.settle(2).stats.passes.debug.triangles > shore.stats.passes.debug.triangles);
    assert!(harness.renderer.free_water(lake));
    assert!(harness.renderer.free_water(sea));
    harness.renderer.upload_sea(0.0, None, look).expect("open sea");
    assert_eq!(harness.settle(2).stats.passes.debug.triangles, empty);
}

/// An edit that leaves the water views' shader with no pipeline to build (its entry point renamed), made while one
/// shows: the renderer goes back to the compiled-in shaders, as for any pipeline built after an edit was applied, and
/// the view draws as it did, on a lake and on a coast.
#[test]
#[ignore = "needs a GPU"]
fn an_edit_the_water_views_cannot_build_goes_back_to_the_compiled_in_shaders() {
    use sapphire_render::DebugView;
    let (origin, texel, (width, height), texels) = beach();
    let coast = WaterInfo { origin, texel, width, height, texels: &texels, flow_scale: 0.0 };
    let look = WaterLook { shown: true, ..Default::default() };
    let mut renamed = ShaderSources::compiled_in();
    let text = renamed.get(ShaderFile::Water);
    assert_eq!(text.matches("fn fs_water_debug(").count(), 1);
    renamed.set(ShaderFile::Water, text.replace("fn fs_water_debug(", "fn fs_water_renamed("));
    for sea in [false, true] {
        let mut harness = Harness::new(settings(), AMBIENT);
        harness.renderer.set_debug_view(DebugView::WaterDepth);
        let empty = harness.settle(2).stats.passes.debug.triangles;
        if sea {
            harness.renderer.upload_sea(0.0, Some(coast), look).expect("coastal sea");
        } else {
            harness.lake(&Lake::new(OPEN, 4), None);
        }
        let before = harness.settle(2);
        assert!(before.stats.passes.debug.triangles > empty, "sea {sea}: the view draws the water");
        harness.renderer.set_shader_sources(&renamed).expect("the water itself still builds");
        let after = harness.settle(2);
        let water = harness.renderer.shader_sources().get(ShaderFile::Water);
        assert!(water == ShaderFile::Water.compiled_in(), "sea {sea}: went back to the compiled-in shaders");
        assert!(after.pixels == before.pixels, "sea {sea}: the view draws as before the edit");
    }
}

/// The water debug views (M6 H7) draw each body's info texture on its surface over the frame: each strip of a lake
/// in its depth's colour on the depth view's ramp and its shore distance's on the shore view's (the bank's tone where
/// it's on land), and a running lake in its speed's on the flow view's, with arrows along the current, where still
/// water has none; off again, the frame is as it was to the byte, what the views built kept.
#[test]
#[ignore = "needs a GPU"]
fn the_water_views_draw_each_bodys_info_on_its_surface() {
    use sapphire_render::DebugView;
    use sapphire_render::debug_view::{WATER_DEPTH_SCALE, WATER_FLOW_SCALE, shore_color, water_color};
    // 0.5, 1, 2 and 3.5 metres deep; 2 m on land (in the drawn margin), 1, 3 and 9 m out from the shore.
    let strips = [(5, 120), (10, 132), (20, 140), (35, 164)];
    let (depths, shores) = ([0.5, 1.0, 2.0, 3.5], [-2.0, 1.0, 3.0, 9.0]);
    let mut harness = Harness::new(settings(), AMBIENT);
    let material = harness.material(&still());
    harness.lake(&Lake::new(strips, 4), Some(material));
    let before = harness.settle(2);
    // The display code a pixel holds at `point`.
    let code = |frame: &Frame, point: Vec3| {
        let ndc = (frame.camera.proj * frame.camera.view).project_point3(point);
        let (x, y) = ((ndc.x + 1.0) * 0.5 * SIDE as f32, (1.0 - ndc.y) * 0.5 * SIDE as f32);
        frame.pixels[(y as u32 * SIDE + x as u32) as usize]
    };
    let near = |drawn: [u8; 4], color: [f32; 3]| {
        drawn[..3].iter().zip(color).all(|(&drawn, color)| (f32::from(drawn) - color * 255.0).abs() <= 2.0)
    };
    for view in [DebugView::WaterDepth, DebugView::WaterShore] {
        // The value a strip holds, `off` metres from it: a pixel's middle lies up to half a pixel (a fortieth of a
        // texel) from the strip's middle, where the info texture's filtering blends that much of the neighbour in,
        // up to 0.16 m of the 6 m between the shore's last two strips.
        let color = |strip: usize, off: f32| match view {
            DebugView::WaterDepth => water_color(depths[strip] + off, WATER_DEPTH_SCALE),
            _ => shore_color(shores[strip] + off),
        };
        harness.renderer.set_debug_view(view);
        let frame = harness.settle(1);
        assert_eq!(frame.stats.debug_view.view, view);
        for strip in 0..strips.len() {
            // A quarter of the way down the lake, clear of the legend.
            let drawn = code(&frame, Lake::strip(strip) + Vec3::new(0.0, 0.0, -1.0));
            let expected = color(strip, 0.0);
            let within = (-16..=16).any(|step| near(drawn, color(strip, step as f32 * 0.01)));
            assert!(within, "{view:?}, strip {strip}: drawn {drawn:?}, the view's {expected:?}");
        }
    }
    harness.renderer.set_debug_view(DebugView::Off);
    let off = harness.settle(1);
    assert!(off.pixels == before.pixels, "off again, the frame as it was");
    assert!(off.stats.debug_view.pipelines > 0, "what the views built is kept");

    // Running along +z at 2.5 m/s: the speed's colour, and arrows in white or black over it.
    let flow = |lake: &Lake| {
        let mut harness = Harness::new(settings(), AMBIENT);
        let material = harness.material(&still());
        harness.lake(lake, Some(material));
        harness.renderer.set_debug_view(DebugView::WaterFlow);
        harness.settle(2)
    };
    let frame = flow(&Lake::new([(10, 160); 4], 4).running(2.5));
    let speed = water_color(2.5, WATER_FLOW_SCALE);
    // The pixels over the lake's middle, 3 m a side, clear of its edges, the black around it and the legend.
    let over_lake = |frame: &Frame| -> Vec<[u8; 4]> {
        let mut pixels = Vec::new();
        for step_z in 0..=30 {
            for step_x in 0..=30 {
                let at = Vec3::new(-1.5 + 0.1 * step_x as f32, 0.0, -1.5 + 0.1 * step_z as f32);
                pixels.push(code(frame, at));
            }
        }
        pixels
    };
    let arrow = |pixel: &&[u8; 4]| near(**pixel, [1.0; 3]) || near(**pixel, [0.0; 3]);
    let lake = over_lake(&frame);
    let flat = lake.iter().filter(|pixel| near(**pixel, speed)).count();
    let arrows = lake.iter().filter(arrow).count();
    assert!(flat > lake.len() / 2, "the current's colour over the lake: {flat} of {} points", lake.len());
    assert!(arrows > lake.len() / 50, "arrows along the current: {arrows} of {} points", lake.len());
    // Still water: the ramp's bottom and no arrow.
    let frame = flow(&Lake::new([(10, 160); 4], 4));
    let rest = water_color(0.0, WATER_FLOW_SCALE);
    let middle = code(&frame, Vec3::new(0.5, 0.0, 0.5));
    assert!(near(middle, rest), "still water at rest: {middle:?}");
    let lake = over_lake(&frame);
    assert!(lake.iter().all(|pixel| near(*pixel, rest)), "still water is the ramp's bottom, with no arrow");
}

/// Froxel fog over water (M6 V14b): the composite adds the air's light to the water's surface (its rest depth), not
/// down to the bed the scene prepass holds. Straight down onto a lake over a bed 3 m under it: a lamp in the air above
/// the surface lights the lake's pixels; one in the 3 m between the surface and the bed, which lights the bed's
/// pixels with no lake, lights none of the lake's.
#[test]
#[ignore = "needs a GPU"]
fn froxel_fog_stops_at_the_waters_surface() {
    const BED: f32 = -3.0;
    fn fog(packet: &mut FramePacket) {
        packet.fog = Fog {
            height: HeightFog { color: Vec3::splat(0.2), density: 0.03, falloff: 0.0, base: 0.0 },
            characters: 1.0,
            ..Fog::default()
        };
    }
    fn lamp(packet: &mut FramePacket, y: f32) {
        let color = Vec3::new(1.0, 0.7, 0.4);
        let kind = LightKind::Point;
        packet.lights.push(LocalLight {
            position: Vec3::new(0.0, y, 0.0),
            color,
            intensity: 6.0,
            range: 1.2,
            kind,
        });
    }
    let light = Light { ambient: 0.2, ..AMBIENT };
    let settings = RenderSettings {
        temporal: true,
        msaa: Msaa::Off,
        screen_reflections: ScreenReflections::Half,
        froxels: true,
        ..RenderSettings::default()
    };
    // The middle's light with the grid on less with it off.
    let added = |lake: bool, [off, on]: [Fill; 2]| {
        let frame = |fill| {
            let mut harness = Harness::new(settings, light);
            harness.floor(BED, 4.0, (4.0, -4.0));
            if lake {
                harness.lake(&Lake::new(OPEN, 4), None);
            }
            harness.fill = fill;
            harness.settle(4)
        };
        let (off, on) = (frame(off), frame(on));
        let lit = on.stats.froxels.passes;
        (on.at(Vec3::ZERO) - off.at(Vec3::ZERO), lit, on.stats.screen_reflections.water)
    };
    let below: [Fill; 2] = [
        |packet| {
            fog(packet);
            lamp(packet, -1.5);
        },
        |packet| {
            fog(packet);
            lamp(packet, -1.5);
            packet.froxels = Some(FroxelAir::default());
        },
    ];
    let above: [Fill; 2] = [
        |packet| {
            fog(packet);
            lamp(packet, 2.0);
        },
        |packet| {
            fog(packet);
            lamp(packet, 2.0);
            packet.froxels = Some(FroxelAir::default());
        },
    ];
    let (bed, lit, _) = added(false, below);
    assert_eq!(lit, 2, "the grid lights");
    assert!(bed.min_element() > 0.02, "with no lake the lamp below lights the air over the bed: {bed}");
    let (under, lit, traced) = added(true, below);
    assert!(lit == 2 && traced, "lit, and the lake's rest depth drawn");
    assert!(under.abs().max_element() < 0.01, "the lamp under the surface adds nothing to the lake: {under}");
    let (over, _, _) = added(true, above);
    assert!(over.min_element() > 0.02, "the lamp above it lights the air in front of the lake: {over}");
}

/// Froxel fog over the sea (M6 V14b): where a sea draws and the eye is above it, the composite stops at the sea's
/// plane, with no rest depth (reflections off, so the plane alone stops it). Straight down onto a sea at 0 over a bed
/// 3 m under it: a lamp between the plane and the bed, which lights the bed's pixels with no sea, lights none of the
/// sea's; one in the air above the plane lights them.
#[test]
#[ignore = "needs a GPU"]
fn froxel_fog_stops_at_the_seas_plane() {
    const BED: f32 = -3.0;
    fn fog(packet: &mut FramePacket) {
        packet.fog = Fog {
            height: HeightFog { color: Vec3::splat(0.2), density: 0.03, falloff: 0.0, base: 0.0 },
            characters: 0.25,
            ..Fog::default()
        };
    }
    fn lamp(packet: &mut FramePacket, y: f32, froxels: bool) {
        fog(packet);
        let (color, kind) = (Vec3::new(1.0, 0.7, 0.4), LightKind::Point);
        let position = Vec3::new(0.0, y, 0.0);
        packet.lights.push(LocalLight { position, color, intensity: 6.0, range: 1.2, kind });
        packet.froxels = froxels.then(FroxelAir::default);
    }
    let light = Light { ambient: 0.2, ..AMBIENT };
    let settings = RenderSettings {
        temporal: true,
        msaa: Msaa::Off,
        screen_reflections: ScreenReflections::Off,
        froxels: true,
        ..RenderSettings::default()
    };
    let look = |material| WaterLook {
        material,
        probe: None,
        shore_margin: 0.0,
        shown: true,
        ..WaterLook::default()
    };
    // The middle's light with the grid on less with it off.
    let added = |sea: bool, character: Option<f32>, [off, on]: [Fill; 2]| {
        let frame = |fill| {
            let mut harness = Harness::new(settings, light);
            harness.floor(BED, 4.0, (4.0, -4.0));
            if sea {
                let material = harness.material(&still());
                harness.renderer.upload_sea(0.0, None, look(Some(material))).expect("a sea");
            }
            if let Some(y) = character {
                harness.character(Vec3::new(0.0, y, 0.0), 0.4, Vec3::ZERO);
            }
            harness.fill = fill;
            harness.settle(4)
        };
        let (off, on) = (frame(off), frame(on));
        (on.at(Vec3::ZERO) - off.at(Vec3::ZERO), on.stats.froxels.passes, on.stats.screen_reflections.water)
    };
    let below: [Fill; 2] = [|packet| lamp(packet, -1.5, false), |packet| lamp(packet, -1.5, true)];
    let above: [Fill; 2] = [|packet| lamp(packet, 2.0, false), |packet| lamp(packet, 2.0, true)];
    let (bed, lit, _) = added(false, None, below);
    assert_eq!(lit, 2, "the grid lights");
    assert!(bed.min_element() > 0.02, "with no sea the lamp below lights the air over the bed: {bed}");
    let (under, lit, traced) = added(true, None, below);
    assert!(lit == 2 && !traced, "lit, and no rest depth drawn");
    assert!(under.abs().max_element() < 0.01, "the lamp under the plane adds nothing to the sea: {under}");
    let (over, _, _) = added(true, None, above);
    assert!(over.min_element() > 0.02, "the lamp above it lights the air in front of the sea: {over}");
    // A submerged body cannot reduce the light gathered in the air above the water.
    let (submerged, _, _) = added(true, Some(-1.5), above);
    let (emerged, _, _) = added(true, Some(0.7), above);
    assert!((over.x - submerged.x).abs() < 0.015, "{over} against {submerged}");
    assert!(emerged.x < 0.55 * over.x, "reduced character fog: {emerged} against {over}");
}

/// Every water pixel is drawn once on a shore (M6 H8a), on every shipped tier: a lake's gentle bank, a pool's steep
/// one, a river's and the sea's beach, seen from the land out over the water. The surface's own shading is swapped
/// for a fixed half-transparent red over the black frame, so a pixel drawn once holds 0.5 and one drawn twice 0.75
/// or more; the wet bank's film is green. The bank's copy of the margin draws the film alone: where its ray reaches
/// the water, the flat surface draws it. Without scene depth the film shows wherever the bank is enabled.
/// WARP (`water::draws_no_bank`) and Mobile-High (M6 H8c) draw neither the copy nor its film.
#[test]
#[ignore = "needs a GPU"]
fn every_water_pixel_on_a_shore_is_drawn_once() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let adapter = gpu.adapter().get_info();
    let flat = sapphire_render::water::draws_no_bank(&adapter);
    if std::env::var_os("SAPPHIRE_REQUIRE_HARDWARE_DX12").is_some() {
        assert_eq!(adapter.backend, wgpu::Backend::Dx12);
        assert!(
            matches!(adapter.device_type, wgpu::DeviceType::IntegratedGpu | wgpu::DeviceType::DiscreteGpu),
            "a physical D3D12 adapter is required, got {adapter:?}"
        );
        assert!(!flat, "hardware must use the full surface shader");
    }
    let mut checked_coast = false;
    let mut marking = ShaderSources::compiled_in();
    let mut water = marking.get(ShaderFile::Water).to_string();
    for (from, to) in [
        (
            "@fragment\nfn fs_water(vertex: WaterVaryings) -> @location(0) vec4<f32> {",
            "fn fs_water_shaded(vertex: WaterVaryings) -> vec4<f32> {",
        ),
        ("return water_bank(margin, dir, footprint);", "return vec4<f32>(-1.0);"),
        // WARP's surface (`water::draws_no_bank`), marked the same.
        (
            "@fragment\nfn fs_water_flat(vertex: WaterVaryings) -> @location(0) vec4<f32> {",
            "fn fs_water_flat_shaded(vertex: WaterVaryings) -> vec4<f32> {",
        ),
    ] {
        assert_eq!(water.matches(from).count(), 1, "{from}");
        water = water.replace(from, to);
    }
    water.push_str(
        "
@fragment
fn fs_water(vertex: WaterVaryings) -> @location(0) vec4<f32> {
    let shaded = fs_water_shaded(vertex);
    return select(vec4<f32>(0.5, 0.0, 0.0, 0.5), vec4<f32>(0.0, 0.5, 0.0, 0.5), shaded.a < 0.0);
}

@fragment
fn fs_water_flat(vertex: WaterVaryings) -> @location(0) vec4<f32> {
    _ = fs_water_flat_shaded(vertex);
    return vec4<f32>(0.5, 0.0, 0.0, 0.5);
}
",
    );
    marking.set(ShaderFile::Water, water);
    // A lake whose two −x strips are its bank, `ground` metres over the water and 1.5 and 0.5 m from the shore, and
    // whose two +x strips are water `depth` metres deep, 0.5 and 1.5 m out.
    let banked = |ground: [f32; 2], depth: [f32; 2]| {
        let mut lake = Lake::new(OPEN, 8);
        let side = (2.0 * HALF) as usize;
        let strips = [(-ground[0], -1.5), (-ground[1], -0.5), (depth[0], 0.5), (depth[1], 1.5)];
        for (index, held) in lake.texels.iter_mut().enumerate() {
            let (depth, shore) = strips[index % side];
            *held = texel(depth, shore, [0.0; 2]);
        }
        lake
    };
    let (origin, size, (width, height), texels) = beach();
    let coast = WaterInfo { origin, texel: size, width, height, texels: &texels, flow_scale: 0.0 };
    // The linear red and green each pixel holds.
    let channels = |frame: &Frame| -> Vec<(f32, f32)> {
        frame.pixels.iter().map(|pixel| (srgb_to_linear(pixel[0]), srgb_to_linear(pixel[1]))).collect()
    };
    for tier in TierTable::shipped().tiers() {
        let settings = tier.render_settings();
        for shore in ["lake", "pool", "river", "coast"] {
            let mut harness = Harness::on(gpu.clone(), settings, AMBIENT);
            harness.renderer.set_shader_sources(&marking).expect("the marked water builds");
            let material = harness.material(&still());
            let look =
                WaterLook { material: Some(material), probe: None, shown: true, ..WaterLook::default() };
            match shore {
                "coast" => {
                    harness.camera = CameraData::look_at(
                        Vec3::new(-9.0, 2.5, 0.0),
                        Vec3::new(6.0, -1.0, 0.0),
                        Vec3::Y,
                        FOV,
                        1.0,
                        0.05,
                    );
                    harness.renderer.upload_sea(0.0, Some(coast), look).expect("a sea");
                }
                _ => {
                    harness.camera = CameraData::look_at(
                        Vec3::new(-3.5, 1.2, 0.0),
                        Vec3::new(1.5, 0.0, 0.0),
                        Vec3::Y,
                        FOV,
                        1.0,
                        0.05,
                    );
                    let lake = match shore {
                        "lake" => banked([0.3, 0.1], [0.2, 0.6]),
                        "pool" => banked([0.5, 0.45], [1.2, 1.5]),
                        _ => banked([0.3, 0.1], [0.2, 0.6]).running(1.5),
                    };
                    harness.lake(&lake, Some(material));
                }
            }
            let frame = harness.settle(3);
            let drawn = channels(&frame);
            let once = drawn.iter().filter(|(red, _)| *red > 0.4).count();
            let twice = drawn.iter().filter(|(red, _)| *red > 0.62).count();
            let film = drawn.iter().filter(|(_, green)| *green > 0.3).count();
            assert!(
                once > (SIDE * SIDE / 8) as usize,
                "{:?}, {shore}: the water draws: {once} pixels",
                tier.id
            );
            assert_eq!(twice, 0, "{:?}, {shore}: water drawn twice at {twice} pixels of {once}", tier.id);
            if flat || !settings.water.bank {
                assert_eq!(frame.stats.water.bank_draws, 0, "{:?}, {shore}: unexpected bank copy", tier.id);
                assert_eq!(film, 0, "{:?}, {shore}: unexpected bank film", tier.id);
            } else if !settings.water.scene_depth {
                checked_coast |= shore == "coast";
                assert!(film > 0, "{:?}, {shore}: the bank's copy draws the film", tier.id);
            }
        }
    }
    assert!(flat || checked_coast, "no tier exercised the coast's wet bank");
}
